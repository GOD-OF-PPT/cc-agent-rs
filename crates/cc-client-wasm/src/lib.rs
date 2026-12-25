//! L5 iOS E2EE PWA Web Worker WASM module (`wasm32-unknown-unknown`, zero C dependencies).
//!
//! Exposes cryptographic identity, X25519 ECDH key agreement, 6-digit SAS derivation, stateful
//! `WasmSessionCipher` (preserving monotonic nonces + 64-slot anti-replay window across calls),
//! pure-Rust `ruzstd` decompression + named MessagePack decoding, Sealed Offline Mailbox packing,
//! cached high-speed secret redaction, and the 3-table `48 MiB` iOS quota store. All error paths
//! serialize canonical `cc_protocol::AppError` JSON (`CODING_STANDARDS.md#CS-09`).

pub mod quota;

use cc_crypto::{
    CryptoError, DeviceIdentity, SecretRedactor, SessionCipher, SessionRole, decode_hex_array,
    derive_sas_6digit, derive_session_key, encode_hex, seal_offline_frame, sign_mailbox_revoke,
};
use cc_protocol::{
    AppError, ClientCommandEnvelope, DomainEvent, ErrorCode, EventEnvelope, FrameCodec,
    GeneratedDeviceIdentity, ProtocolError, PtyControlFrame, RelayPacket, RtcSignalFrame,
    StreamKind, WIRE_PROTOCOL_MAJOR, WireFrame,
};
use std::sync::OnceLock;
use wasm_bindgen::prelude::*;

static REDACTOR: OnceLock<SecretRedactor> = OnceLock::new();

fn shared_redactor() -> &'static SecretRedactor {
    REDACTOR.get_or_init(SecretRedactor::new)
}

fn app_error_js(err: AppError) -> JsValue {
    let json = serde_json::to_string(&err).unwrap_or_else(|_| {
        "{\"code\":\"INTERNAL_ERROR\",\"hostId\":null,\"harness\":null,\"summary\":\"内部序列化异常\",\"recovery\":{\"kind\":\"retry_operation\",\"label\":\"重试操作\"}}".to_owned()
    });
    JsValue::from_str(&json)
}

fn protocol_err_js(err: ProtocolError) -> JsValue {
    app_error_js(err.to_app_error(None))
}

fn crypto_err_js(err: CryptoError) -> JsValue {
    app_error_js(err.to_app_error(None))
}

fn internal_err_js() -> JsValue {
    app_error_js(AppError::from_code(ErrorCode::InternalError, None, None))
}

/// Returns the active wire protocol major version compiled into the WASM worker.
#[wasm_bindgen]
pub fn protocol_major() -> u8 {
    WIRE_PROTOCOL_MAJOR
}

/// Returns the SAS cryptographic domain separation tag for the PWA worker.
#[wasm_bindgen]
pub fn sas_tag() -> String {
    cc_crypto::sas_domain_tag().to_owned()
}

/// Generates a new Ed25519 + X25519 `GeneratedDeviceIdentity` JSON via WebCrypto CSPRNG.
#[wasm_bindgen]
pub fn generate_device_identity_json() -> Result<String, JsValue> {
    let identity = DeviceIdentity::generate().map_err(crypto_err_js)?;
    let dto = GeneratedDeviceIdentity {
        ed25519_seed_hex: encode_hex(&identity.ed25519_seed()),
        x25519_seed_hex: encode_hex(&identity.x25519_seed()),
        ed25519_pubkey_hex: identity.ed25519_pubkey_hex(),
        x25519_pubkey_hex: identity.x25519_pubkey_hex(),
    };
    serde_json::to_string(&dto).map_err(|_| internal_err_js())
}

/// Performs X25519 ECDH between the client's 32B secret seed and the peer's 32B public key.
#[wasm_bindgen]
pub fn x25519_ecdh_shared_secret(
    client_x25519_seed_hex: &str,
    peer_x25519_pubkey_hex: &str,
) -> Result<String, JsValue> {
    let x_seed: [u8; 32] = decode_hex_array(client_x25519_seed_hex).map_err(crypto_err_js)?;
    let peer_pub: [u8; 32] = decode_hex_array(peer_x25519_pubkey_hex).map_err(crypto_err_js)?;
    let identity = DeviceIdentity::from_seeds([0u8; 32], x_seed);
    let shared = identity.diffie_hellman(&peer_pub).map_err(crypto_err_js)?;
    Ok(encode_hex(&shared))
}

/// Derives a per-session 32B symmetric AEAD key binding both ECDH shared secret and handshake salt.
#[wasm_bindgen]
pub fn derive_session_key_hex(
    shared_secret_hex: &str,
    session_salt_hex: &str,
) -> Result<String, JsValue> {
    let shared: [u8; 32] = decode_hex_array(shared_secret_hex).map_err(crypto_err_js)?;
    let salt: [u8; 32] = decode_hex_array(session_salt_hex).map_err(crypto_err_js)?;
    let key = derive_session_key(&shared, &salt).map_err(crypto_err_js)?;
    Ok(encode_hex(&key))
}

/// Derives the 6-digit decimal SAS code (`"482917"`) for mutual verification during pairing.
#[wasm_bindgen]
pub fn derive_sas_code(
    host_ed25519_hex: &str,
    client_ed25519_hex: &str,
    shared_secret_hex: &str,
) -> Result<String, JsValue> {
    let host_pub: [u8; 32] = decode_hex_array(host_ed25519_hex).map_err(crypto_err_js)?;
    let client_pub: [u8; 32] = decode_hex_array(client_ed25519_hex).map_err(crypto_err_js)?;
    let shared: [u8; 32] = decode_hex_array(shared_secret_hex).map_err(crypto_err_js)?;
    derive_sas_6digit(&host_pub, &client_pub, &shared).map_err(crypto_err_js)
}

/// Stateful per-connection AEAD session handle retaining monotonic outbound nonces and the
/// 64-slot inbound anti-replay window across calls inside the PWA Web Worker.
#[wasm_bindgen]
pub struct WasmSessionCipher {
    inner: SessionCipher,
}

fn redact_in_place(s: &mut String, redactor: &SecretRedactor) {
    if let std::borrow::Cow::Owned(cleaned) = redactor.redact_cow(s) {
        *s = cleaned;
    }
}

fn redact_goal_state_in_place(
    gs: &mut cc_protocol::GoalStateSnapshot,
    redactor: &SecretRedactor,
) {
    redact_in_place(&mut gs.contract.objective, redactor);
    if let Some(cmd) = &mut gs.contract.verify_command {
        redact_in_place(cmd, redactor);
    }
    redact_in_place(&mut gs.contract.completion_promise, redactor);
    for ac in &mut gs.contract.acceptance_criteria {
        redact_in_place(&mut ac.id, redactor);
        redact_in_place(&mut ac.title, redactor);
        redact_in_place(&mut ac.evidence, redactor);
    }
    if let Some(excerpt) = &mut gs.last_verify_output_excerpt {
        redact_in_place(excerpt, redactor);
    }
    if let Some(reason) = &mut gs.status_reason {
        redact_in_place(reason, redactor);
    }
}

fn redact_plan_dag_in_place(plan: &mut cc_protocol::PlanDagSnapshot, redactor: &SecretRedactor) {
    if let Some(summary) = &mut plan.summary {
        redact_in_place(summary, redactor);
    }
    if let Some(fb) = &mut plan.feedback {
        redact_in_place(fb, redactor);
    }
    if let Some(by) = &mut plan.decided_by {
        redact_in_place(by, redactor);
    }
    for step in &mut plan.steps {
        redact_in_place(&mut step.title, redactor);
        redact_in_place(&mut step.goal, redactor);
        if let Some(art) = &mut step.design_artifact_id {
            redact_in_place(art, redactor);
        }
        if let cc_protocol::RoleSlot::Custom(custom_role) = &mut step.role {
            redact_in_place(custom_role, redactor);
        }
    }
}

fn redact_role_slot_in_place(role: &mut cc_protocol::RoleSlot, redactor: &SecretRedactor) {
    if let cc_protocol::RoleSlot::Custom(custom_role) = role {
        redact_in_place(custom_role, redactor);
    }
}

fn redact_team_template_in_place(
    template: &mut cc_protocol::TeamTemplateDto,
    redactor: &SecretRedactor,
) {
    redact_in_place(&mut template.template_id, redactor);
    redact_in_place(&mut template.name, redactor);
    for b in &mut template.bindings {
        redact_role_slot_in_place(&mut b.role, redactor);
        redact_in_place(&mut b.primary_triple.model_id, redactor);
        if let Some(ch) = &mut b.channel_id {
            redact_in_place(ch, redactor);
        }
        for fb in &mut b.fallback_triples {
            redact_in_place(&mut fb.model_id, redactor);
        }
    }
}

