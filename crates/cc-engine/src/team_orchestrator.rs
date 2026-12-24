//! Five-Role Decoupled Team Template Validator, Quota-Aware Role Target Resolver,
//! Hard Read-Only `Reviewer`/`Supervisor` Guard, `AGENTS.md` Unified Diff Proposal &
//! Baseline-Verified Atomic Apply, and Local `rmcp` Team Runtime Bridge (`S-25` / `FD-5` / `FD-7`).
//!
//! Strictly upholds `S-25` Non-Goals & Security Invariants:
//! - `RoleSlot::Reviewer` and `RoleSlot::Supervisor` are **hard-locked to `PermissionLevel::ReadOnly`**
//!   in both template validation (`INVALID_TEAM_TEMPLATE`) and runtime execution (`ReadOnlyEnforcingApprovalHandler`),
//!   even when the parent task runs with `PermissionLevel::FullAuto`.
//! - `propose_agents_md_sync` **never writes disk** before human approval; approval re-verifies the
//!   worktree `AGENTS.md` `BLAKE3` baseline (`AGENTS_MD_BASELINE_CONFLICT` on external drift) and rejects
//!   symlinks before atomically writing via temp-file + `sync_all` + `rename`.
//! - All free-form outbound strings pass through `SecretRedactor` (`CS-10`).

use crate::plan_manager::{enforce_artifact_write_role, format_role_slot_str, validate_scoped_artifact_rel_path};
use crate::quota_router::{
    clamp_effort_for_harness, compute_effective_quota_health, effective_usage_pct,
    normalize_channel_id,
};
use crate::supervisor_scheduler::redact_supervisor_status;
use cc_adapters::{ApprovalWaitOutcome, PendingToolApprovalRequest, TurnApprovalHandler};
use cc_crypto::SecretRedactor;
use cc_protocol::{
    AgentsMdSyncProposalDto, AppError, EffectiveSettings, ErrorCode, ExecutorTriple,
    HostDoctorReport, PermissionLevel, PlanDecisionStatus, QuotaHealth, QuotaSnapshotDto, RoleSlot,
    RoleSlotBinding, TaskTeamTopologySnapshot, TeamTemplateDto, builtin_equivalence_groups,
};
use imara_diff::{Algorithm, BasicLineDiffPrinter, Diff, InternedInput, UnifiedDiffConfig};
use std::collections::HashSet;
use std::future::Future;
use std::io::Write;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use uuid::Uuid;

pub const TEAM_TEMPLATE_MIN_NAME_CHARS: usize = 2;
pub const TEAM_TEMPLATE_MAX_NAME_CHARS: usize = 64;
pub const TEAM_TEMPLATE_MAX_FALLBACKS: usize = 8;
pub const AGENTS_MD_MAX_BYTES: usize = 512 * 1024;
pub const AGENTS_MD_MAX_RATIONALE_CHARS: usize = 1_000;
pub const AGENTS_MD_ABSENT_BASELINE: &str = "absent";

pub const CORE_FIVE_ROLES: [RoleSlot; 5] = [
    RoleSlot::Orchestrator,
    RoleSlot::Designer,
    RoleSlot::Implementer,
    RoleSlot::Reviewer,
    RoleSlot::Supervisor,
];

/// Returns `true` for roles permanently locked to `PermissionLevel::ReadOnly` by architecture (`B-01` / `FD-7`).
pub fn is_forced_readonly_role(role: &RoleSlot) -> bool {
    matches!(role, RoleSlot::Reviewer | RoleSlot::Supervisor)
}

/// Returns `true` when `role` requires an `ExclusiveWriter` worktree lease (`FD-5`).
/// `Reviewer`, `Supervisor`, `Designer`, and `Orchestrator` use `SharedReader` leases.
pub fn role_requires_exclusive_writer_lease(role: &RoleSlot) -> bool {
    matches!(role, RoleSlot::Implementer | RoleSlot::Custom(_))
}

/// Canonical lease kind string projected onto `SubtaskDispatchSummary.lease_kind`.
pub fn lease_kind_for_role(role: &RoleSlot) -> &'static str {
    if role_requires_exclusive_writer_lease(role) {
        "exclusive_writer"
    } else {
        "shared_reader"
    }
}

/// Scrubs all free-form string fields inside a `TeamTemplateDto` via `SecretRedactor` (`CS-10`).
pub fn redact_team_template(template: &mut TeamTemplateDto, redactor: &SecretRedactor) {
    template.name = redactor.redact_cow(&template.name).into_owned();
    for binding in &mut template.bindings {
        if let RoleSlot::Custom(ref mut custom) = binding.role {
            *custom = redactor.redact_cow(custom).into_owned();
        }
        binding.primary_triple.model_id =
            redactor.redact_cow(&binding.primary_triple.model_id).into_owned();
        if let Some(ref mut ch) = binding.channel_id {
            *ch = redactor.redact_cow(ch).into_owned();
        }
        for fb in &mut binding.fallback_triples {
            fb.model_id = redactor.redact_cow(&fb.model_id).into_owned();
        }
    }
}

