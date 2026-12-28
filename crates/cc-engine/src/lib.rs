//! L4 Host orchestration engine: device pairing (`S-04`), TaskSupervisorActor, Goal 2.0,
//! quota hot-switch, 5-role team, local rmcp, and Cron.

pub mod approval_manager;
pub mod asset_store;
pub mod burnin_telemetry;
pub mod checkpoint;
pub mod cron_scheduler;
pub mod daemon_runtime;
pub mod design_pipeline;
pub mod disposal;
pub mod external_takeover;
pub mod file_index;
pub mod goal_engine;
pub mod handoff;
pub mod lease;
pub mod mcp_server;
pub mod memory_distiller;
pub mod memory_kernel;
pub mod offline_guard;
pub mod optimizer_catalog;
pub mod optimizer_gates;
pub mod optimizer_pipeline;
pub mod optimizer_scheduler;
pub mod pairing;
pub mod plan_manager;
pub mod project_manager;
pub mod qr;
pub mod quota_router;
pub mod security_audit;
pub mod settings_service;
pub mod slash_catalog;
pub mod stream_pump;
pub mod supervisor_scheduler;
pub mod task_manager;
pub mod team_orchestrator;
pub mod v1_migration;
pub mod workspace_inspector;
pub mod worktree;
pub mod worktree_gc;