fn redact_agents_md_proposal_in_place(
    proposal: &mut cc_protocol::AgentsMdSyncProposalDto,
    redactor: &SecretRedactor,
) {
    redact_role_slot_in_place(&mut proposal.proposed_by, redactor);
    redact_in_place(&mut proposal.rationale, redactor);
    redact_in_place(&mut proposal.unified_diff, redactor);
    redact_in_place(&mut proposal.proposed_content, redactor);
    if let Some(by) = &mut proposal.decided_by {
        redact_in_place(by, redactor);
    }
}

fn redact_supervisor_escalation_in_place(
    esc: &mut cc_protocol::SupervisorEscalationDto,
    redactor: &SecretRedactor,
) {
    if let Some(role) = &mut esc.raised_by {
        redact_role_slot_in_place(role, redactor);
    }
    redact_in_place(&mut esc.summary, redactor);
    if let Some(action) = &mut esc.suggested_action {
        redact_in_place(action, redactor);
    }
}

fn redact_team_topology_in_place(
    topology: &mut cc_protocol::TaskTeamTopologySnapshot,
    redactor: &SecretRedactor,
) {
    redact_in_place(&mut topology.template_id, redactor);
    redact_in_place(&mut topology.template_name, redactor);
    for r in &mut topology.roles {
        redact_role_slot_in_place(&mut r.role, redactor);
        redact_in_place(&mut r.resolved_triple.model_id, redactor);
    }
    for sub in &mut topology.subtasks {
        redact_role_slot_in_place(&mut sub.role, redactor);
        redact_in_place(&mut sub.resolved_triple.model_id, redactor);
        if let Some(s) = &mut sub.summary {
            redact_in_place(s, redactor);
        }
    }
    for prop in &mut topology.agents_md_proposals {
        redact_agents_md_proposal_in_place(prop, redactor);
    }
    if let Some(sup) = &mut topology.supervisor {
        if let Some(esc) = &mut sup.active_escalation {
            redact_supervisor_escalation_in_place(esc, redactor);
        }
        for note in &mut sup.recent_notes {
            redact_in_place(&mut note.summary, redactor);
        }
    }
}

fn redact_app_error(err: &mut AppError, redactor: &SecretRedactor) {
    redact_in_place(&mut err.summary, redactor);
    if let Some(host) = &mut err.host_id {
        redact_in_place(host, redactor);
    }
    if let Some(drift) = &mut err.drift_conflict {
        for f in &mut drift.drifted_files {
            redact_in_place(f, redactor);
        }
    }
    if let Some(files) = &mut err.conflict_files {
        for f in files.iter_mut() {
            redact_in_place(f, redactor);
        }
    }
}