/// Scrubs all free-form string fields inside an `AgentsMdSyncProposalDto` via `SecretRedactor` (`CS-10`).
pub fn redact_agents_md_proposal(
    proposal: &mut AgentsMdSyncProposalDto,
    redactor: &SecretRedactor,
) {
    if let RoleSlot::Custom(ref mut custom) = proposal.proposed_by {
        *custom = redactor.redact_cow(custom).into_owned();
    }
    proposal.rationale = redactor.redact_cow(&proposal.rationale).into_owned();
    proposal.unified_diff = redactor.redact_cow(&proposal.unified_diff).into_owned();
    proposal.proposed_content = redactor.redact_cow(&proposal.proposed_content).into_owned();
    if let Some(ref mut by) = proposal.decided_by {
        *by = redactor.redact_cow(by).into_owned();
    }
}

/// Scrubs all free-form string fields inside a `TaskTeamTopologySnapshot` via `SecretRedactor` (`CS-10`).
pub fn redact_team_topology(
    topology: &mut TaskTeamTopologySnapshot,
    redactor: &SecretRedactor,
) {
    topology.template_name = redactor.redact_cow(&topology.template_name).into_owned();
    for role in &mut topology.roles {
        if let RoleSlot::Custom(ref mut custom) = role.role {
            *custom = redactor.redact_cow(custom).into_owned();
        }
        role.resolved_triple.model_id =
            redactor.redact_cow(&role.resolved_triple.model_id).into_owned();
    }
    for sub in &mut topology.subtasks {
        if let RoleSlot::Custom(ref mut custom) = sub.role {
            *custom = redactor.redact_cow(custom).into_owned();
        }
        sub.resolved_triple.model_id =
            redactor.redact_cow(&sub.resolved_triple.model_id).into_owned();
        if let Some(ref mut summary) = sub.summary {
            *summary = redactor.redact_cow(summary).into_owned();
        }
    }
    for prop in &mut topology.agents_md_proposals {
        redact_agents_md_proposal(prop, redactor);
    }
    if let Some(ref mut sup) = topology.supervisor {
        redact_supervisor_status(sup, redactor);
    }
}

/// Validates and sanitizes a `TeamTemplateDto` before Host SSoT persistence (`S-25` §三/§五).
///
/// Hard invariants:
/// - `name` trimmed length in `2..=64` chars;
/// - all 5 core roles (`Orchestrator`, `Designer`, `Implementer`, `Reviewer`, `Supervisor`) present with no duplicates;
/// - `Reviewer` and `Supervisor` MUST have `PermissionLevel::ReadOnly` (any write permission -> `INVALID_TEAM_TEMPLATE`);
/// - every primary & fallback `ExecutorTriple.model_id` is non-empty and scrubbed by `SecretRedactor`.
pub fn validate_and_sanitize_team_template(
    mut template: TeamTemplateDto,
    redactor: &SecretRedactor,
    host_id: Option<&str>,
) -> Result<TeamTemplateDto, AppError> {
    let invalid = |msg: String| {
        AppError::from_code(
            ErrorCode::InvalidTeamTemplate,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary(msg)
    };

    let clean_name = redactor.redact_cow(template.name.trim()).into_owned();
    let name_len = clean_name.chars().count();
    if !(TEAM_TEMPLATE_MIN_NAME_CHARS..=TEAM_TEMPLATE_MAX_NAME_CHARS).contains(&name_len) {
        return Err(invalid(format!(
            "团队模板名称长度需在 {TEAM_TEMPLATE_MIN_NAME_CHARS} 到 {TEAM_TEMPLATE_MAX_NAME_CHARS} 个字符之间"
        )));
    }
    template.name = clean_name;

    let raw_id = template.template_id.trim();
    if raw_id.is_empty() {
        template.template_id = format!("tpl-{}", Uuid::now_v7().simple());
    } else if raw_id.len() > 64 || raw_id.chars().any(|c| c == '\0' || c.is_control()) {
        return Err(invalid("团队模板 ID 格式无效".to_owned()));
    } else {
        template.template_id = raw_id.to_owned();
    }

    let mut seen_roles: HashSet<String> = HashSet::new();
    let mut sanitized_bindings: Vec<RoleSlotBinding> = Vec::with_capacity(template.bindings.len());

    for mut binding in template.bindings {
        if let RoleSlot::Custom(ref mut custom) = binding.role {
            let trimmed = custom.trim();
            if trimmed.is_empty() || trimmed.chars().count() > 64 {
                return Err(invalid("自定义角色名称需在 1 到 64 个字符之间".to_owned()));
            }
            *custom = redactor.redact_cow(trimmed).into_owned();
        }
        let role_key = format_role_slot_str(&binding.role);
        if !seen_roles.insert(role_key.clone()) {
            return Err(invalid(format!("团队模板存在重复角色槽位 `{role_key}`")));
        }

        // Architectural hard security boundary: Reviewer & Supervisor MUST remain ReadOnly (`S-25` §五).
        if is_forced_readonly_role(&binding.role)
            && binding.permission_level != PermissionLevel::ReadOnly
        {
            return Err(AppError::from_code(
                ErrorCode::InvalidTeamTemplate,
                host_id.map(str::to_owned),
                None,
            ));
        }

        let primary_model = binding.primary_triple.model_id.trim();
        if primary_model.is_empty() || primary_model.chars().count() > 128 {
            return Err(invalid(format!(
                "角色 `{role_key}` 未绑定有效的主执行模型"
            )));
        }
        binding.primary_triple.model_id = redactor.redact_cow(primary_model).into_owned();

        binding.channel_id = binding
            .channel_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| redactor.redact_cow(s).into_owned());

        if binding.fallback_triples.len() > TEAM_TEMPLATE_MAX_FALLBACKS {
            return Err(invalid(format!(
                "角色 `{role_key}` 备选执行器数量不得超过 {TEAM_TEMPLATE_MAX_FALLBACKS} 个"
            )));
        }
        let mut clean_fallbacks = Vec::with_capacity(binding.fallback_triples.len());
        for mut fb in binding.fallback_triples {
            let fb_model = fb.model_id.trim();
            if fb_model.is_empty() || fb_model.chars().count() > 128 {
                return Err(invalid(format!(
                    "角色 `{role_key}` 的备选链包含无效模型名称"
                )));
            }
            fb.model_id = redactor.redact_cow(fb_model).into_owned();
            clean_fallbacks.push(fb);
        }
        binding.fallback_triples = clean_fallbacks;
        sanitized_bindings.push(binding);
    }

    for required in &CORE_FIVE_ROLES {
        let key = format_role_slot_str(required);
        if !seen_roles.contains(&key) {
            return Err(invalid(format!(
                "团队模板缺少必需的核心角色槽位 `{key}`"
            )));
        }
    }

    // Order bindings deterministically: 5 core roles first, then any custom roles.
    let mut ordered = Vec::with_capacity(sanitized_bindings.len());
    for core in &CORE_FIVE_ROLES {
        if let Some(pos) = sanitized_bindings.iter().position(|b| &b.role == core) {
            ordered.push(sanitized_bindings.remove(pos));
        }
    }
    ordered.extend(sanitized_bindings);
    template.bindings = ordered;
    redact_team_template(&mut template, redactor);
    Ok(template)
}