pub use approval_manager::{
    ApprovalManager, ApprovalResolveOutcome, DEFAULT_APPROVAL_HIBERNATION_TIMEOUT,
    build_hibernated_wakeup_prompt, build_hibernated_wakeup_prompt_with_note,
    requires_supervised_approval, validate_updated_approval_input,
};
pub use asset_store::{
    AssetChunkIngestOutcome, MAX_ASSETS_PER_TURN, TaskAssetStore, is_valid_blake3_hex,
    mime_to_ext, probe_image_dimensions,
};
pub use burnin_telemetry::{
    BurnInTelemetrySnapshot, BurnInTelemetrySource, CutoverSignOffExecutionOutcome,
    DualTrackIsolationConfig, FakeBurnInTelemetrySource, HostBurnInTelemetryCollector,
    REQUIRED_BURNIN_DAYS, SUPPORT_CONTACT_EMAIL, build_cutover_retirement_markdown,
    compute_cutover_checklist_digest, default_golden_scenarios_all_pass, default_telemetry_source,
    evaluate_burnin_cutover_report, execute_record_cutover_signoff, redact_burnin_cutover_report,
};
pub use design_pipeline::{
    LOCAL_REFERENCE_ROLE_NAME, MAX_ADOPTED_MOCKUPS_PER_TURN, MIN_DESIGN_PROMPT_CHARS,
    load_adopted_design_attachments, promote_uploaded_design_mockup,
    validate_and_persist_design_image,
};
pub use checkpoint::{
    CapturedPostTurnTree, CapturedPreTurnTree, DELETED_FILE_SENTINEL,
    MAX_CHECKPOINT_UNTRACKED_BYTES, MAX_CHECKPOINT_WINDOW, RollbackExecutionSummary,
    capture_post_turn_tree, capture_pre_turn_tree, checkpoint_ref_name, execute_turn_rollback,
    prune_checkpoint_refs, purge_task_checkpoint_namespace, resolve_git_dir,
    sanitize_checkpoint_task_id,
};
pub use cron_scheduler::{
    CRON_DEFAULT_RUN_ONCE_GRACE_MS, CRON_MAX_MISSED_WINDOW_SCAN, CRON_MAX_PROMPT_CHARS,
    CRON_MAX_RECENT_RUNS, CRON_MAX_TITLE_CHARS, CRON_PREVIEW_COUNT, CronClock,
    CronReconcileDecision, CronTimezoneMode, ManualCronClock, SystemCronClock,
    evaluate_cron_due_window, next_cron_fire_after_ms, parse_five_field_cron,
    preview_cron_schedule, recompute_next_fire_for_enable, redact_cron_job_summary,
    validate_and_prepare_cron_job_upsert,
};
pub use daemon_runtime::{
    HostRuntimeConfig, HostRuntimeDispatch, LOCAL_HOST_DESCRIPTOR_FILENAME, LocalHostDescriptor,
    ProductionHostRuntimeDispatch, daemon_now_ms, default_live_host_capabilities,
    derive_relay_stream_session_key, generate_ephemeral_relay_stream_key,
    local_query_changed_files, local_query_diff_viewport, local_query_external_preview,
    local_query_external_sessions, local_query_host_doctor, local_query_v1_preview,
    local_query_workspace_files, read_local_host_descriptor, remove_local_host_descriptor,
    validate_path_not_legacy_v1, write_local_host_descriptor,
};
pub use disposal::{
    DisposalExecutionOutcome, GhPrAttemptOutcome, GhPrCreateRequest, GhPrProvider,
    ScriptedGhPrProvider, SystemGhPrProvider, build_compare_pr_url,
    build_merge_conflict_resolution_prompt, execute_task_disposal,
};
pub use external_takeover::{
    ExternalSyncOutcome, ExternalTakeoverOutcome, ReleaseExternalSessionCtx,
    SyncExternalSessionDeltaCtx, TakeoverExternalSessionCtx, collect_external_session_index,
    list_external_sessions, preview_external_session, release_external_session,
    sync_external_session_delta, takeover_external_session,
};
pub use cc_adapters::{
    AgyAcpAdapter, AgyAcpAdapterConfig, ClaudeAdapter, ClaudeAdapterConfig, HostDoctorProber,
    MultiHarnessAdapter, TurnImageAttachment, default_daemon_pids_dir, reap_orphan_process_groups,
};
pub use file_index::{
    ExpandedMentions, MAX_DIR_TREE_DEPTH, MAX_DIR_TREE_ENTRIES, MAX_INLINE_FILE_BYTES,
    MAX_MENTIONS_PER_TURN, OVERSIZED_PREVIEW_LINES, WorkspaceFileIndex, expand_context_mentions,
    parse_mention_query, truncate_utf8_at_char_boundary, validate_safe_relative_path,
};
pub use goal_engine::{
    GOAL_DEFAULT_STALL_THRESHOLD, GOAL_MAX_AC_COUNT, GOAL_MAX_MAX_ITERATIONS,
    GOAL_MAX_OBJECTIVE_CHARS, GOAL_MAX_ROTATE_PERCENT, GOAL_MIN_MAX_ITERATIONS,
    GOAL_MIN_ROTATE_PERCENT, GOAL_VERIFY_CAPTURE_CAP_BYTES, GOAL_VERIFY_DEFAULT_TIMEOUT,
    GOAL_VERIFY_OUTPUT_MAX_BYTES, RatchetMergeOutcome, VerifyGateOutcome,
    build_goal_continuation_prompt, count_goal_criteria, enforce_ratchet_on_client_update,
    merge_ratchet_from_workspace_goal_file, redact_goal_contract, redact_goal_state,
    run_host_verify_gate, tail_truncate_utf8, validate_and_sanitize_goal_contract,
    write_workspace_goal_json,
};
pub use handoff::{
    HANDOFF_DELETED_SENTINEL, HANDOFF_PREVIEW_MAX_BYTES, PreparedHandoffArtifact,
    SessionLineageEnvelope, accumulate_lineage_bridge, build_handoff_turn_context,
    build_preview_slice, capture_dirty_worktree_blake3, capture_git_diff_stat,
    read_task_artifact_markdown, synthesize_fallback_handoff_markdown, write_handoff_artifacts,
};
pub use slash_catalog::list_scoped_slash_commands;
pub use lease::{ExclusiveWriteLeaseGuard, SharedReadLeaseGuard, WorktreeLeaseManager};
pub use mcp_server::{
    LocalScopedMcpServerHandle, ScopedMcpMetrics, ScopedMcpServerConfig, TaskRoleScopedMcpHandler,
    bridge_io_to_local_mcp_endpoint, run_mcp_stdio_bridge, spawn_local_scoped_mcp_server,
};
pub use optimizer_catalog::{
    build_cc_agent_rs_feature_tree, build_feature_tree_for_project, is_cc_agent_rs_repo,
    match_file_to_l3_node, synthesize_third_party_feature_tree,
};
pub use optimizer_gates::{
    ChangedFileDiffStat, FourGateInput, GateCommandOutput, GateCommandRunner,
    HeartbeatTimeoutVerdict, SystemGateCommandRunner, compute_worktree_blake3_snapshot,
    compute_worktree_blake3_snapshot_sync, evaluate_four_gates, evaluate_run_timeout,
    evaluate_stage_timeout, extract_root_cause_excerpt, extract_tagged_json_lenient,
    is_frontend_prod_file, is_path_covered_by_gate1_whitelist, is_sensitive_blocked_path,
    is_test_file_path, redact_and_cap_diff_snapshot, repair_unescaped_json_quotes,
    truncate_utf8_bytes_safe, validate_architect_whitelist, validate_non_empty_role_output,
};
pub use optimizer_pipeline::{
    DefaultConservativeRoleRunner, OptimizationPipelineOutcome, OptimizerPipelineRuntimeState,
    OptimizerRoleRunner, RoleExecutionOutput, RoleInvocationContext, RoleTripleCandidate,
    build_optimization_console_snapshot, compute_incremental_diff_hunks,
    execute_approve_optimization_merge, execute_discard_optimization_run,
    execute_start_optimization_run, get_optimization_diff, select_role_triple_candidates,
    stored_run_to_dto,
};
pub use optimizer_scheduler::{
    BroadScanObserver, BroadScanSummary, DefaultReadonlyStaticScanner, RawBroadScanFinding,
    RemoteBaselineAlignment, align_remote_baseline_non_destructive,
    build_foundation_bridge_summary, build_gate_failure_node_update,
    build_healthy_noop_node_update, build_patch_landed_node_update, compute_finding_fingerprint,
    execute_init_optimization_feature_tree, execute_submit_optimization_feedback,
    execute_update_optimization_config, is_node_in_cooldown, redact_optimization_event,
    redact_optimization_run_dto, run_isolated_readonly_broad_scan, sanitize_optimizer_text,
    select_next_optimization_node, validate_git_branch_name, validate_optimization_config,
    validate_repo_relative_path,
};
pub use memory_distiller::{
    DISTILLATION_PRIMARY_QUOTA_CEILING_PCT, DISTILLATION_SPARE_QUOTA_CEILING_PCT,
    DefaultStructuredDistiller, DistillationSlotAttempt, DistillationSlotCandidate,
    DistillationSlotRunner, HIDDEN_DISTILLER_CARRIER_TASK_PREFIX, MGM_MIN_SAMPLE_COUNT,
    MemoryDistillerRuntimeState, build_self_evolution_snapshot, compute_mgm_routing_suggestion,
    execute_update_self_evolution_config, redact_distillation_event,
    run_single_flight_distillation, select_distillation_candidates,
    should_trigger_cron_distillation, should_trigger_idle_weight_distillation,
    validate_self_evolution_config,
};
pub use memory_kernel::{
    MANAGED_BLOCK_END, MANAGED_BLOCK_START, assemble_turn1_memory_preamble,
    detect_proactive_guardrail_trigger, execute_delete_learning_item,
    execute_rollback_learning_revision, execute_sync_global_memory_bundle,
    execute_upsert_learning_item, glob_matches, ingest_learning_episode,
    is_low_signal_confirmation_noise, neutralize_embedded_slash_commands,
    remove_global_whitelist_file, resolve_global_whitelist_target, sync_global_whitelist_files,
    sync_managed_project_instructions, validate_learning_slug,
};
pub use offline_guard::{
    CausalityVerdict, CausalityWorldSnapshot, OfflineDrainBatchOutcome, OfflineDrainItemOutcome,
    evaluate_stale_causality, process_offline_mailbox_batch,
};
pub use plan_manager::{
    PLAN_MAX_FEEDBACK_CHARS, PLAN_MAX_GOAL_CHARS, PLAN_MAX_STEPS, PLAN_MAX_SUMMARY_CHARS,
    PLAN_MAX_TITLE_CHARS, PLAN_MIN_FEEDBACK_CHARS, SCOPED_ARTIFACT_MAX_BYTES,
    enforce_artifact_write_role, format_role_slot_str, parse_role_slot_str,
    read_scoped_task_artifact, redact_plan_dag, validate_and_sanitize_plan_dag,
    validate_scoped_artifact_rel_path, write_scoped_task_artifact, write_workspace_plan_json,
};
pub use pairing::{
    ACTIVE_PAIRING_SLOTS_SETTING_KEY, CROCKFORD_ALPHABET, HOST_IDENTITY_FILENAME,
    HostPairingCoordinator, MAX_WRONG_CODE_ATTEMPTS, PAIRING_TTL_MS, PairingAuditEntry,
    PairingAuditEvent, PairingError, decode_pairing_uri, encode_pairing_uri,
    format_cli_pair_banner, format_short_code_grouped, generate_cli_pairing_offer,
    generate_cli_pairing_offer_async, generate_short_code, load_or_create_host_identity,
    normalize_short_code,
};
pub use project_manager::{
    ProjectCommandOutcome, ProjectManager, ProjectManagerConfig, check_layer0_dangerous_command,
    derive_target_dir_name, extract_github_repo_slug, normalize_repo_path,
    simplify_verbatim_and_drive_path, validate_clone_repo_url, validate_deploy_command,
    validate_safe_command_entry,
};
pub use qr::{QrMatrix, encode_qr_matrix, render_terminal_qr};
pub use quota_router::{
    MAX_QUOTA_WARNING_PCT, MIN_QUOTA_WARNING_PCT, QuotaRecoveryRecommendation, QuotaResolutionTier,
    QuotaSwitchTrigger, RoleQuotaDirective, SharedQuotaGuardStatus, clamp_effort_for_harness,
    compute_effective_quota_health, effective_usage_pct, evaluate_role_quota_policy,
    evaluate_shared_quota_guard, normalize_channel_id, resolve_quota_recovery_target,
    validate_equivalence_groups, validate_fallback_chain,
};
pub use security_audit::{
    DataDirPermissionInspector, DataDirPermissionStatus, MockDataDirPermissionInspector,
    SecurityPostureAuditor, SecurityTightenOutcome, SystemDataDirPermissionInspector,
    default_host_data_dir, redact_security_posture_report,
};
pub use settings_service::{
    HostSettingsController, SettingsCommandOutcome, is_valid_hhmm, is_valid_relay_url,
    reject_layer0_settings_override, validate_and_merge_settings_patch,
};
pub use stream_pump::{MinimalTaskStreamPump, StreamCommandOutcome, redact_stream_event};
pub use supervisor_scheduler::{
    CoalescingVapidEscalationNotifier, ManualSupervisorClock, SUPERVISOR_DEFAULT_PERIODIC_MS,
    SUPERVISOR_MAX_RECENT_NOTES, SUPERVISOR_MAX_SUMMARY_CHARS, SUPERVISOR_STALL_WATCHDOG_MS,
    SUPERVISOR_THROTTLED_PERIODIC_MS, SupervisorClock, SupervisorSchedulePolicy,
    SupervisorTickDecision, SystemSupervisorClock, VapidEscalationNotifier,
    VapidEscalationOutcome, append_supervisor_markdown_entry, compute_supervisor_schedule_policy,
    evaluate_supervisor_tick, format_supervisor_trigger_str, is_timestamp_in_dnd_window,
    parse_escalation_severity_str, parse_supervisor_trigger_str, redact_supervisor_escalation,
    redact_supervisor_note, redact_supervisor_status,
};
pub use task_manager::{
    TaskCommandOutcome, TaskManager, TaskManagerConfig, can_transition_task_status,
};
pub use team_orchestrator::{
    AGENTS_MD_ABSENT_BASELINE, AGENTS_MD_MAX_BYTES, AGENTS_MD_MAX_RATIONALE_CHARS,
    CORE_FIVE_ROLES, McpAgentsMdProposalReply, McpAgentsMdProposalRequest, McpDispatchReply,
    McpDispatchRequest, McpEscalateToUserReply, McpEscalateToUserRequest,
    McpRecordSupervisorNoteReply, McpRecordSupervisorNoteRequest, McpRequestChangesReply,
    McpRequestChangesRequest, ReadOnlyEnforcingApprovalHandler, ResolvedRoleExecutionTarget,
    TEAM_TEMPLATE_MAX_FALLBACKS, TEAM_TEMPLATE_MAX_NAME_CHARS, TEAM_TEMPLATE_MIN_NAME_CHARS,
    TeamMcpRuntimeBridge, apply_approved_agents_md_proposal, compute_agents_md_baseline,
    is_forced_readonly_role, is_readonly_role_tool_allowed, lease_kind_for_role,
    prepare_agents_md_proposal, redact_agents_md_proposal, redact_team_template,
    redact_team_topology, resolve_role_execution_target, role_requires_exclusive_writer_lease,
    validate_and_sanitize_team_template,
};
pub use v1_migration::{
    DEFAULT_V1_MANIFEST_PATH, MAX_V1_MANIFEST_BYTES, V1ImportExecutionOutcome, V1MigrationConfig,
    auto_bootstrap_local_v1_and_cli_data, execute_v1_project_import, filter_v1_safe_commands,
    preview_v1_project_import, resolve_enclosing_main_git_repo,
};
pub use workspace_inspector::{
    ActiveWorktreeWatch, DEFAULT_DIFF_VIEWPORT_LINES, ExternalIdeKind, ExternalIdeLauncher,
    ExternalIdeOpenRequest, MAX_DIFF_VIEWPORT_LINES, ScriptedExternalIdeLauncher,
    SystemExternalIdeLauncher, WATCHER_DEBOUNCE_HINT, WorkspaceInspector,
    external_ide_not_found_error, format_diff_comments_rework_prompt, is_binary_content,
    is_collapsed_by_default_filename, validate_safe_worktree_rel_path,
};
pub use worktree::{
    create_isolated_worktree, derive_task_branch_name, ensure_agents_task_layout,
    remove_isolated_worktree,
};
pub use worktree_gc::{
    WorktreeDirtyInspection, WorktreeGcExecutionOutcome, compute_worktree_disk_usage,
    execute_worktree_gc_on_host, inspect_worktree_dirty_state, is_safe_worktree_gc_path,
    preview_worktree_gc_candidates,
};

use cc_adapters::SUPPORTED_HARNESSES;
use cc_crypto::sas_domain_tag;
use cc_db::SCHEMA_VERSION;
use cc_protocol::WIRE_PROTOCOL_MAJOR;

/// Runtime descriptor confirming acyclic L0 -> L2 -> L3 -> L4 crate wiring.
pub fn engine_descriptor() -> (u8, u8, usize, &'static str) {
    (
        WIRE_PROTOCOL_MAJOR,
        SCHEMA_VERSION,
        SUPPORTED_HARNESSES.len(),
        sas_domain_tag(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_wiring_matches_dag() {
        assert_eq!(engine_descriptor(), (2, 2, 4, "cc-sas-v2"));
    }
}