/// Exhaustively redacts all free-form string payloads inside a `DomainEvent` *before* JSON
/// serialization so JSON delimiters are never corrupted and escaped quotes cannot bypass redaction.
fn redact_domain_event(event: &mut DomainEvent, redactor: &SecretRedactor) {
    match event {
        DomainEvent::AuthorizedClientUpdated { device_alias, .. } => {
            redact_in_place(device_alias, redactor);
        }
        DomainEvent::TurnStarted {
            role,
            triple,
            prompt,
            mentions,
            asset_hashes,
            missing_mentions,
            ..
        } => {
            if let cc_protocol::RoleSlot::Custom(custom_role) = role {
                redact_in_place(custom_role, redactor);
            }
            redact_in_place(&mut triple.model_id, redactor);
            redact_in_place(prompt, redactor);
            for m in mentions {
                redact_in_place(&mut m.rel_path, redactor);
            }
            for h in asset_hashes {
                redact_in_place(h, redactor);
            }
            for missing in missing_mentions {
                redact_in_place(missing, redactor);
            }
        }
        DomainEvent::TurnRolledBack {
            restored_prompt,
            restored_mentions,
            restored_asset_hashes,
            ..
        } => {
            if let Some(p) = restored_prompt {
                redact_in_place(p, redactor);
            }
            for m in restored_mentions {
                redact_in_place(&mut m.rel_path, redactor);
            }
            for h in restored_asset_hashes {
                redact_in_place(h, redactor);
            }
        }
        DomainEvent::TurnCompleted { .. }
        | DomainEvent::ThinkingCompleted { .. }
        | DomainEvent::ToolCallCompleted { .. } => {}
        DomainEvent::AssetProduced {
            role,
            rel_path,
            prompt,
            ..
        } => {
            if let cc_protocol::RoleSlot::Custom(custom_role) = role {
                redact_in_place(custom_role, redactor);
            }
            if let Some(rp) = rel_path {
                redact_in_place(rp, redactor);
            }
            if let Some(p) = prompt {
                redact_in_place(p, redactor);
            }
        }
        DomainEvent::CronJobsUpdated { jobs } => {
            for job in jobs {
                redact_in_place(&mut job.cron_id, redactor);
                redact_in_place(&mut job.project_id, redactor);
                if let Some(expr) = &mut job.schedule_expr {
                    redact_in_place(expr, redactor);
                }
                redact_in_place(&mut job.payload.title, redactor);
                redact_in_place(&mut job.payload.prompt, redactor);
                if let Some(triple) = &mut job.payload.triple {
                    redact_in_place(&mut triple.model_id, redactor);
                }
                if let Some(tpl) = &mut job.payload.team_template_id {
                    redact_in_place(tpl, redactor);
                }
                for run in &mut job.payload.recent_runs {
                    redact_in_place(&mut run.run_id, redactor);
                    redact_in_place(&mut run.cron_id, redactor);
                    redact_in_place(&mut run.task_id, redactor);
                }
            }
        }
        DomainEvent::CronJobFired { cron_id, run } => {
            redact_in_place(cron_id, redactor);
            redact_in_place(&mut run.run_id, redactor);
            redact_in_place(&mut run.cron_id, redactor);
            redact_in_place(&mut run.task_id, redactor);
        }
        DomainEvent::TaskMuteUpdated { .. }
        | DomainEvent::TaskArchived { .. }
        | DomainEvent::WorktreeGcExecuted { .. }
        | DomainEvent::V1ProjectsImported { .. } => {}
        DomainEvent::CutoverSignOffUpdated {
            checklist_digest_blake3,
            note,
            ..
        } => {
            redact_in_place(checklist_digest_blake3, redactor);
            if let Some(n) = note {
                redact_in_place(n, redactor);
            }
        }
        DomainEvent::SecurityPostureUpdated { report } => {
            redact_in_place(&mut report.host_id, redactor);
            redact_in_place(&mut report.data_dir_path, redactor);
            for item in &mut report.checks {
                redact_in_place(&mut item.id, redactor);
                redact_in_place(&mut item.title, redactor);
                redact_in_place(&mut item.detail, redactor);
                if let Some(cmd) = &mut item.remediation_cmd {
                    redact_in_place(cmd, redactor);
                }
            }
        }
        DomainEvent::GoalIterated {
            verify_output_excerpt,
            goal_state,
            ..
        } => {
            if let Some(excerpt) = verify_output_excerpt {
                redact_in_place(excerpt, redactor);
            }
            if let Some(gs) = goal_state {
                redact_goal_state_in_place(gs, redactor);
            }
        }
        DomainEvent::ExternalSessionSynced {
            external_id,
            resume_command,
            appended_entries,
            ..
        } => {
            redact_in_place(external_id, redactor);
            if let Some(cmd) = resume_command {
                redact_in_place(cmd, redactor);
            }
            for entry in appended_entries {
                redact_in_place(&mut entry.role, redactor);
                redact_in_place(&mut entry.text, redactor);
            }
        }
        DomainEvent::ExecutorSwitched { to, channel_id, .. } => {
            redact_in_place(&mut to.model_id, redactor);
            if let Some(ch) = channel_id {
                redact_in_place(ch, redactor);
            }
        }
        DomainEvent::QuotaUpdated { channel_id, .. } => {
            redact_in_place(channel_id, redactor);
        }
        DomainEvent::ApprovalResolved {
            approval_id,
            decided_by,
            updated_input_json,
            ..
        } => {
            redact_in_place(approval_id, redactor);
            redact_in_place(decided_by, redactor);
            if let Some(updated) = updated_input_json {
                redact_in_place(updated, redactor);
            }
        }
        DomainEvent::ApprovalHibernated { approval_id } => {
            redact_in_place(approval_id, redactor);
        }
        DomainEvent::SessionTrustUpdated { rules } => {
            for rule in rules {
                redact_in_place(&mut rule.rule_id, redactor);
                redact_in_place(&mut rule.kind, redactor);
                redact_in_place(&mut rule.pattern, redactor);
            }
        }
        DomainEvent::FileEdited { rel_path, .. } => {
            redact_in_place(rel_path, redactor);
        }
        DomainEvent::WorkspaceDiffUpdated { changed_files } => {
            for file in changed_files {
                redact_in_place(&mut file.rel_path, redactor);
                redact_in_place(&mut file.status, redactor);
                redact_in_place(&mut file.blake3_hex, redactor);
            }
        }
        DomainEvent::DiffCommentsUpdated { comments } => {
            for comment in comments {
                redact_in_place(&mut comment.comment_id, redactor);
                redact_in_place(&mut comment.task_id, redactor);
                redact_in_place(&mut comment.rel_path, redactor);
                redact_in_place(&mut comment.body, redactor);
                redact_in_place(&mut comment.status, redactor);
            }
        }
        DomainEvent::TurnFailed { error, .. } => {
            redact_app_error(error, redactor);
        }
        DomainEvent::ThinkingDelta { text } | DomainEvent::MessageDelta { text } => {
            redact_in_place(text, redactor);
        }
        DomainEvent::TurnSteered {
            text,
            waiting_tool_call_id,
            ..
        } => {
            redact_in_place(text, redactor);
            if let Some(call_id) = waiting_tool_call_id {
                redact_in_place(call_id, redactor);
            }
        }
        DomainEvent::MessageCompleted { full_text, .. } => {
            redact_in_place(full_text, redactor);
        }
        DomainEvent::ToolCallStarted { title, summary, .. } => {
            redact_in_place(title, redactor);
            redact_in_place(summary, redactor);
        }
        DomainEvent::ToolCallOutputDelta { chunk, .. } => {
            redact_in_place(chunk, redactor);
        }
        DomainEvent::ApprovalRequested {
            tool_name,
            input_json,
            session_trust_prefix,
            ..
        } => {
            redact_in_place(tool_name, redactor);
            redact_in_place(input_json, redactor);
            if let Some(prefix) = session_trust_prefix {
                redact_in_place(prefix, redactor);
            }
        }
        DomainEvent::PlanSubmitted {
            steps_json,
            summary,
            plan,
            ..
        } => {
            redact_in_place(steps_json, redactor);
            if let Some(s) = summary {
                redact_in_place(s, redactor);
            }
            if let Some(p) = plan {
                redact_plan_dag_in_place(p, redactor);
            }
        }
        DomainEvent::PlanDecided {
            feedback,
            decided_by,
            ..
        } => {
            if let Some(fb) = feedback {
                redact_in_place(fb, redactor);
            }
            if let Some(by) = decided_by {
                redact_in_place(by, redactor);
            }
        }
        DomainEvent::TeamTemplatesUpdated { templates } => {
            for tpl in templates {
                redact_team_template_in_place(tpl, redactor);
            }
        }
        DomainEvent::TeamTopologyUpdated { topology } => {
            redact_team_topology_in_place(topology, redactor);
        }
        DomainEvent::AgentsMdSyncProposed { proposal } => {
            redact_agents_md_proposal_in_place(proposal, redactor);
        }
        DomainEvent::AgentsMdSyncDecided { decided_by, .. } => {
            if let Some(by) = decided_by {
                redact_in_place(by, redactor);
            }
        }
        DomainEvent::HandoffPrepared {
            from,
            artifact_path,
            preview_markdown,
            ..
        } => {
            redact_in_place(&mut from.model_id, redactor);
            redact_in_place(artifact_path, redactor);
            if let Some(preview) = preview_markdown {
                redact_in_place(preview, redactor);
            }
        }
        DomainEvent::SafeSwitchbackUpdated { state } => {
            if let Some(sb) = state {
                redact_in_place(&mut sb.preferred_triple.model_id, redactor);
                if let Some(ch) = &mut sb.preferred_channel_id {
                    redact_in_place(ch, redactor);
                }
            }
        }
        DomainEvent::SupervisorNoted {
            note, escalation, ..
        } => {
            redact_in_place(note, redactor);
            if let Some(esc) = escalation {
                redact_supervisor_escalation_in_place(esc, redactor);
            }
        }
        DomainEvent::OfflineCommandSkipped { restored_draft, .. } => {
            if let Some(draft) = restored_draft {
                redact_in_place(draft, redactor);
            }
        }
        DomainEvent::ProjectRegistered { project } | DomainEvent::ProjectUpdated { project } => {
            redact_in_place(&mut project.project_id, redactor);
            redact_in_place(&mut project.name, redactor);
            redact_in_place(&mut project.repo_path, redactor);
            if let Some(gh) = &mut project.github_repo {
                redact_in_place(gh, redactor);
            }
            redact_in_place(&mut project.default_branch, redactor);
            for cmd in &mut project.safe_commands {
                redact_in_place(cmd, redactor);
            }
            if let Some(deploy) = &mut project.deploy_command {
                redact_in_place(deploy, redactor);
            }
            for triple in &mut project.fallback_chain {
                redact_in_place(&mut triple.model_id, redactor);
            }
        }
        DomainEvent::TaskCreated { task } => {
            redact_in_place(&mut task.host_id, redactor);
            redact_in_place(&mut task.task_id, redactor);
            redact_in_place(&mut task.project_id, redactor);
            redact_in_place(&mut task.title, redactor);
            redact_in_place(&mut task.default_triple.model_id, redactor);
            if let Some(ch) = &mut task.channel_id {
                redact_in_place(ch, redactor);
            }
            if let Some(branch) = &mut task.branch_name {
                redact_in_place(branch, redactor);
            }
            if let Some(base) = &mut task.base_branch {
                redact_in_place(base, redactor);
            }
            if let Some(wt) = &mut task.worktree_path {
                redact_in_place(wt, redactor);
            }
            for rule in &mut task.session_trust_rules {
                redact_in_place(&mut rule.rule_id, redactor);
                redact_in_place(&mut rule.kind, redactor);
                redact_in_place(&mut rule.pattern, redactor);
            }
            if let Some(sb) = &mut task.safe_switchback {
                redact_in_place(&mut sb.preferred_triple.model_id, redactor);
                if let Some(ch) = &mut sb.preferred_channel_id {
                    redact_in_place(ch, redactor);
                }
            }
            if let Some(ext) = &mut task.external_takeover {
                redact_in_place(&mut ext.external_id, redactor);
                redact_in_place(&mut ext.resume_command, redactor);
            }
            if let Some(gs) = &mut task.goal_state {
                redact_goal_state_in_place(gs, redactor);
            }
            if let Some(plan) = &mut task.active_plan {
                redact_plan_dag_in_place(plan, redactor);
            }
            if let Some(topo) = &mut task.team_topology {
                redact_team_topology_in_place(topo, redactor);
            }
        }
        DomainEvent::TaskStatusChanged { reason, .. } => {
            if let Some(r) = reason {
                redact_in_place(r, redactor);
            }
        }
        DomainEvent::ProjectCloneProgress {
            repo_url,
            phase,
            error,
            ..
        } => {
            redact_in_place(repo_url, redactor);
            redact_in_place(phase, redactor);
            if let Some(err) = error {
                redact_app_error(err, redactor);
            }
        }
        DomainEvent::HostDoctorUpdated {
            tools_json,
            discovered_models,
            channels,
            ..
        } => {
            redact_in_place(tools_json, redactor);
            for model in discovered_models {
                redact_in_place(&mut model.canonical_id, redactor);
                redact_in_place(&mut model.display_name, redactor);
                for alias in &mut model.aliases {
                    redact_in_place(alias, redactor);
                }
            }
            for ch in channels {
                redact_in_place(&mut ch.channel_id, redactor);
                redact_in_place(&mut ch.display_name, redactor);
            }
        }
        DomainEvent::HostSettingsUpdated { settings } => {
            redact_in_place(&mut settings.host_id, redactor);
            redact_in_place(&mut settings.managed_clone_root, redactor);
            redact_in_place(&mut settings.default_triple.model_id, redactor);
            if let Some(url) = &mut settings.relay_url {
                redact_in_place(url, redactor);
            }
            if let Some(start) = &mut settings.dnd_start_hhmm {
                redact_in_place(start, redactor);
            }
            if let Some(end) = &mut settings.dnd_end_hhmm {
                redact_in_place(end, redactor);
            }
            if let Some(tz) = &mut settings.dnd_timezone {
                redact_in_place(tz, redactor);
            }
            for group in &mut settings.equivalence_groups {
                redact_in_place(&mut group.id, redactor);
                redact_in_place(&mut group.display_name, redactor);
                for member in &mut group.members {
                    redact_in_place(&mut member.model_id, redactor);
                }
            }
        }
        DomainEvent::TaskDisposed {
            pr_url,
            compare_url,
            conflict_files,
            deploy_output,
            error,
            ..
        } => {
            if let Some(u) = pr_url {
                redact_in_place(u, redactor);
            }
            if let Some(u) = compare_url {
                redact_in_place(u, redactor);
            }
            for file in conflict_files {
                redact_in_place(file, redactor);
            }
            if let Some(out) = deploy_output {
                redact_in_place(out, redactor);
            }
            if let Some(err) = error {
                redact_app_error(err, redactor);
            }
        }
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct SubscribeClientAckJson {
    kind: &'static str,
    host_online: bool,
    replayed_frames: u32,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct MailboxRevokeAckJson<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<&'static str>,
    cmd_id: String,
    removed: bool,
    already_consumed: bool,
    remaining_bytes: u64,
    error: &'a Option<AppError>,
}

#[inline(never)]
fn parse_command_envelope_json(raw: &str) -> Result<ClientCommandEnvelope, JsValue> {
    serde_json::from_str(raw).map_err(|_| {
        app_error_js(AppError::from_code(
            ErrorCode::FrameIntegrityFailed,
            None,
            None,
        ))
    })
}

#[inline(never)]
fn encode_command_envelope_payload(
    env: &ClientCommandEnvelope,
) -> Result<(Vec<u8>, bool), JsValue> {
    FrameCodec::encode_named(env).map_err(protocol_err_js)
}

impl WasmSessionCipher {
    /// Pure-Rust core for `open_event_frame` (testable on native targets without JsValue).
    #[inline(never)]
    pub fn open_event_frame_json(&mut self, wire_bytes: &[u8]) -> Result<String, AppError> {
        let frame = WireFrame::decode_wire(wire_bytes).map_err(|e| e.to_app_error(None))?;
        let plaintext = self
            .inner
            .open_frame(&frame)
            .map_err(|e| e.to_app_error(None))?;
        let mut env: EventEnvelope =
            FrameCodec::decode_named(&plaintext, frame.header.is_compressed())
                .map_err(|e| e.to_app_error(None))?;
        redact_domain_event(&mut env.event, shared_redactor());
        serde_json::to_string(&env)
            .map_err(|_| AppError::from_code(ErrorCode::InternalError, None, None))
    }
    /// Decodes an incoming binary `cc-relay` `RelayPacket` (`SubscribeClientAck`, `BlindWireFrame`,
    /// or `MailboxRevokeAck`), decrypting & redacting `EventEnvelope` frames via `WasmSessionCipher`.
    pub fn decode_relay_packet_and_open_event_json(
        &mut self,
        packet_bytes: &[u8],
    ) -> Result<String, AppError> {
        let pkt: RelayPacket = rmp_serde::from_slice(packet_bytes)
            .map_err(|_| AppError::from_code(ErrorCode::FrameIntegrityFailed, None, None))?;
        match pkt {
            RelayPacket::SubscribeClientAck {
                host_online,
                replayed_frames,
                ..
            } => serde_json::to_string(&SubscribeClientAckJson {
                kind: "subscribe_client_ack",
                host_online,
                replayed_frames,
            })
            .map_err(|_| AppError::from_code(ErrorCode::InternalError, None, None)),
            RelayPacket::BlindWireFrame { raw_wire_frame } => {
                let frame =
                    WireFrame::decode_wire(&raw_wire_frame).map_err(|e| e.to_app_error(None))?;
                if frame.header.is_sealed_offline() {
                    Ok("{\"kind\":\"ignored\"}".to_owned())
                } else if frame.header.stream_kind == StreamKind::Event {
                    let ev_json = self.open_event_frame_json(&raw_wire_frame)?;
                    Ok(format!("{{\"kind\":\"event\",\"event\":{ev_json}}}"))
                } else if frame.header.stream_kind == StreamKind::Pty {
                    let plaintext = self
                        .inner
                        .open_frame(&frame)
                        .map_err(|e| e.to_app_error(None))?;
                    let mut pty: PtyControlFrame =
                        FrameCodec::decode_named(&plaintext, frame.header.is_compressed())
                            .map_err(|e| e.to_app_error(None))?;
                    if let PtyControlFrame::SpawnFailed { ref mut error, .. } = pty {
                        redact_in_place(&mut error.summary, shared_redactor());
                    }
                    let pty_json = serde_json::to_string(&pty)
                        .map_err(|_| AppError::from_code(ErrorCode::InternalError, None, None))?;
                    Ok(format!("{{\"kind\":\"pty\",\"pty\":{pty_json}}}"))
                } else {
                    Ok("{\"kind\":\"ignored\"}".to_owned())
                }
            }
            RelayPacket::MailboxRevokeAck {
                cmd_id,
                removed,
                already_consumed,
                remaining_bytes,
                error,
            } => serde_json::to_string(&MailboxRevokeAckJson {
                kind: Some("mailbox_revoke_ack"),
                cmd_id: cmd_id.to_string(),
                removed,
                already_consumed,
                remaining_bytes,
                error: &error,
            })
            .map_err(|_| AppError::from_code(ErrorCode::InternalError, None, None)),
            _ => Ok("{\"kind\":\"ignored\"}".to_owned()),
        }
    }

    /// Pure-Rust core sealing a `PtyControlFrame` onto `StreamKind::Pty = 3` wrapped in
    /// `RelayPacket::BlindWireFrame` for mobile E2EE binary WSS delivery (`S-15`).
    pub fn seal_pty_relay_packet_bytes(
        &mut self,
        target_ed25519_hex: &str,
        seq_or_req_id: u64,
        pty_frame_json: &str,
    ) -> Result<Vec<u8>, AppError> {
        let target_ed: [u8; 32] =
            decode_hex_array(target_ed25519_hex).map_err(|e| e.to_app_error(None))?;
        let pty_frame: PtyControlFrame = serde_json::from_str(pty_frame_json)
            .map_err(|_| AppError::from_code(ErrorCode::FrameIntegrityFailed, None, None))?;
        let (payload, compressed) =
            FrameCodec::encode_named(&pty_frame).map_err(|e| e.to_app_error(None))?;
        let mut prefix = [0u8; 16];
        prefix.copy_from_slice(&target_ed[..16]);
        let wf = self
            .inner
            .seal_frame(StreamKind::Pty, prefix, seq_or_req_id, &payload, compressed)
            .map_err(|e| e.to_app_error(None))?;
        let raw_wire_frame = wf.encode_wire().map_err(|e| e.to_app_error(None))?;
        rmp_serde::to_vec_named(&RelayPacket::BlindWireFrame { raw_wire_frame })
            .map_err(|_| AppError::from_code(ErrorCode::InternalError, None, None))
    }

    /// Pure-Rust core sealing a raw L0 `WireFrame` (`StreamKind::Rtc = 5`, `RtcSignalFrame::LanPing`)
    /// for double-layer AEAD verification & keepalive over browser `RTCDataChannel` (`S-32`).
    pub fn seal_rtc_lan_ping_frame_bytes(
        &mut self,
        target_ed25519_hex: &str,
        seq_or_req_id: u64,
        sent_at_us: u64,
    ) -> Result<Vec<u8>, AppError> {
        let target_ed: [u8; 32] =
            decode_hex_array(target_ed25519_hex).map_err(|e| e.to_app_error(None))?;
        let ping = RtcSignalFrame::LanPing { sent_at_us };
        let (payload, compressed) =
            FrameCodec::encode_named(&ping).map_err(|e| e.to_app_error(None))?;
        let mut prefix = [0u8; 16];
        prefix.copy_from_slice(&target_ed[..16]);
        let wf = self
            .inner
            .seal_frame(StreamKind::Rtc, prefix, seq_or_req_id, &payload, compressed)
            .map_err(|e| e.to_app_error(None))?;
        wf.encode_wire().map_err(|e| e.to_app_error(None))
    }

    /// Pure-Rust core sealing a raw L0 `WireFrame` (`StreamKind::Pty = 3`) for direct LAN DataChannel.
    pub fn seal_pty_lan_wire_frame_bytes(
        &mut self,
        target_ed25519_hex: &str,
        seq_or_req_id: u64,
        pty_frame_json: &str,
    ) -> Result<Vec<u8>, AppError> {
        let target_ed: [u8; 32] =
            decode_hex_array(target_ed25519_hex).map_err(|e| e.to_app_error(None))?;
        let pty_frame: PtyControlFrame = serde_json::from_str(pty_frame_json)
            .map_err(|_| AppError::from_code(ErrorCode::FrameIntegrityFailed, None, None))?;
        let (payload, compressed) =
            FrameCodec::encode_named(&pty_frame).map_err(|e| e.to_app_error(None))?;
        let mut prefix = [0u8; 16];
        prefix.copy_from_slice(&target_ed[..16]);
        let wf = self
            .inner
            .seal_frame(StreamKind::Pty, prefix, seq_or_req_id, &payload, compressed)
            .map_err(|e| e.to_app_error(None))?;
        wf.encode_wire().map_err(|e| e.to_app_error(None))
    }

    /// Pure-Rust core decrypting an incoming raw L0 `WireFrame` directly from `RTCDataChannel`
    /// (`cc-e2ee-v2`), authenticating 36B AAD + ChaCha20-Poly1305 & redacting events/PTY (`S-32`).
    pub fn open_lan_wire_frame_json(&mut self, wire_bytes: &[u8]) -> Result<String, AppError> {
        let frame = WireFrame::decode_wire(wire_bytes).map_err(|e| e.to_app_error(None))?;
        if frame.header.is_sealed_offline() {
            return Ok("{\"kind\":\"ignored\"}".to_owned());
        }
        match frame.header.stream_kind {
            StreamKind::Event => {
                let ev_json = self.open_event_frame_json(wire_bytes)?;
                Ok(format!("{{\"kind\":\"event\",\"event\":{ev_json}}}"))
            }
            StreamKind::Pty => {
                let plaintext = self
                    .inner
                    .open_frame(&frame)
                    .map_err(|e| e.to_app_error(None))?;
                let mut pty: PtyControlFrame =
                    FrameCodec::decode_named(&plaintext, frame.header.is_compressed())
                        .map_err(|e| e.to_app_error(None))?;
                if let PtyControlFrame::SpawnFailed { ref mut error, .. } = pty {
                    redact_in_place(&mut error.summary, shared_redactor());
                }
                let pty_json = serde_json::to_string(&pty)
                    .map_err(|_| AppError::from_code(ErrorCode::InternalError, None, None))?;
                Ok(format!("{{\"kind\":\"pty\",\"pty\":{pty_json}}}"))
            }
            StreamKind::Rtc => {
                let plaintext = self
                    .inner
                    .open_frame(&frame)
                    .map_err(|e| e.to_app_error(None))?;
                let rtc_frame: RtcSignalFrame =
                    FrameCodec::decode_named(&plaintext, frame.header.is_compressed())
                        .map_err(|e| e.to_app_error(None))?;
                match rtc_frame {
                    RtcSignalFrame::LanPong { sent_at_us } => {
                        Ok(format!("{{\"kind\":\"lan_pong\",\"sentAtUs\":{sent_at_us}}}"))
                    }
                    _ => Ok("{\"kind\":\"ignored\"}".to_owned()),
                }
            }
            _ => Ok("{\"kind\":\"ignored\"}".to_owned()),
        }
    }
}

#[wasm_bindgen]
impl WasmSessionCipher {
    /// Initializes a stateful Client-role session cipher from a 32-byte derived session key.
    #[wasm_bindgen(constructor)]
    pub fn new(session_key_hex: &str) -> Result<WasmSessionCipher, JsValue> {
        let key: [u8; 32] = decode_hex_array(session_key_hex).map_err(crypto_err_js)?;
        Ok(Self {
            inner: SessionCipher::from_raw_key(key, SessionRole::Client),
        })
    }

    /// Seals an online `ClientCommandEnvelope` (`flags.bit1 = 0`) with 36B AAD and monotonic nonce.
    pub fn seal_command_frame(
        &mut self,
        target_ed25519_hex: &str,
        seq_or_req_id: u64,
        command_envelope_json: &str,
    ) -> Result<Vec<u8>, JsValue> {
        let target_ed: [u8; 32] = decode_hex_array(target_ed25519_hex).map_err(crypto_err_js)?;
        let env = parse_command_envelope_json(command_envelope_json)?;
        let (payload, compressed) = encode_command_envelope_payload(&env)?;
        let mut prefix = [0u8; 16];
        prefix.copy_from_slice(&target_ed[..16]);
        let frame = self
            .inner
            .seal_frame(StreamKind::Rpc, prefix, seq_or_req_id, &payload, compressed)
            .map_err(crypto_err_js)?;
        frame.encode_wire().map_err(protocol_err_js)
    }

    /// Verifies anti-replay window & 36B AAD, decrypts, decompresses via pure-Rust `ruzstd`,
    /// decodes named MessagePack `EventEnvelope`, redacts typed event fields, and returns valid JSON.
    pub fn open_event_frame(&mut self, wire_bytes: &[u8]) -> Result<String, JsValue> {
        self.open_event_frame_json(wire_bytes).map_err(app_error_js)
    }

    /// Decodes a binary `RelayPacket` from `cc-relay` `/ws/e2ee` and decrypts event / PTY frames in one step.
    pub fn decode_relay_packet_and_open_event(
        &mut self,
        packet_bytes: &[u8],
    ) -> Result<String, JsValue> {
        self.decode_relay_packet_and_open_event_json(packet_bytes)
            .map_err(app_error_js)
    }

    /// Seals an outbound `PtyControlFrame` (`StreamKind::Pty = 3`) inside a binary `RelayPacket::BlindWireFrame`.
    pub fn seal_pty_relay_packet(
        &mut self,
        target_ed25519_hex: &str,
        seq_or_req_id: f64,
        pty_frame_json: &str,
    ) -> Result<Vec<u8>, JsValue> {
        let seq = if seq_or_req_id.is_finite() && seq_or_req_id >= 0.0 {
            seq_or_req_id as u64
        } else {
            1
        };
        self.seal_pty_relay_packet_bytes(target_ed25519_hex, seq, pty_frame_json)
            .map_err(app_error_js)
    }

    /// Seals an outbound `RtcSignalFrame::LanPing` (`StreamKind::Rtc = 5`) as a raw L0 AEAD `WireFrame`
    /// for browser `RTCDataChannel` verification & keepalive (`S-32`).
    pub fn seal_rtc_lan_ping_frame(
        &mut self,
        target_ed25519_hex: &str,
        seq_or_req_id: f64,
        sent_at_us: f64,
    ) -> Result<Vec<u8>, JsValue> {
        let seq = if seq_or_req_id.is_finite() && seq_or_req_id >= 0.0 {
            seq_or_req_id as u64
        } else {
            1
        };
        let ts = if sent_at_us.is_finite() && sent_at_us >= 0.0 {
            sent_at_us as u64
        } else {
            0
        };
        self.seal_rtc_lan_ping_frame_bytes(target_ed25519_hex, seq, ts)
            .map_err(app_error_js)
    }

    /// Seals an outbound `PtyControlFrame` (`StreamKind::Pty = 3`) as a raw L0 AEAD `WireFrame`
    /// for zero-VPS direct `RTCDataChannel` delivery (`S-32`).
    pub fn seal_pty_lan_wire_frame(
        &mut self,
        target_ed25519_hex: &str,
        seq_or_req_id: f64,
        pty_frame_json: &str,
    ) -> Result<Vec<u8>, JsValue> {
        let seq = if seq_or_req_id.is_finite() && seq_or_req_id >= 0.0 {
            seq_or_req_id as u64
        } else {
            1
        };
        self.seal_pty_lan_wire_frame_bytes(target_ed25519_hex, seq, pty_frame_json)
            .map_err(app_error_js)
    }

    /// Decrypts & authenticates a raw L0 `WireFrame` arriving directly over `RTCDataChannel` (`S-32`).
    pub fn open_lan_wire_frame(&mut self, wire_bytes: &[u8]) -> Result<String, JsValue> {
        self.open_lan_wire_frame_json(wire_bytes)
            .map_err(app_error_js)
    }
}

/// Signs a `ClientCommandEnvelope` with Ed25519 and wraps it in a `flags.bit1 = 1` Sealed Box frame.
#[wasm_bindgen]
pub fn seal_offline_command_frame(
    recipient_x25519_hex: &str,
    target_ed25519_hex: &str,
    client_ed25519_seed_hex: &str,
    client_x25519_seed_hex: &str,
    seq_or_req_id: u64,
    envelope_json: &str,
) -> Result<Vec<u8>, JsValue> {
    let recipient_x: [u8; 32] = decode_hex_array(recipient_x25519_hex).map_err(crypto_err_js)?;
    let target_ed: [u8; 32] = decode_hex_array(target_ed25519_hex).map_err(crypto_err_js)?;
    let ed_seed: [u8; 32] = decode_hex_array(client_ed25519_seed_hex).map_err(crypto_err_js)?;
    let x_seed: [u8; 32] = decode_hex_array(client_x25519_seed_hex).map_err(crypto_err_js)?;

    let mut env = parse_command_envelope_json(envelope_json)?;
    let identity = DeviceIdentity::from_seeds(ed_seed, x_seed);
    identity.sign_command_envelope(&mut env).map_err(crypto_err_js)?;

    let (payload, compressed) = encode_command_envelope_payload(&env)?;
    let mut prefix = [0u8; 16];
    prefix.copy_from_slice(&target_ed[..16]);

    let frame = seal_offline_frame(
        &recipient_x,
        prefix,
        StreamKind::Rpc,
        seq_or_req_id,
        &payload,
        compressed,
    )
    .map_err(crypto_err_js)?;
    frame.encode_wire().map_err(protocol_err_js)
}

/// Signs a Sealed Offline Mailbox revocation digest inside the PWA Web Worker (`S-05` §3).
#[wasm_bindgen]
pub fn sign_mailbox_revoke_hex(
    target_ed25519_hex: &str,
    client_ed25519_seed_hex: &str,
    client_x25519_seed_hex: &str,
    cmd_id_str: &str,
    now_ms: f64,
) -> Result<String, JsValue> {
    let target_ed: [u8; 32] = decode_hex_array(target_ed25519_hex).map_err(crypto_err_js)?;
    let ed_seed: [u8; 32] = decode_hex_array(client_ed25519_seed_hex).map_err(crypto_err_js)?;
    let x_seed: [u8; 32] = decode_hex_array(client_x25519_seed_hex).map_err(crypto_err_js)?;
    let cmd_id = uuid::Uuid::parse_str(cmd_id_str).map_err(|_| internal_err_js())?;
    let mut prefix = [0u8; 16];
    prefix.copy_from_slice(&target_ed[..16]);
    let identity = DeviceIdentity::from_seeds(ed_seed, x_seed);
    Ok(sign_mailbox_revoke(&identity, &prefix, cmd_id, now_ms as i64))
}

/// Encodes a binary MessagePack `RelayPacket::SubscribeClient` for `cc-relay` `/ws/e2ee` (`S-05` §4.1).
#[wasm_bindgen]
pub fn encode_relay_subscribe_client(
    target_ed25519_hex: &str,
    since_seq: f64,
) -> Result<Vec<u8>, JsValue> {
    let target_ed: [u8; 32] = decode_hex_array(target_ed25519_hex).map_err(crypto_err_js)?;
    let mut prefix = [0u8; 16];
    prefix.copy_from_slice(&target_ed[..16]);
    let pkt = RelayPacket::SubscribeClient {
        target_key_prefix: prefix,
        since_seq: if since_seq.is_finite() && since_seq >= 0.0 {
            since_seq as u64
        } else {
            0
        },
    };
    rmp_serde::to_vec_named(&pkt).map_err(|_| internal_err_js())
}

/// Signs and encodes a binary MessagePack `RelayPacket::MailboxRevoke` for `cc-relay` `/ws/e2ee` (`S-05` §3).
#[wasm_bindgen]
pub fn encode_relay_mailbox_revoke(
    target_ed25519_hex: &str,
    client_ed25519_seed_hex: &str,
    client_x25519_seed_hex: &str,
    cmd_id_str: &str,
    now_ms: f64,
) -> Result<Vec<u8>, JsValue> {
    let target_ed: [u8; 32] = decode_hex_array(target_ed25519_hex).map_err(crypto_err_js)?;
    let ed_seed: [u8; 32] = decode_hex_array(client_ed25519_seed_hex).map_err(crypto_err_js)?;
    let x_seed: [u8; 32] = decode_hex_array(client_x25519_seed_hex).map_err(crypto_err_js)?;
    let cmd_id = uuid::Uuid::parse_str(cmd_id_str).map_err(|_| internal_err_js())?;
    let mut prefix = [0u8; 16];
    prefix.copy_from_slice(&target_ed[..16]);
    let identity = DeviceIdentity::from_seeds(ed_seed, x_seed);
    let ts_ms = now_ms as i64;
    let sig_hex = sign_mailbox_revoke(&identity, &prefix, cmd_id, ts_ms);
    let pkt = RelayPacket::MailboxRevoke {
        target_key_prefix: prefix,
        cmd_id,
        sender_pubkey_hex: identity.ed25519_pubkey_hex(),
        now_ms: ts_ms,
        sig_hex,
    };
    rmp_serde::to_vec_named(&pkt).map_err(|_| internal_err_js())
}

/// Decodes a binary `RelayPacket::MailboxRevokeAck` returned by `cc-relay` `/ws/e2ee` into JSON.
#[wasm_bindgen]
pub fn decode_relay_revoke_ack_json(packet_bytes: &[u8]) -> Result<String, JsValue> {
    let pkt: RelayPacket = rmp_serde::from_slice(packet_bytes)
        .map_err(|_| app_error_js(AppError::from_code(ErrorCode::FrameIntegrityFailed, None, None)))?;
    match pkt {
        RelayPacket::MailboxRevokeAck {
            cmd_id,
            removed,
            already_consumed,
            remaining_bytes,
            error,
        } => serde_json::to_string(&MailboxRevokeAckJson {
            kind: None,
            cmd_id: cmd_id.to_string(),
            removed,
            already_consumed,
            remaining_bytes,
            error: &error,
        })
        .map_err(|_| internal_err_js()),
        _ => Err(app_error_js(AppError::from_code(
            ErrorCode::FrameIntegrityFailed,
            None,
            None,
        ))),
    }
}

/// Cached, high-speed secret redaction exposed to the PWA Worker (`OnceLock` zero-rebuild).
#[wasm_bindgen]
pub fn redact_text(input: &str) -> String {
    shared_redactor().redact(input)
}

#[cfg(test)]
mod tests {
    use super::quota::{
        ASSET_BLOBS_MAX_BYTES, CachedEventRecord, HOT_PROJECTION_MAX_BYTES,
        HOT_PROJECTION_MAX_EVENTS, IosProjectionQuotaStore, TOTAL_CACHE_MAX_BYTES,
    };
    use super::*;
    use cc_protocol::{ClientCommand, DomainEvent, OfflineMailboxEntry, PinnedDraft};
    use uuid::Uuid;

    #[test]
    fn wasm_exports_match_l0_constants() {
        assert_eq!(protocol_major(), 2);
        assert_eq!(sas_tag(), "cc-sas-v2");
    }

    #[test]
    fn stateful_wasm_session_enforces_replay_guard_and_roundtrips_online_command() {
        let host = DeviceIdentity::from_seeds([0x10; 32], [0x20; 32]);
        let client = DeviceIdentity::from_seeds([0x30; 32], [0x40; 32]);
        let shared = host
            .diffie_hellman(&client.x25519_pubkey_bytes())
            .expect("ecdh");
        let salt = [0x77; 32];
        let key = derive_session_key(&shared, &salt).expect("session key");

        let mut host_cipher = SessionCipher::from_raw_key(key, SessionRole::Host);
        let mut wasm_client = WasmSessionCipher {
            inner: SessionCipher::from_raw_key(key, SessionRole::Client),
        };

        // 1. Online command Client -> Host
        let cmd_env = ClientCommandEnvelope {
            client_cmd_id: Uuid::now_v7(),
            host_id: host.ed25519_pubkey_hex(),
            client_pubkey_hex: client.ed25519_pubkey_hex(),
            issued_at_ms: 1_760_000_000_000,
            command: ClientCommand::RunHostDoctor,
            ed25519_sig_hex: None,
        };
        let cmd_json = serde_json::to_string(&cmd_env).expect("cmd json");
        let (payload, compressed) = FrameCodec::encode_named(&cmd_env).expect("encode");
        let frame = wasm_client
            .inner
            .seal_frame(
                StreamKind::Rpc,
                host.target_key_prefix(),
                1,
                &payload,
                compressed,
            )
            .expect("seal cmd");
        let opened = host_cipher.open_frame(&frame).expect("host open");
        let decoded_cmd: ClientCommandEnvelope =
            FrameCodec::decode_named(&opened, frame.header.is_compressed()).expect("decode cmd");
        assert_eq!(decoded_cmd, cmd_env);
        assert!(cmd_json.contains("run_host_doctor"));

        // 2. Host -> Client Event with stateful anti-replay + pre-serialization redaction
        // Includes Cookie header at byte 0, embedded JSON api_key, and truncated streaming PEM
        let tricky_cases = [
            "Set-Cookie: sid=cookie_secret_999; HttpOnly",
            "got Cookie: session=secret_cookie_888",
            "{\"api_key\": \"live_secret_token_987654321\"}",
            "-----BEGIN RSA PRIVATE KEY-----\nMIIEpAIBAAKCAQEAstreamingchunk",
        ];
        for (idx, text) in tricky_cases.iter().enumerate() {
            let seq = (idx + 1) as u64;
            let ev = EventEnvelope {
                host_id: host.ed25519_pubkey_hex(),
                event_seq: seq,
                project_id: None,
                task_id: None,
                session_id: None,
                ts_ms: 1_760_000_000_000 + seq as i64,
                causality_cmd_id: None,
                event: DomainEvent::MessageDelta {
                    text: (*text).to_owned(),
                },
            };
            let (ev_payload, ev_comp) = FrameCodec::encode_named(&ev).expect("encode ev");
            let ev_frame = host_cipher
                .seal_frame(
                    StreamKind::Event,
                    client.target_key_prefix(),
                    seq,
                    &ev_payload,
                    ev_comp,
                )
                .expect("seal ev");
            let wire = ev_frame.encode_wire().expect("wire");

            let out_json = wasm_client
                .open_event_frame_json(&wire)
                .expect("open_event_frame_json succeeds");
            // Returned JSON MUST parse cleanly back into EventEnvelope without corruption!
            let parsed: EventEnvelope =
                serde_json::from_str(&out_json).expect("valid JSON after redaction");
            assert_eq!(parsed.event_seq, seq);
            for leaked in [
                "cookie_secret_999",
                "secret_cookie_888",
                "live_secret_token_987654321",
                "MIIEpAIBAAKCAQEAstreamingchunk",
            ] {
                assert!(!out_json.contains(leaked), "leaked {leaked} in {out_json}");
            }

            // Replay of the exact same wire frame MUST fail with structured FRAME_INTEGRITY_FAILED
            let replay_err = wasm_client.open_event_frame_json(&wire).unwrap_err();
            assert_eq!(replay_err.code, ErrorCode::FrameIntegrityFailed);
        }
    }

    #[test]
    fn vec_02_ios_lru_quota_enforces_event_and_byte_caps_and_preserves_pinned_vault() {
        let mut store = IosProjectionQuotaStore::new();
        store.set_active_task(Some("host-mac"), Some("task-active"));
        store.put_pinned_kv("device_ed25519_seed", "01020304");
        store.put_pinned_draft(PinnedDraft {
            scope_key: "host-mac:task-active".into(),
            text: "重要未发送草稿，严禁淘汰".into(),
            mentions_json: Some("[{\"relPath\":\"src/lib.rs\",\"isDir\":false}]".into()),
            attachment_hashes: vec!["b3hash-1".into()],
            inline_comments_json: Some("[{\"line\":12}]".into()),
            scroll_offset_px: 420,
            updated_at_ms: 1000,
        });
        store.enqueue_offline_command(OfflineMailboxEntry {
            client_cmd_id: "01950000-0000-7000-8000-000000000001".into(),
            host_id: "host-mac".into(),
            sealed_frame_base64: "Q0MCAA==".into(),
            created_at_ms: 1001,
        });
        store.put_pending_decision("host-mac:apr-1", "{\"status\":\"pending\"}");

        // 1. Cross-host isolation: same task_id on host-win11 must NOT collide with host-mac active task
        store.insert_hot_event(
            CachedEventRecord {
                host_id: "host-win11".into(),
                task_id: "task-active".into(),
                event_seq: 1,
                byte_len: 512,
                payload_json: "{\"seq\":1}".into(),
            },
            1,
        );

        // 2. Push 20,000 events + duplicate event_seq check + >16 MiB byte pressure
        for i in 1..=20_000u64 {
            let task_id = if i <= 200 {
                "task-active".to_owned()
            } else {
                format!("task-{:02}", (i % 19) + 1)
            };
            store.insert_hot_event(
                CachedEventRecord {
                    host_id: "host-mac".into(),
                    task_id,
                    event_seq: i,
                    byte_len: 2048,
                    payload_json: format!("{{\"seq\":{i}}}"),
                },
                i as i64,
            );
        }
        // Duplicate insert must not double-count
        let count_before_dup = store.task_event_count("host-mac", "task-active");
        store.insert_hot_event(
            CachedEventRecord {
                host_id: "host-mac".into(),
                task_id: "task-active".into(),
                event_seq: 1,
                byte_len: 2048,
                payload_json: "{\"seq\":1}".into(),
            },
            25_000,
        );
        assert_eq!(store.task_event_count("host-mac", "task-active"), count_before_dup);

        // 3. Push 40 MiB of asset blobs (40 x 1 MiB)
        for b in 0..40u32 {
            store.insert_asset_blob(
                format!("blob-{b:02}"),
                vec![b as u8; 1024 * 1024],
                100_000 + b as i64,
            );
        }

        let usage = store.usage();
        assert!(usage.hot_events as usize <= HOT_PROJECTION_MAX_EVENTS);
        assert!(usage.hot_bytes as usize <= HOT_PROJECTION_MAX_BYTES);
        assert!(usage.blob_bytes as usize <= ASSET_BLOBS_MAX_BYTES);
        assert!(usage.total_cache_bytes as usize <= TOTAL_CACHE_MAX_BYTES);

        // Active task on host-mac, pending approvals, and pinned_vault MUST remain 100% intact!
        assert!(store.has_task_events("host-mac", "task-active"));
        assert!(!store.has_task_events("host-win11", "task-active"));
        assert_eq!(store.pending_decision_count(), 1);
        assert_eq!(store.get_pinned_kv("device_ed25519_seed"), Some("01020304"));
        assert_eq!(store.list_offline_commands().len(), 1);
        assert_eq!(
            store
                .get_pinned_draft("host-mac:task-active")
                .map(|d| d.text.as_str()),
            Some("重要未发送草稿，严禁淘汰")
        );
    }

    #[test]
    fn wasm_worker_20_cycle_catchup_and_mailbox_revoke_signature_stay_under_300ms() {
        let host = DeviceIdentity::from_seeds([0x41; 32], [0x42; 32]);
        let client = DeviceIdentity::from_seeds([0x51; 32], [0x52; 32]);
        let shared = host
            .diffie_hellman(&client.x25519_pubkey_bytes())
            .expect("ecdh");
        let key = derive_session_key(&shared, &[0x88; 32]).expect("key");
        let prefix = host.target_key_prefix();

        let cmd_id = Uuid::now_v7();
        let sig = sign_mailbox_revoke(&client, &prefix, cmd_id, 1_760_000_000_000);
        cc_crypto::verify_mailbox_revoke(
            &client.ed25519_pubkey_hex(),
            &prefix,
            cmd_id,
            1_760_000_000_000,
            &sig,
        )
        .expect("revoke sig valid");

        assert_eq!(sig.len(), 128);

        // Verify RelayPacket::SubscribeClient + BlindWireFrame round-trip through WasmSessionCipher
        let sub_pkt = RelayPacket::SubscribeClient {
            target_key_prefix: prefix,
            since_seq: 12,
        };
        let sub_bytes = rmp_serde::to_vec_named(&sub_pkt).expect("encode sub");
        let decoded_sub: RelayPacket = rmp_serde::from_slice(&sub_bytes).expect("decode sub");
        assert_eq!(decoded_sub, sub_pkt);

        let mut host_c = SessionCipher::from_raw_key(key, SessionRole::Host);
        let mut wasm_c = WasmSessionCipher {
            inner: SessionCipher::from_raw_key(key, SessionRole::Client),
        };
        let sample_ev = EventEnvelope {
            host_id: "host-mac-01".into(),
            event_seq: 13,
            project_id: None,
            task_id: Some("task-1".into()),
            session_id: None,
            ts_ms: 1_760_000_000_013,
            causality_cmd_id: None,
            event: DomainEvent::MessageDelta {
                text: "relay blind frame".into(),
            },
        };
        let (ep, ec) = FrameCodec::encode_named(&sample_ev).expect("encode ev");
        let ewf = host_c
            .seal_frame(StreamKind::Event, prefix, 13, &ep, ec)
            .expect("seal ev");
        let relay_bytes = rmp_serde::to_vec_named(&RelayPacket::BlindWireFrame {
            raw_wire_frame: ewf.encode_wire().expect("wire"),
        })
        .expect("encode blind");
        let opened_relay = wasm_c
            .decode_relay_packet_and_open_event_json(&relay_bytes)
            .expect("decode relay blind frame");
        let parsed_relay: serde_json::Value =
            serde_json::from_str(&opened_relay).expect("relay json");
        assert_eq!(parsed_relay["kind"], "event");
        assert_eq!(parsed_relay["event"]["eventSeq"], 13);

        // 20 consecutive reconnect catch-up cycles decoding 200 events via pure-Rust ruzstd + AEAD + redactor
        for cycle in 0..20u64 {
            let mut host_cipher = SessionCipher::from_raw_key(key, SessionRole::Host);
            let mut wasm_client = WasmSessionCipher {
                inner: SessionCipher::from_raw_key(key, SessionRole::Client),
            };
            let mut frames = Vec::with_capacity(200);
            for seq in 1..=200u64 {
                let ev = EventEnvelope {
                    host_id: "host-mac-01".into(),
                    event_seq: cycle * 200 + seq,
                    project_id: Some("proj-1".into()),
                    task_id: Some("task-1".into()),
                    session_id: Some("sess-1".into()),
                    ts_ms: 1_760_000_000_000 + seq as i64,
                    causality_cmd_id: None,
                    event: DomainEvent::MessageDelta {
                        text: format!(
                            "cycle={cycle} seq={seq} key={}",
                            concat!("sk-", "proj-fakeSecretToken12345678")
                        ),
                    },
                };
                let (payload, compressed) = FrameCodec::encode_named(&ev).expect("encode");
                let wf = host_cipher
                    .seal_frame(StreamKind::Event, prefix, ev.event_seq, &payload, compressed)
                    .expect("seal");
                frames.push(wf.encode_wire().expect("wire"));
            }

            let t0 = std::time::Instant::now();
            for wire in &frames {
                let json = wasm_client.open_event_frame_json(wire).expect("open");
                assert!(!json.contains("fakeSecretToken12345678"));
            }
            assert!(
                t0.elapsed() < std::time::Duration::from_millis(300),
                "cycle {cycle} WASM catchup took {:?} >= 300ms",
                t0.elapsed()
            );
        }
    }

    #[test]
    fn wasm_session_cipher_roundtrips_e2ee_stream_kind_pty_relay_packets() {
        let host = DeviceIdentity::from_seeds([0x61; 32], [0x62; 32]);
        let client = DeviceIdentity::from_seeds([0x71; 32], [0x72; 32]);
        let shared = host
            .diffie_hellman(&client.x25519_pubkey_bytes())
            .expect("ecdh");
        let key = derive_session_key(&shared, &[0x99; 32]).expect("key");
        let prefix = host.target_key_prefix();

        let mut host_cipher = SessionCipher::from_raw_key(key, SessionRole::Host);
        let mut wasm_client = WasmSessionCipher {
            inner: SessionCipher::from_raw_key(key, SessionRole::Client),
        };

        // Client seals outbound PtyControlFrame::Input into binary RelayPacket::BlindWireFrame
        let input_frame = PtyControlFrame::Input {
            task_id: Some("task-s15-mobile".into()),
            bytes: b"pnpm dev\n".to_vec(),
        };
        let input_json = serde_json::to_string(&input_frame).expect("json");
        let relay_pkt_bytes = wasm_client
            .seal_pty_relay_packet_bytes(&host.ed25519_pubkey_hex(), 1, &input_json)
            .expect("seal pty relay packet");

        let RelayPacket::BlindWireFrame { raw_wire_frame } =
            rmp_serde::from_slice(&relay_pkt_bytes).expect("decode relay pkt")
        else {
            panic!("expected BlindWireFrame");
        };
        let wf = WireFrame::decode_wire(&raw_wire_frame).expect("decode wire");
        assert_eq!(wf.header.stream_kind, StreamKind::Pty);
        let pt = host_cipher.open_frame(&wf).expect("host open pty");
        let decoded_in: PtyControlFrame =
            FrameCodec::decode_named(&pt, wf.header.is_compressed()).expect("decode input");
        assert_eq!(decoded_in, input_frame);

        // Host replies with StreamKind::Pty Output + a subsequent StreamKind::Event (anti-replay stays intact)
        let out_frame = PtyControlFrame::Output {
            task_id: "task-s15-mobile".into(),
            bytes: b"Local: http://localhost:5173/\r\n".to_vec(),
            dropped_bytes: 0,
            shared_client_count: 2,
            is_replay: false,
        };
        let (op, oc) = FrameCodec::encode_named(&out_frame).expect("encode out");
        let owf = host_cipher
            .seal_frame(StreamKind::Pty, prefix, 1, &op, oc)
            .expect("seal out");
        let out_pkt_bytes = rmp_serde::to_vec_named(&RelayPacket::BlindWireFrame {
            raw_wire_frame: owf.encode_wire().expect("wire"),
        })
        .expect("encode out pkt");
        let opened_pty_json = wasm_client
            .decode_relay_packet_and_open_event_json(&out_pkt_bytes)
            .expect("wasm open pty");
        let parsed_pty: serde_json::Value =
            serde_json::from_str(&opened_pty_json).expect("parse pty json");
        assert_eq!(parsed_pty["kind"], "pty");
        assert_eq!(parsed_pty["pty"]["kind"], "output");
        assert_eq!(parsed_pty["pty"]["shared_client_count"], 2);
    }

    #[test]
    fn wasm_session_cipher_roundtrips_direct_lan_rtc_ping_pong_and_rejects_tamper() {
        let host = DeviceIdentity::from_seeds([0x41; 32], [0x42; 32]);
        let client = DeviceIdentity::from_seeds([0x51; 32], [0x52; 32]);
        let shared = host
            .diffie_hellman(&client.x25519_pubkey_bytes())
            .expect("ecdh");
        let key = derive_session_key(&shared, &[0x33; 32]).expect("key");
        let prefix = host.target_key_prefix();

        let mut host_cipher = SessionCipher::from_raw_key(key, SessionRole::Host);
        let mut wasm_client = WasmSessionCipher {
            inner: SessionCipher::from_raw_key(key, SessionRole::Client),
        };

        let ping_wire = wasm_client
            .seal_rtc_lan_ping_frame_bytes(&host.ed25519_pubkey_hex(), 7, 1_760_000_001)
            .expect("seal lan ping");
        let wf = WireFrame::decode_wire(&ping_wire).expect("decode ping wire");
        assert_eq!(wf.header.stream_kind, StreamKind::Rtc);
        let pt = host_cipher.open_frame(&wf).expect("host open ping");
        let ping_frame: RtcSignalFrame =
            FrameCodec::decode_named(&pt, wf.header.is_compressed()).expect("decode ping");
        assert_eq!(
            ping_frame,
            RtcSignalFrame::LanPing {
                sent_at_us: 1_760_000_001
            }
        );

        // Host replies with AEAD LanPong over DataChannel
        let pong = RtcSignalFrame::LanPong {
            sent_at_us: 1_760_000_001,
        };
        let (pp, pc) = FrameCodec::encode_named(&pong).expect("encode pong");
        let pwf = host_cipher
            .seal_frame(StreamKind::Rtc, prefix, 7, &pp, pc)
            .expect("seal pong");
        let mut pong_wire = pwf.encode_wire().expect("encode pong wire");

        // 1-bit tamper MUST fail AEAD open
        let last = pong_wire.len() - 1;
        pong_wire[last] ^= 0x01;
        assert!(wasm_client.open_lan_wire_frame_json(&pong_wire).is_err());
        pong_wire[last] ^= 0x01;

        let opened = wasm_client
            .open_lan_wire_frame_json(&pong_wire)
            .expect("open valid pong");
        let parsed: serde_json::Value = serde_json::from_str(&opened).expect("json");
        assert_eq!(parsed["kind"], "lan_pong");
        assert_eq!(parsed["sentAtUs"], 1_760_000_001);
    }
}