/// Real-time resolved runtime execution target for a single `RoleSlot` dispatch (`S-25` §一 #2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedRoleExecutionTarget {
    pub triple: ExecutorTriple,
    pub channel_id: String,
    pub permission_level: PermissionLevel,
    pub used_fallback: bool,
}

fn find_quota_health(
    harness: cc_protocol::HarnessKind,
    channel_id: &str,
    snapshots: &[QuotaSnapshotDto],
    warning_pct: u8,
    now_ms: i64,
) -> Option<(QuotaHealth, f32)> {
    let norm_ch = normalize_channel_id(Some(channel_id));
    let snap = snapshots.iter().find(|s| {
        s.harness == harness && normalize_channel_id(Some(&s.channel_id)) == norm_ch
    })?;
    let health = compute_effective_quota_health(
        snap.usage_pct,
        snap.health,
        warning_pct,
        snap.resets_at_ms,
        snap.updated_at_ms,
        now_ms,
    );
    Some((health, effective_usage_pct(snap, now_ms)))
}

fn is_candidate_exhausted(
    harness: cc_protocol::HarnessKind,
    channel_id: &str,
    snapshots: &[QuotaSnapshotDto],
    warning_pct: u8,
    now_ms: i64,
) -> bool {
    matches!(
        find_quota_health(harness, channel_id, snapshots, warning_pct, now_ms),
        Some((QuotaHealth::Exhausted, _))
    )
}

fn pick_best_non_exhausted_channel(
    harness: cc_protocol::HarnessKind,
    preferred_channel: &str,
    snapshots: &[QuotaSnapshotDto],
    warning_pct: u8,
    now_ms: i64,
) -> Option<String> {
    if !is_candidate_exhausted(harness, preferred_channel, snapshots, warning_pct, now_ms) {
        return Some(preferred_channel.to_owned());
    }
    let mut candidates: Vec<(f32, String)> = snapshots
        .iter()
        .filter(|s| s.harness == harness)
        .filter_map(|s| {
            let ch = normalize_channel_id(Some(&s.channel_id));
            let h = compute_effective_quota_health(
                s.usage_pct,
                s.health,
                warning_pct,
                s.resets_at_ms,
                s.updated_at_ms,
                now_ms,
            );
            (h != QuotaHealth::Exhausted).then(|| (effective_usage_pct(s, now_ms), ch))
        })
        .collect();
    candidates.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    candidates.into_iter().next().map(|(_, ch)| ch)
}

/// Dynamically resolves the healthiest `ExecutorTriple`, `channel_id`, and hard-enforced
/// `PermissionLevel` for `role` given the task's `TeamTemplateDto` and live `S-20` quota state.
pub fn resolve_role_execution_target(
    role: &RoleSlot,
    template: &TeamTemplateDto,
    parent_task_permission: PermissionLevel,
    quota_snapshots: &[QuotaSnapshotDto],
    settings: &EffectiveSettings,
    doctor: Option<&HostDoctorReport>,
    now_ms: i64,
) -> ResolvedRoleExecutionTarget {
    let binding = template
        .bindings
        .iter()
        .find(|b| &b.role == role)
        .or_else(|| {
            template
                .bindings
                .iter()
                .find(|b| b.role == RoleSlot::Implementer)
        })
        .or_else(|| template.bindings.first());

    let Some(binding) = binding else {
        let fallback_triple = ExecutorTriple {
            harness: cc_protocol::HarnessKind::Claude,
            model_id: "claude-sonnet-4-6".to_owned(),
            effort: cc_protocol::EffortLevel::High,
        };
        return ResolvedRoleExecutionTarget {
            triple: fallback_triple,
            channel_id: "default".to_owned(),
            permission_level: if is_forced_readonly_role(role) {
                PermissionLevel::ReadOnly
            } else {
                parent_task_permission
            },
            used_fallback: false,
        };
    };

    // Hard architectural lock: Reviewer & Supervisor are ALWAYS ReadOnly even in FullAuto parent tasks.
    let permission_level = if is_forced_readonly_role(role)
        || binding.permission_level == PermissionLevel::ReadOnly
        || parent_task_permission == PermissionLevel::ReadOnly
    {
        PermissionLevel::ReadOnly
    } else {
        parent_task_permission
    };

    let warning_pct = settings.quota_warning_pct;
    let primary_channel = normalize_channel_id(binding.channel_id.as_deref());

    // Tier 1: Role primary binding (or healthy standby channel on the same harness).
    if let Some(healthy_ch) = pick_best_non_exhausted_channel(
        binding.primary_triple.harness,
        &primary_channel,
        quota_snapshots,
        warning_pct,
        now_ms,
    ) {
        let used_fallback = healthy_ch != primary_channel;
        let mut triple = binding.primary_triple.clone();
        triple.effort =
            clamp_effort_for_harness(triple.harness, &triple.model_id, triple.effort, doctor);
        return ResolvedRoleExecutionTarget {
            triple,
            channel_id: healthy_ch,
            permission_level,
            used_fallback,
        };
    }

    // Tier 2: Explicit role-level `fallback_triples` in priority order.
    for fb in &binding.fallback_triples {
        if let Some(healthy_ch) = pick_best_non_exhausted_channel(
            fb.harness,
            "default",
            quota_snapshots,
            warning_pct,
            now_ms,
        ) {
            let mut triple = fb.clone();
            triple.effort =
                clamp_effort_for_harness(triple.harness, &triple.model_id, triple.effort, doctor);
            return ResolvedRoleExecutionTarget {
                triple,
                channel_id: healthy_ch,
                permission_level,
                used_fallback: true,
            };
        }
    }

    // Tier 3: Peer harnesses within the same `S-20` `EquivalenceGroup` (e.g. `opus-5.5`).
    let groups = if settings.equivalence_groups.is_empty() {
        builtin_equivalence_groups()
    } else {
        settings.equivalence_groups.clone()
    };
    let primary_model_lower = binding.primary_triple.model_id.to_ascii_lowercase();
    for group in &groups {
        let in_group = group.members.iter().any(|m| {
            m.harness == binding.primary_triple.harness
                && m.model_id.to_ascii_lowercase() == primary_model_lower
        });
        if !in_group {
            continue;
        }
        let mut peers: Vec<(f32, ExecutorTriple, String)> = Vec::new();
        for member in &group.members {
            if member.harness == binding.primary_triple.harness {
                continue;
            }
            if let Some(healthy_ch) = pick_best_non_exhausted_channel(
                member.harness,
                "default",
                quota_snapshots,
                warning_pct,
                now_ms,
            ) {
                let usage = find_quota_health(
                    member.harness,
                    &healthy_ch,
                    quota_snapshots,
                    warning_pct,
                    now_ms,
                )
                .map(|(_, u)| u)
                .unwrap_or(0.0);
                let mut triple = member.clone();
                triple.effort = clamp_effort_for_harness(
                    triple.harness,
                    &triple.model_id,
                    binding.primary_triple.effort,
                    doctor,
                );
                peers.push((usage, triple, healthy_ch));
            }
        }
        peers.sort_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, triple, ch)) = peers.into_iter().next() {
            return ResolvedRoleExecutionTarget {
                triple,
                channel_id: ch,
                permission_level,
                used_fallback: true,
            };
        }
    }

    // Fallback when every configured candidate is exhausted: return primary with clamped effort.
    let mut triple = binding.primary_triple.clone();
    triple.effort =
        clamp_effort_for_harness(triple.harness, &triple.model_id, triple.effort, doctor);
    ResolvedRoleExecutionTarget {
        triple,
        channel_id: primary_channel,
        permission_level,
        used_fallback: false,
    }
}

/// Checks whether a tool invocation is permitted for a hard read-only role (`Reviewer` / `Supervisor`).
/// Blocks all source-code edits and shell execution even if the parent task is `FullAuto` (`S-25` §6.1 #2).
pub fn is_readonly_role_tool_allowed(
    role: &RoleSlot,
    tool_name: &str,
    input_json: &str,
) -> Result<(), String> {
    if !is_forced_readonly_role(role) {
        return Ok(());
    }
    let lower = tool_name.trim().to_ascii_lowercase();
    let role_str = format_role_slot_str(role);

    if matches!(
        lower.as_str(),
        "read"
            | "read_file"
            | "glob"
            | "grep"
            | "search"
            | "find"
            | "ls"
            | "list_files"
            | "git_status"
            | "git_diff"
            | "get_task_status"
            | "read_artifact"
            | "request_changes"
    ) {
        return Ok(());
    }

    if *role == RoleSlot::Supervisor
        && matches!(lower.as_str(), "record_supervisor_note" | "escalate_to_user")
    {
        return Ok(());
    }

    if lower == "write_artifact"
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(input_json)
        && let Some(rel) = val.get("rel_path").and_then(|v| v.as_str())
        && let Ok(clean) = validate_scoped_artifact_rel_path(rel)
        && enforce_artifact_write_role(role, &clean).is_ok()
    {
        return Ok(());
    }

    let allowed_artifact = if *role == RoleSlot::Supervisor {
        ".agents/task/supervisor.md"
    } else {
        ".agents/task/review.md"
    };
    Err(format!(
        "ROLE_READONLY_LOCKED: 角色 `{role_str}` 受架构安全边界强制只读锁定，已拦截越权工具 `{tool_name}`（仅允许读取代码与写入 {allowed_artifact}）"
    ))
}

/// Host-layer `TurnApprovalHandler` wrapper that hard-blocks any source-mutating tool attempt
/// from `RoleSlot::Reviewer` or `RoleSlot::Supervisor` regardless of `PermissionLevel::FullAuto`.
pub struct ReadOnlyEnforcingApprovalHandler {
    role: RoleSlot,
    inner: Option<Arc<dyn TurnApprovalHandler>>,
}

impl ReadOnlyEnforcingApprovalHandler {
    pub fn new(role: RoleSlot, inner: Option<Arc<dyn TurnApprovalHandler>>) -> Self {
        Self { role, inner }
    }
}

impl TurnApprovalHandler for ReadOnlyEnforcingApprovalHandler {
    fn request_approval<'a>(
        &'a self,
        req: PendingToolApprovalRequest,
    ) -> Pin<Box<dyn Future<Output = ApprovalWaitOutcome> + Send + 'a>> {
        Box::pin(async move {
            if let Err(reason) =
                is_readonly_role_tool_allowed(&self.role, &req.tool_name, &req.input_json)
            {
                return ApprovalWaitOutcome::Rejected { reason };
            }
            if let Some(ref inner) = self.inner {
                inner.request_approval(req).await
            } else {
                ApprovalWaitOutcome::Approved {
                    updated_input_json: None,
                    added_trust_rule: None,
                }
            }
        })
    }
}

/// Computes the symlink-safe `BLAKE3` baseline and UTF-8 text of `<worktree>/AGENTS.md` without modifying disk.
pub fn compute_agents_md_baseline(
    worktree: &Path,
    host_id: Option<&str>,
) -> Result<(String, String), AppError> {
    let target = worktree.join("AGENTS.md");
    match std::fs::symlink_metadata(&target) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(AppError::from_code(
                    ErrorCode::InvalidProjectConfig,
                    host_id.map(str::to_owned),
                    None,
                )
                .with_summary("检测到仓库根 AGENTS.md 为符号链接或非常规文件，已拦截读写"));
            }
            let bytes = std::fs::read(&target).map_err(|_| {
                AppError::from_code(
                    ErrorCode::InternalError,
                    host_id.map(str::to_owned),
                    None,
                )
                .with_summary("读取仓库根 AGENTS.md 失败")
            })?;
            if bytes.len() > AGENTS_MD_MAX_BYTES {
                return Err(AppError::from_code(
                    ErrorCode::InvalidProjectConfig,
                    host_id.map(str::to_owned),
                    None,
                )
                .with_summary("仓库根 AGENTS.md 超出 512 KiB 安全大小上限"));
            }
            let text = String::from_utf8(bytes.clone()).map_err(|_| {
                AppError::from_code(
                    ErrorCode::InvalidProjectConfig,
                    host_id.map(str::to_owned),
                    None,
                )
                .with_summary("仓库根 AGENTS.md 不是有效的 UTF-8 文本文件")
            })?;
            let hex = blake3::hash(&bytes).to_hex().to_string();
            Ok((hex, text))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            Ok((AGENTS_MD_ABSENT_BASELINE.to_owned(), String::new()))
        }
        Err(_) => Err(AppError::from_code(
            ErrorCode::InternalError,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("检查仓库根 AGENTS.md 状态失败")),
    }
}

/// Builds a redacted Unified Diff `AgentsMdSyncProposalDto` without modifying `<worktree>/AGENTS.md` (`S-25` §一 #3).
#[allow(clippy::too_many_arguments)]
pub fn prepare_agents_md_proposal(
    task_id: &str,
    worktree: &Path,
    proposed_by: RoleSlot,
    rationale: &str,
    proposed_content: &str,
    now_ms: i64,
    redactor: &SecretRedactor,
    host_id: Option<&str>,
) -> Result<AgentsMdSyncProposalDto, AppError> {
    let clean_rationale = redactor.redact_cow(rationale.trim()).into_owned();
    if clean_rationale.is_empty()
        || clean_rationale.chars().count() > AGENTS_MD_MAX_RATIONALE_CHARS
    {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("AGENTS.md 规则同步提案理由不能为空且不得超过 1000 字符"));
    }
    if proposed_content.trim().is_empty() || proposed_content.len() > AGENTS_MD_MAX_BYTES {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("AGENTS.md 提议内容不能为空且不得超过 512 KiB"));
    }

    let clean_content = redactor.redact_cow(proposed_content).into_owned();
    let (baseline_blake3, current_content) = compute_agents_md_baseline(worktree, host_id)?;
    let clean_current = redactor.redact_cow(&current_content).into_owned();

    let input = InternedInput::new(clean_current.as_str(), clean_content.as_str());
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);
    let hunk_body = diff
        .unified_diff(
            &BasicLineDiffPrinter(&input.interner),
            UnifiedDiffConfig::default(),
            &input,
        )
        .to_string();
    let unified_diff = if hunk_body.trim().is_empty() {
        "--- a/AGENTS.md\n+++ b/AGENTS.md\n(no line changes)\n".to_owned()
    } else {
        format!("--- a/AGENTS.md\n+++ b/AGENTS.md\n{hunk_body}")
    };

    let mut proposal = AgentsMdSyncProposalDto {
        proposal_id: format!("amd-{}", Uuid::now_v7().simple()),
        task_id: task_id.to_owned(),
        proposed_by,
        rationale: clean_rationale,
        baseline_blake3,
        unified_diff,
        proposed_content: clean_content,
        status: PlanDecisionStatus::PendingApproval,
        decided_by: None,
        created_at_ms: now_ms,
    };
    redact_agents_md_proposal(&mut proposal, redactor);
    Ok(proposal)
}

/// Re-verifies `<worktree>/AGENTS.md` baseline `BLAKE3` (aborting with `AGENTS_MD_BASELINE_CONFLICT`
/// on any external modification) and atomically writes the approved redacted content via temp-file +
/// `sync_all` + `rename` (`S-25` §一 #3 / §五).
pub fn apply_approved_agents_md_proposal(
    worktree: &Path,
    proposal: &AgentsMdSyncProposalDto,
    redactor: &SecretRedactor,
    host_id: Option<&str>,
) -> Result<String, AppError> {
    let (current_baseline, _) = compute_agents_md_baseline(worktree, host_id)?;
    if current_baseline != proposal.baseline_blake3 {
        return Err(AppError::from_code(
            ErrorCode::AgentsMdBaselineConflict,
            host_id.map(str::to_owned),
            None,
        ));
    }

    let safe_content = redactor.redact_cow(&proposal.proposed_content).into_owned();
    let tmp_path = worktree.join(format!(".AGENTS.md.tmp-{}", Uuid::now_v7().simple()));
    let target_path = worktree.join("AGENTS.md");

    let write_res: Result<(), std::io::Error> = (|| {
        let mut f = std::fs::File::create(&tmp_path)?;
        f.write_all(safe_content.as_bytes())?;
        f.sync_all()?;
        Ok(())
    })();
    if write_res.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(AppError::from_code(
            ErrorCode::InternalError,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("写入临时 AGENTS.md 文件失败，原文件未受影响"));
    }

    if let Ok(meta) = std::fs::symlink_metadata(&target_path)
        && meta.file_type().is_symlink()
    {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("检测到目标 AGENTS.md 为符号链接，已中止原子覆写"));
    }

    if std::fs::rename(&tmp_path, &target_path).is_err() {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(AppError::from_code(
            ErrorCode::InternalError,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("原子落盘 AGENTS.md 失败，原文件未受影响"));
    }

    Ok(blake3::hash(safe_content.as_bytes()).to_hex().to_string())
}

/// Request payload forwarded from local `rmcp` `dispatch` tool to the Host engine (`S-25`).
#[derive(Debug, Clone)]
pub struct McpDispatchRequest {
    pub task_id: String,
    pub caller_session_id: Option<String>,
    pub role: RoleSlot,
    pub instruction: String,
    pub step_no: Option<u32>,
}

/// Immediate non-blocking reply returned by local `rmcp` `dispatch` (`S-25` §一 #2).
#[derive(Debug, Clone, serde::Serialize)]
pub struct McpDispatchReply {
    pub subtask_id: String,
    pub task_id: String,
    pub role: String,
    pub resolved_triple: ExecutorTriple,
    pub channel_id: String,
    pub lease_kind: String,
    pub status: String,
    pub waiting_write_lease: bool,
}

/// Request payload forwarded from local `rmcp` `request_changes` tool to the Host engine (`S-25`).
#[derive(Debug, Clone)]
pub struct McpRequestChangesRequest {
    pub task_id: String,
    pub caller_role: RoleSlot,
    pub caller_session_id: Option<String>,
    pub summary: String,
    pub issues: Vec<String>,
    pub target_subtask_id: Option<String>,
    pub step_no: Option<u32>,
}

/// Reply returned by local `rmcp` `request_changes` after scheduling `Implementer` rework (`S-25`).
#[derive(Debug, Clone, serde::Serialize)]
pub struct McpRequestChangesReply {
    pub rework_subtask_id: String,
    pub target_role: String,
    pub rework_count: u32,
    pub review_artifact_path: String,
}

/// Request payload forwarded from local `rmcp` `propose_agents_md_sync` tool (`S-25`).
#[derive(Debug, Clone)]
pub struct McpAgentsMdProposalRequest {
    pub task_id: String,
    pub caller_role: RoleSlot,
    pub caller_session_id: Option<String>,
    pub rationale: String,
    pub proposed_content: String,
}

/// Reply returned by local `rmcp` `propose_agents_md_sync` without mutating disk (`S-25`).
#[derive(Debug, Clone, serde::Serialize)]
pub struct McpAgentsMdProposalReply {
    pub proposal_id: String,
    pub baseline_blake3: String,
    pub status: String,
}

/// Request payload forwarded from local `rmcp` `record_supervisor_note` tool (`S-26`).
#[derive(Debug, Clone)]
pub struct McpRecordSupervisorNoteRequest {
    pub task_id: String,
    pub caller_role: RoleSlot,
    pub caller_session_id: Option<String>,
    pub trigger: cc_protocol::SupervisorTrigger,
    pub summary: String,
    pub details: Option<String>,
}

/// Reply returned by local `rmcp` `record_supervisor_note` (`S-26`).
#[derive(Debug, Clone, serde::Serialize)]
pub struct McpRecordSupervisorNoteReply {
    pub note_id: String,
    pub task_id: String,
    pub artifact_path: String,
    pub last_inspected_event_seq: u64,
}

/// Request payload forwarded from local `rmcp` `escalate_to_user` tool (`S-26`).
#[derive(Debug, Clone)]
pub struct McpEscalateToUserRequest {
    pub task_id: String,
    pub caller_role: RoleSlot,
    pub caller_session_id: Option<String>,
    pub trigger: cc_protocol::SupervisorTrigger,
    pub severity: cc_protocol::SupervisorEscalationSeverity,
    pub summary: String,
    pub suggested_action: Option<String>,
}

/// Reply returned by local `rmcp` `escalate_to_user` (`S-26`).
#[derive(Debug, Clone, serde::Serialize)]
pub struct McpEscalateToUserReply {
    pub escalation_id: String,
    pub task_id: String,
    pub escalated: bool,
    pub vapid_status: String,
}

/// Request payload forwarded from local `rmcp` `generate_image` tool (`S-27` / `GAS-03`).
#[derive(Debug, Clone)]
pub struct McpGenerateImageRequest {
    pub task_id: String,
    pub caller_role: RoleSlot,
    pub caller_session_id: Option<String>,
    pub prompt: String,
    pub reference_blake3: Option<String>,
}

/// Reply returned by local `rmcp` `generate_image` (`S-27` / `GAS-03`).
#[derive(Debug, Clone, serde::Serialize)]
pub struct McpGenerateImageReply {
    pub task_id: String,
    pub blake3_hex: String,
    pub rel_path: String,
    pub mime: String,
    pub width: u32,
    pub height: u32,
    pub byte_len: u64,
    pub state: String,
}

/// Object-safe runtime bridge allowing `TaskRoleScopedMcpHandler` (`S-24`) to invoke
/// `MinimalTaskStreamPump` multi-role orchestration (`S-25`), stateless supervisor (`S-26`),
/// & zero-Key multimodal design pipeline (`S-27`) without circular generics.
pub trait TeamMcpRuntimeBridge: Send + Sync + 'static {
    fn dispatch_subtask<'a>(
        &'a self,
        req: McpDispatchRequest,
    ) -> Pin<Box<dyn Future<Output = Result<McpDispatchReply, String>> + Send + 'a>>;

    fn request_subtask_changes<'a>(
        &'a self,
        req: McpRequestChangesRequest,
    ) -> Pin<Box<dyn Future<Output = Result<McpRequestChangesReply, String>> + Send + 'a>>;

    fn propose_agents_md_sync<'a>(
        &'a self,
        req: McpAgentsMdProposalRequest,
    ) -> Pin<Box<dyn Future<Output = Result<McpAgentsMdProposalReply, String>> + Send + 'a>>;

    fn record_supervisor_note<'a>(
        &'a self,
        req: McpRecordSupervisorNoteRequest,
    ) -> Pin<Box<dyn Future<Output = Result<McpRecordSupervisorNoteReply, String>> + Send + 'a>>;

    fn escalate_to_user<'a>(
        &'a self,
        req: McpEscalateToUserRequest,
    ) -> Pin<Box<dyn Future<Output = Result<McpEscalateToUserReply, String>> + Send + 'a>>;

    fn generate_design_image<'a>(
        &'a self,
        req: McpGenerateImageRequest,
    ) -> Pin<Box<dyn Future<Output = Result<McpGenerateImageReply, String>> + Send + 'a>>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_protocol::{EffortLevel, HarnessKind, builtin_team_templates};

    #[test]
    fn template_validator_rejects_writable_reviewer_or_supervisor() {
        let redactor = SecretRedactor::new();
        let mut tpl = builtin_team_templates().into_iter().next().expect("builtin");
        tpl.template_id = "tpl-bad".into();
        tpl.is_builtin = false;
        if let Some(rev) = tpl.bindings.iter_mut().find(|b| b.role == RoleSlot::Reviewer) {
            rev.permission_level = PermissionLevel::Supervised;
        }
        let err = validate_and_sanitize_team_template(tpl, &redactor, Some("host-1"))
            .expect_err("writable reviewer must be rejected");
        assert_eq!(err.code, ErrorCode::InvalidTeamTemplate);
    }

    #[test]
    fn resolve_role_target_falls_back_on_exhausted_quota_and_locks_readonly() {
        let tpl = builtin_team_templates().into_iter().next().expect("builtin");
        let settings = EffectiveSettings {
            host_id: "host-1".into(),
            default_triple: ExecutorTriple {
                harness: HarnessKind::Claude,
                model_id: "claude-sonnet-4-6".into(),
                effort: EffortLevel::High,
            },
            permission_level: PermissionLevel::Supervised,
            disposal_policy: cc_protocol::DisposalPolicy::CreatePr,
            relay_url: None,
            managed_clone_root: "~/.cc-agent-rs/repos".into(),
            dnd_start_hhmm: None,
            dnd_end_hhmm: None,
            dnd_timezone: None,
            equivalence_groups: builtin_equivalence_groups(),
            quota_warning_pct: 80,
        };
        let reviewer_primary = tpl
            .bindings
            .iter()
            .find(|b| b.role == RoleSlot::Reviewer)
            .expect("reviewer binding")
            .primary_triple
            .harness;
        let snapshots = vec![QuotaSnapshotDto {
            harness: reviewer_primary,
            channel_id: "default".into(),
            usage_pct: 100.0,
            health: QuotaHealth::Exhausted,
            resets_at_ms: Some(9_999_999),
            updated_at_ms: 1_000,
        }];
        let resolved = resolve_role_execution_target(
            &RoleSlot::Reviewer,
            &tpl,
            PermissionLevel::FullAuto,
            &snapshots,
            &settings,
            None,
            2_000,
        );
        assert_eq!(resolved.permission_level, PermissionLevel::ReadOnly);
        assert!(resolved.used_fallback);
        assert_ne!(resolved.triple.harness, reviewer_primary);
    }

    #[test]
    fn agents_md_proposal_detects_baseline_drift_and_applies_atomically() {
        let dir = std::env::temp_dir().join(format!("cc-s25-amd-{}", Uuid::now_v7().simple()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let redactor = SecretRedactor::new();

        std::fs::write(dir.join("AGENTS.md"), "# Rules\n- Keep tests fast.\n").expect("seed");
        let prop = prepare_agents_md_proposal(
            "task-1",
            &dir,
            RoleSlot::Orchestrator,
            "Record zero-unwrap rule",
            "# Rules\n- Keep tests fast.\n- Never unwrap in prod.\n",
            100,
            &redactor,
            Some("host-1"),
        )
        .expect("prepare");
        assert!(prop.unified_diff.contains("Never unwrap in prod."));
        assert_eq!(
            std::fs::read_to_string(dir.join("AGENTS.md")).expect("read"),
            "# Rules\n- Keep tests fast.\n"
        );

        // Simulate external edit -> must trigger AGENTS_MD_BASELINE_CONFLICT
        std::fs::write(dir.join("AGENTS.md"), "# Rules\n- Human edit.\n").expect("external edit");
        let err = apply_approved_agents_md_proposal(&dir, &prop, &redactor, Some("host-1"))
            .expect_err("must detect baseline drift");
        assert_eq!(err.code, ErrorCode::AgentsMdBaselineConflict);

        // Re-prepare on fresh baseline and apply atomically
        let fresh = prepare_agents_md_proposal(
            "task-1",
            &dir,
            RoleSlot::Implementer,
            "Keep human edit + add rule",
            "# Rules\n- Human edit.\n- Never unwrap in prod.\n",
            200,
            &redactor,
            Some("host-1"),
        )
        .expect("fresh prepare");
        let new_hash = apply_approved_agents_md_proposal(&dir, &fresh, &redactor, Some("host-1"))
            .expect("atomic apply");
        assert_eq!(new_hash.len(), 64);
        assert!(
            std::fs::read_to_string(dir.join("AGENTS.md"))
                .expect("read updated")
                .contains("Never unwrap in prod.")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn readonly_role_tool_guard_blocks_source_edit_and_allows_review_artifact() {
        assert!(is_readonly_role_tool_allowed(&RoleSlot::Reviewer, "read_file", "{}").is_ok());
        assert!(
            is_readonly_role_tool_allowed(
                &RoleSlot::Reviewer,
                "write_artifact",
                r#"{"rel_path":"review.md","content":"LGTM"}"#
            )
            .is_ok()
        );
        assert!(
            is_readonly_role_tool_allowed(
                &RoleSlot::Reviewer,
                "write_file",
                r#"{"path":"src/main.rs"}"#
            )
            .is_err()
        );
        assert!(
            is_readonly_role_tool_allowed(
                &RoleSlot::Supervisor,
                "shell",
                r#"{"cmd":"rm -rf foo"}"#
            )
            .is_err()
        );
    }
}
