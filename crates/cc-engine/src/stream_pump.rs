//! Minimal deterministic Task Event Pump (`S-06` / `M0` end-to-end stream loop).
//!
//! Bridges incoming `ClientCommandEnvelope` (`SendTurn` / `SteerTurn` / `InterruptTask`)
//! through `HostStore::commit_idempotent` (`cmd_dedup_log` + monotonic `event_seq` WAL)
//! into `HarnessAdapter::run_turn`, scrubbing all outbound strings via `SecretRedactor`
//! and broadcasting monotonic `EventEnvelope` batches to every connected client.

use crate::approval_manager::{
    ApprovalManager, ApprovalResolveOutcome, build_hibernated_wakeup_prompt_with_note,
};
use crate::asset_store::{MAX_ASSETS_PER_TURN, TaskAssetStore};
use crate::burnin_telemetry::{
    BurnInTelemetrySource, CutoverSignOffExecutionOutcome, default_telemetry_source,
    evaluate_burnin_cutover_report, execute_record_cutover_signoff,
};
use crate::checkpoint::{
    MAX_CHECKPOINT_WINDOW, capture_post_turn_tree, capture_pre_turn_tree, execute_turn_rollback,
    prune_checkpoint_refs, resolve_git_dir,
};
use crate::cron_scheduler::{
    CronClock, CronReconcileDecision, SystemCronClock, evaluate_cron_due_window,
    next_cron_fire_after_ms, parse_five_field_cron, preview_cron_schedule as engine_preview_cron,
    recompute_next_fire_for_enable, redact_cron_job_summary, validate_and_prepare_cron_job_upsert,
};
use crate::design_pipeline::{
    MIN_DESIGN_PROMPT_CHARS, load_adopted_design_attachments, promote_uploaded_design_mockup,
    validate_and_persist_design_image,
};
use crate::disposal::{DeployLogEvent, GhPrProvider, SystemGhPrProvider, execute_task_disposal};
use crate::external_takeover::{
    ReleaseExternalSessionCtx, SyncExternalSessionDeltaCtx, TakeoverExternalSessionCtx,
    list_external_sessions as engine_list_external_sessions,
    preview_external_session as engine_preview_external_session,
    release_external_session as engine_release_external_session,
    sync_external_session_delta as engine_sync_external_session_delta,
    takeover_external_session as engine_takeover_external_session,
};
use crate::file_index::{MAX_MENTIONS_PER_TURN, expand_context_mentions};
use crate::goal_engine::{
    GOAL_DEFAULT_STALL_THRESHOLD, GOAL_VERIFY_DEFAULT_TIMEOUT, build_goal_continuation_prompt,
    enforce_ratchet_on_client_update, merge_ratchet_from_workspace_goal_file, redact_goal_state,
    run_host_verify_gate, validate_and_sanitize_goal_contract, write_workspace_goal_json,
};
use crate::handoff::{
    SessionLineageEnvelope, accumulate_lineage_bridge, build_handoff_turn_context,
    capture_dirty_worktree_blake3, capture_git_diff_stat, read_task_artifact_markdown,
    synthesize_fallback_handoff_markdown, write_handoff_artifacts,
};
use crate::lease::WorktreeLeaseManager;
use crate::mcp_server::{
    LocalScopedMcpServerHandle, ScopedMcpServerConfig, spawn_local_scoped_mcp_server,
};
use crate::plan_manager::{
    PLAN_MAX_FEEDBACK_CHARS, PLAN_MIN_FEEDBACK_CHARS, format_role_slot_str, redact_plan_dag,
    write_scoped_task_artifact, write_workspace_plan_json,
};
use crate::security_audit::{SecurityPostureAuditor, SecurityTightenOutcome};
use crate::supervisor_scheduler::{
    CoalescingVapidEscalationNotifier, SUPERVISOR_MAX_RECENT_NOTES, SUPERVISOR_MAX_SUMMARY_CHARS,
    SUPERVISOR_STALL_WATCHDOG_MS, SupervisorClock, SupervisorTickDecision, SystemSupervisorClock,
    VapidEscalationNotifier, VapidEscalationOutcome, append_supervisor_markdown_entry,
    compute_supervisor_schedule_policy, evaluate_supervisor_tick, redact_supervisor_escalation,
    redact_supervisor_status,
};
use crate::task_manager::{TaskCommandOutcome, TaskManager, TaskManagerConfig};
use crate::team_orchestrator::{
    McpAgentsMdProposalReply, McpAgentsMdProposalRequest, McpDispatchReply, McpDispatchRequest,
    McpEscalateToUserReply, McpEscalateToUserRequest, McpGenerateImageReply,
    McpGenerateImageRequest, McpRecordSupervisorNoteReply, McpRecordSupervisorNoteRequest,
    McpRequestChangesReply, McpRequestChangesRequest, ReadOnlyEnforcingApprovalHandler,
    TeamMcpRuntimeBridge, apply_approved_agents_md_proposal, is_forced_readonly_role,
    lease_kind_for_role, prepare_agents_md_proposal, redact_agents_md_proposal,
    redact_team_template, redact_team_topology, resolve_role_execution_target,
    role_requires_exclusive_writer_lease, validate_and_sanitize_team_template,
};
use crate::workspace_inspector::{
    format_diff_comments_rework_prompt, validate_safe_worktree_rel_path,
};
use crate::v1_migration::{
    V1ImportExecutionOutcome, V1MigrationConfig, execute_v1_project_import,
    preview_v1_project_import,
};
use crate::worktree_gc::{
    WorktreeGcExecutionOutcome, execute_worktree_gc_on_host, preview_worktree_gc_candidates,
};
use cc_adapters::{
    AdapterCancelToken, CommandSafetyGuard, ConstitutionalSafetyGuard, DesignImageGenerator,
    DesignImageRequest, ExternalScannerConfig, ExternalSessionScanner, HarnessAdapter,
    HostDoctorProber, MidTurnSteerSignal, TurnApprovalHandler, TurnOutcome, TurnSpec,
};
use cc_crypto::SecretRedactor;
use cc_db::{
    AdoptAssetCommitOutcome, AgentsMdDecisionCommit, AgentsMdDecisionOutcome, CommitOutcome,
    CrossHarnessHandoffCommit, DeleteCronJobOutcome, DeleteTeamTemplateOutcome,
    DesignAssetCommitOutcome, GoalControlCommit, HostMutation, HostStore, NewHostEvent,
    PlanDecisionCommit, PlanDecisionOutcome, RecordCronFiredCommit, RecordCronFiredOutcome,
    ResolveSupervisorEscalationCommit, ResolveSupervisorEscalationOutcome, SetCronEnabledOutcome,
    SetTaskArchivedOutcome, SetTaskMuteOutcome, StoredSessionRecord, StoredTurnCheckpointRecord,
    SupervisorPatrolCommit, TeamTopologyCommit, UpsertCronJobOutcome,
};
use cc_protocol::{
    AppError, ApprovalResolution, AssetState, ClientCommand, ClientCommandEnvelope, ContextMention,
    CronJobSummary, CronRunRecord, CronSchedulePreview, CronTriggerKind, DiffCommentItem, DiffSide,
    DisposalPolicy, DomainEvent, EffortLevel, ErrorCode, EventEnvelope, ExecutorTriple,
    ExternalSessionPreview, ExternalSessionSummary, GoalControlAction, GoalRunStatus,
    GoalStateSnapshot, HarnessKind, OfflineSkipReason, PendingApprovalSummary, PermissionLevel,
    PlanDecisionStatus,
    PlanStepStatus, QuotaHealth, QuotaSnapshotDto, RoleSessionRuntimeSummary, RoleSlot,
    RollbackStrategy, SafeSwitchbackState, SubtaskDispatchSummary, SupervisorEscalationDto,
    SupervisorNoteEntry, SupervisorStatusSnapshot, SupervisorTrigger, TaskAssetSummary, TaskDetail,
    TaskStatus, TeamTemplateDto, WorkMode, WorktreeGcCandidate, builtin_team_templates,
};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, broadcast, mpsc};
use uuid::Uuid;

fn expand_tilde_path(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\"))
        && let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(raw)
}

/// Outcome of handling a stream control command (`SendTurn` / `SteerTurn` / `InterruptTask`).
#[derive(Debug, Clone, PartialEq)]
pub enum StreamCommandOutcome {
    TurnStarted {
        turn_seq: u32,
        event_seq: u64,
    },
    DuplicateIgnored {
        result_seq: u64,
    },
    SkippedStale {
        event_seq: u64,
        reason: OfflineSkipReason,
    },
    Steered {
        turn_seq: u32,
    },
    Interrupted {
        turn_seq: u32,
    },
    SessionReset {
        session_id: String,
        event_seq: u64,
    },
    ApprovalResolved {
        approval_id: String,
        event_seq: u64,
        woke_hibernated: bool,
    },
    SessionTrustRevoked {
        event_seq: u64,
    },
    DiffCommentUpdated {
        comment_id: Option<String>,
        event_seq: u64,
    },
    DiffCommentsBatchSubmitted {
        submitted_count: usize,
        event_seq: u64,
        rework_turn_seq: Option<u32>,
    },
    TurnRolledBack {
        target_turn_seq: u32,
        strategy: RollbackStrategy,
        restored_files: u32,
        kept_external_files: u32,
        restored_prompt: Option<String>,
        restored_mentions: Vec<ContextMention>,
        restored_asset_hashes: Vec<String>,
        event_seq: u64,
    },
    TaskDisposed {
        policy: DisposalPolicy,
        pr_url: Option<String>,
        compare_url: Option<String>,
        conflict_files: Vec<String>,
        deploy_output: Option<String>,
        event_seq: u64,
    },
    ExecutorSwitched {
        task_id: String,
        to: ExecutorTriple,
        channel_id: String,
        event_seq: u64,
    },
    SafeSwitchbackCancelled {
        task_id: String,
        event_seq: u64,
    },
    ExternalSessionTakenOver {
        task_id: String,
        external_id: String,
        harness: HarnessKind,
        delta_items: u32,
        event_seq: u64,
    },
    ExternalSessionReleased {
        task_id: String,
        external_id: String,
        resume_command: String,
        event_seq: u64,
    },
    ExternalSessionDeltaSynced {
        task_id: String,
        external_id: String,
        delta_items: u32,
        event_seq: u64,
    },
    GoalControlled {
        task_id: String,
        status: GoalRunStatus,
        iteration: u32,
        event_seq: u64,
    },
    PlanDecided {
        task_id: String,
        plan_id: String,
        approved: bool,
        event_seq: u64,
    },
    TeamTemplateUpserted {
        template_id: String,
        templates: Vec<TeamTemplateDto>,
        event_seq: u64,
    },
    TeamTemplateDeleted {
        template_id: String,
        templates: Vec<TeamTemplateDto>,
        event_seq: u64,
    },
    AgentsMdSyncDecided {
        task_id: String,
        proposal_id: String,
        approved: bool,
        event_seq: u64,
    },
    SupervisorTriggered {
        task_id: String,
        coalesced: bool,
        event_seq: u64,
    },
    SupervisorEscalationResolved {
        task_id: String,
        escalation_id: String,
        paused_task: bool,
        steered: bool,
        already_resolved: bool,
        event_seq: u64,
    },
    DesignAssetProduced {
        task_id: String,
        asset: Box<TaskAssetSummary>,
        event_seq: u64,
    },
    DesignAssetDecided {
        task_id: String,
        blake3_hex: String,
        state: AssetState,
        already_converged: bool,
        event_seq: u64,
    },
    CronJobUpserted {
        job: Box<CronJobSummary>,
        jobs: Vec<CronJobSummary>,
        event_seq: u64,
    },
    CronJobEnabledChanged {
        cron_id: String,
        enabled: bool,
        jobs: Vec<CronJobSummary>,
        already_converged: bool,
        event_seq: u64,
    },
    CronJobDeleted {
        cron_id: String,
        jobs: Vec<CronJobSummary>,
        event_seq: u64,
    },
    CronJobTriggered {
        cron_id: String,
        run: CronRunRecord,
        task: Box<TaskDetail>,
        queued_for_slot: bool,
        event_seq: u64,
    },
    TaskMuteUpdated {
        task_id: String,
        muted_until_ms: Option<i64>,
        event_seq: u64,
    },
    TaskArchived {
        task_id: String,
        archived: bool,
        archived_at_ms: Option<i64>,
        event_seq: u64,
    },
    WorktreeGcExecuted {
        cleaned_task_ids: Vec<String>,
        skipped_dirty_task_ids: Vec<String>,
        freed_bytes: u64,
        event_seq: u64,
    },
    SecurityPostureUpdated {
        report: Box<cc_protocol::SecurityPostureReport>,
        event_seq: u64,
    },
    V1ProjectsImported {
        imported_count: u32,
        skipped_count: u32,
        event_seq: u64,
    },
    CutoverSignOffUpdated {
        report: Box<cc_protocol::BurnInCutoverReport>,
        event_seq: u64,
    },
    LearningMutated {
        event_seq: u64,
    },
    SelfEvolutionConfigUpdated {
        event_seq: u64,
    },
    MemoryDistillationFinished {
        summary: Box<cc_protocol::DistillationRunSummaryDto>,
        event_seq: Option<u64>,
    },
    OptimizationMutated {
        event_seq: u64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HandoffTrigger {
    ManualCommand,
    AutoSafePointSwitchback,
    GoalAutoContextRotation,
}

struct SteerRelaySlot {
    live_tx: Option<mpsc::Sender<MidTurnSteerSignal>>,
    buffered: Vec<MidTurnSteerSignal>,
    closed: bool,
}

struct ActiveTurnHandle {
    turn_seq: u32,
    steer_slot: Arc<std::sync::Mutex<SteerRelaySlot>>,
    cancel: AdapterCancelToken,
}

#[derive(Clone)]
struct SuspendedTurnState {
    prompt: String,
    mentions: Vec<ContextMention>,
    asset_hashes: Vec<String>,
}

struct SendTurnRequest<'a> {
    cmd_id: Uuid,
    client_pubkey: &'a str,
    task_id: String,
    role: RoleSlot,
    prompt: String,
    mentions: Vec<cc_protocol::ContextMention>,
    asset_hashes: Vec<String>,
    expected_last_turn_seq: Option<u32>,
    now_ms: i64,
    from_resume: bool,
}

struct ResumeSuspendedContext<'a> {
    cmd_id: Uuid,
    client_pubkey: &'a str,
    task_id: &'a str,
    harness: cc_protocol::HarnessKind,
    expected_turn_seq: u32,
    in_mem_suspended: Option<SuspendedTurnState>,
    is_paused_standby: bool,
    now_ms: i64,
}

#[derive(Default)]
struct TaskPumpState {
    last_turn_seq: u32,
    session_id: Option<String>,
    external_thread_id: Option<String>,
    active: Option<ActiveTurnHandle>,
    suspended_turn: Option<SuspendedTurnState>,
    resuming_suspended: bool,
    last_goal_worktree_blake3: Option<BTreeMap<String, String>>,
    deferred_goal_settlement_context_pct: Option<f32>,
}

#[derive(Default)]
struct TeamTaskRuntimeState {
    active_role_counts: HashMap<String, usize>,
    waiting_write_role_counts: HashMap<String, usize>,
    writer_fifo_tail: Option<tokio::sync::oneshot::Receiver<()>>,
    orchestrator_running: bool,
    pending_orchestrator_notifications: Vec<String>,
    orchestrator_wakeup_count: u32,
    supervisor_in_flight: bool,
    supervisor_pending_digest: Vec<(SupervisorTrigger, String)>,
    supervisor_wakeup_count: u32,
    supervisor_peak_active_procs: usize,
    supervisor_last_effective_effort: Option<EffortLevel>,
    supervisor_recorded_note_in_flight: bool,
    supervisor_consecutive_turn_failures: u32,
    supervisor_last_periodic_anchor_ms: Option<i64>,
}

/// RAII FIFO waiter notification guard so queued `ExclusiveWriter` tasks always wake the next
/// waiter in deterministic dispatch order even on task cancellation/panic (`FD-5`).
struct FifoTicketNotify(Option<tokio::sync::oneshot::Sender<()>>);

impl FifoTicketNotify {
    fn notify(&mut self) {
        if let Some(tx) = self.0.take() {
            let _ = tx.send(());
        }
    }
}

impl Drop for FifoTicketNotify {
    fn drop(&mut self) {
        self.notify();
    }
}

#[allow(dead_code)]
enum HeldWorktreeLease {
    Exclusive(crate::lease::ExclusiveWriteLeaseGuard),
    Shared(crate::lease::SharedReadLeaseGuard),
}

/// Minimal per-Host task event pump used in `S-06` (`M0`) and extended into `TaskSupervisorActor` in `M1`.
pub struct MinimalTaskStreamPump<S: HostStore, A: HarnessAdapter> {
    host_id: String,
    default_triple: ExecutorTriple,
    store: Arc<S>,
    adapter: Arc<A>,
    approvals: Arc<ApprovalManager<S>>,
    leases: Arc<WorktreeLeaseManager>,
    git_bin: PathBuf,
    gh_provider: Arc<dyn GhPrProvider>,
    remote_url_override: Option<String>,
    doctor_prober: Option<Arc<HostDoctorProber>>,
    external_scanner: Arc<ExternalSessionScanner>,
    safety_guard: Arc<dyn CommandSafetyGuard>,
    verify_gate_timeout: Duration,
    max_transient_retries: u32,
    transient_retry_base_delay: Duration,
    redactor: Arc<SecretRedactor>,
    daemon_bin: PathBuf,
    supervisor_clock: Arc<dyn SupervisorClock>,
    cron_clock: Arc<dyn CronClock>,
    task_manager: Option<Arc<TaskManager<S>>>,
    vapid_notifier: Arc<dyn VapidEscalationNotifier>,
    design_generator: Option<Arc<dyn DesignImageGenerator>>,
    scoped_mcp_servers: Arc<Mutex<HashMap<(String, String), LocalScopedMcpServerHandle>>>,
    team_runtime: Arc<Mutex<HashMap<String, TeamTaskRuntimeState>>>,
    agents_md_decision_lock: Arc<Mutex<()>>,
    cron_dispatch_lock: Arc<Mutex<()>>,
    worktree_gc_lock: Arc<Mutex<()>>,
    security_auditor: SecurityPostureAuditor,
    v1_migration_config: V1MigrationConfig,
    burnin_telemetry: Arc<dyn BurnInTelemetrySource>,
    learning_home_dir: PathBuf,
    distiller_runner: Arc<dyn crate::memory_distiller::DistillationSlotRunner>,
    distiller_runtime: Arc<Mutex<crate::memory_distiller::MemoryDistillerRuntimeState>>,
    optimizer_role_runner: Arc<dyn crate::optimizer_pipeline::OptimizerRoleRunner>,
    optimizer_gate_runner: Arc<dyn crate::optimizer_gates::GateCommandRunner>,
    optimizer_runtime: Arc<crate::optimizer_pipeline::OptimizerPipelineRuntimeState>,
    queued_cron_prompts: Arc<Mutex<VecDeque<(String, String, String)>>>,
    tasks: Arc<Mutex<HashMap<String, TaskPumpState>>>,
    broadcast_tx: broadcast::Sender<EventEnvelope>,
}

impl<S: HostStore, A: HarnessAdapter> Clone for MinimalTaskStreamPump<S, A> {
    fn clone(&self) -> Self {
        Self {
            host_id: self.host_id.clone(),
            default_triple: self.default_triple.clone(),
            store: Arc::clone(&self.store),
            adapter: Arc::clone(&self.adapter),
            approvals: Arc::clone(&self.approvals),
            leases: Arc::clone(&self.leases),
            git_bin: self.git_bin.clone(),
            gh_provider: Arc::clone(&self.gh_provider),
            remote_url_override: self.remote_url_override.clone(),
            doctor_prober: self.doctor_prober.clone(),
            external_scanner: Arc::clone(&self.external_scanner),
            safety_guard: Arc::clone(&self.safety_guard),
            verify_gate_timeout: self.verify_gate_timeout,
            max_transient_retries: self.max_transient_retries,
            transient_retry_base_delay: self.transient_retry_base_delay,
            redactor: Arc::clone(&self.redactor),
            daemon_bin: self.daemon_bin.clone(),
            supervisor_clock: Arc::clone(&self.supervisor_clock),
            cron_clock: Arc::clone(&self.cron_clock),
            task_manager: self.task_manager.clone(),
            vapid_notifier: Arc::clone(&self.vapid_notifier),
            design_generator: self.design_generator.clone(),
            scoped_mcp_servers: Arc::clone(&self.scoped_mcp_servers),
            team_runtime: Arc::clone(&self.team_runtime),
            agents_md_decision_lock: Arc::clone(&self.agents_md_decision_lock),
            cron_dispatch_lock: Arc::clone(&self.cron_dispatch_lock),
            worktree_gc_lock: Arc::clone(&self.worktree_gc_lock),
            security_auditor: self.security_auditor.clone(),
            v1_migration_config: self.v1_migration_config.clone(),
            burnin_telemetry: Arc::clone(&self.burnin_telemetry),
            learning_home_dir: self.learning_home_dir.clone(),
            distiller_runner: Arc::clone(&self.distiller_runner),
            distiller_runtime: Arc::clone(&self.distiller_runtime),
            optimizer_role_runner: Arc::clone(&self.optimizer_role_runner),
            optimizer_gate_runner: Arc::clone(&self.optimizer_gate_runner),
            optimizer_runtime: Arc::clone(&self.optimizer_runtime),
            queued_cron_prompts: Arc::clone(&self.queued_cron_prompts),
            tasks: Arc::clone(&self.tasks),
            broadcast_tx: self.broadcast_tx.clone(),
        }
    }
}

impl<S: HostStore, A: HarnessAdapter> MinimalTaskStreamPump<S, A> {
    pub fn new(
        host_id: impl Into<String>,
        store: Arc<S>,
        adapter: Arc<A>,
    ) -> Self {
        let host_id = host_id.into();
        let default_triple = ExecutorTriple {
            harness: adapter.kind(),
            model_id: "gpt-5.4".to_owned(),
            effort: EffortLevel::High,
        };
        let (broadcast_tx, _) = broadcast::channel(1024);
        let approvals = Arc::new(ApprovalManager::new(
            host_id.clone(),
            Arc::clone(&store),
            broadcast_tx.clone(),
        ));
        Self {
            host_id,
            default_triple,
            store,
            adapter,
            approvals,
            leases: Arc::new(WorktreeLeaseManager::new()),
            git_bin: PathBuf::from("git"),
            gh_provider: Arc::new(SystemGhPrProvider::default()),
            remote_url_override: None,
            doctor_prober: None,
            external_scanner: Arc::new(ExternalSessionScanner::new(ExternalScannerConfig::empty())),
            safety_guard: Arc::new(ConstitutionalSafetyGuard::new()),
            verify_gate_timeout: GOAL_VERIFY_DEFAULT_TIMEOUT,
            max_transient_retries: 2,
            transient_retry_base_delay: Duration::from_secs(1),
            redactor: Arc::new(SecretRedactor::new()),
            daemon_bin: PathBuf::from("cc-daemon"),
            supervisor_clock: Arc::new(SystemSupervisorClock),
            cron_clock: Arc::new(SystemCronClock),
            task_manager: None,
            vapid_notifier: Arc::new(CoalescingVapidEscalationNotifier::new()),
            design_generator: None,
            scoped_mcp_servers: Arc::new(Mutex::new(HashMap::new())),
            team_runtime: Arc::new(Mutex::new(HashMap::new())),
            agents_md_decision_lock: Arc::new(Mutex::new(())),
            cron_dispatch_lock: Arc::new(Mutex::new(())),
            worktree_gc_lock: Arc::new(Mutex::new(())),
            security_auditor: SecurityPostureAuditor::default(),
            v1_migration_config: V1MigrationConfig::default(),
            burnin_telemetry: default_telemetry_source(None),
            learning_home_dir: std::env::temp_dir()
                .join(format!("cc-agent-rs-learning-{}", Uuid::now_v7().simple())),
            distiller_runner: Arc::new(crate::memory_distiller::DefaultStructuredDistiller),
            distiller_runtime: Arc::new(Mutex::new(
                crate::memory_distiller::MemoryDistillerRuntimeState::default(),
            )),
            optimizer_role_runner: Arc::new(
                crate::optimizer_pipeline::DefaultConservativeRoleRunner,
            ),
            optimizer_gate_runner: Arc::new(crate::optimizer_gates::SystemGateCommandRunner),
            optimizer_runtime: Arc::new(
                crate::optimizer_pipeline::OptimizerPipelineRuntimeState::new(),
            ),
            queued_cron_prompts: Arc::new(Mutex::new(VecDeque::new())),
            tasks: Arc::new(Mutex::new(HashMap::new())),
            broadcast_tx,
        }
    }

    /// Configures a custom `SecurityPostureAuditor` (e.g., isolated test data dir or mock permission inspector).
    pub fn with_security_auditor(mut self, auditor: SecurityPostureAuditor) -> Self {
        self.security_auditor = auditor;
        self
    }

    /// Configures a custom `V1MigrationConfig` (e.g., isolated test home directory).
    pub fn with_v1_migration_config(mut self, config: V1MigrationConfig) -> Self {
        self.v1_migration_config = config;
        self
    }

    /// Configures a custom `BurnInTelemetrySource` for shadow burn-in & cutover evaluation (`S-34`).
    pub fn with_burnin_telemetry_source(mut self, source: Arc<dyn BurnInTelemetrySource>) -> Self {
        self.burnin_telemetry = source;
        self
    }

    /// Configures the isolated home directory used for `~/.agents/{rules,skills}` whitelist sync (`S-38`).
    pub fn with_learning_home_dir(mut self, dir: PathBuf) -> Self {
        self.learning_home_dir = dir;
        self
    }

    /// Configures a custom System 1 distillation slot runner (`S-39` vertical TDD / live LLM hook).
    pub fn with_distiller_runner(
        mut self,
        runner: Arc<dyn crate::memory_distiller::DistillationSlotRunner>,
    ) -> Self {
        self.distiller_runner = runner;
        self
    }

    /// Configures custom System 2 6-role & Gate 4 command runners (`S-41` vertical TDD / live CLI hook).
    pub fn with_optimizer_runners(
        mut self,
        role_runner: Arc<dyn crate::optimizer_pipeline::OptimizerRoleRunner>,
        gate_runner: Arc<dyn crate::optimizer_gates::GateCommandRunner>,
    ) -> Self {
        self.optimizer_role_runner = role_runner;
        self.optimizer_gate_runner = gate_runner;
        self
    }

    /// Reads the live redacted `OptimizationConsoleSnapshotDto` for a project (`S-41`/`S-42`).
    pub async fn optimization_console_snapshot(
        &self,
        project_id: &str,
        now_ms: i64,
    ) -> Result<cc_protocol::OptimizationConsoleSnapshotDto, AppError> {
        crate::optimizer_pipeline::build_optimization_console_snapshot(
            self.store.as_ref(),
            self.optimizer_runtime.as_ref(),
            self.redactor.as_ref(),
            &self.host_id,
            project_id,
            now_ms,
        )
        .await
    }

    /// Resolves 3-tier unified diff for a System 2 optimization run (`S-41`/`S-42`).
    pub async fn optimization_run_diff(
        &self,
        run_id: &str,
    ) -> Result<cc_protocol::OptimizationDiffResultDto, AppError> {
        crate::optimizer_pipeline::get_optimization_diff(
            self.store.as_ref(),
            self.redactor.as_ref(),
            &self.host_id,
            run_id,
        )
        .await
    }

    /// Reads the live redacted `SelfEvolutionSnapshotDto` for Desktop / iOS PWA (`S-39 §五`).
    pub async fn get_self_evolution_snapshot(
        &self,
        project_id: Option<&str>,
        active_task_id: Option<&str>,
    ) -> Result<cc_protocol::SelfEvolutionSnapshotDto, AppError> {
        crate::memory_distiller::build_self_evolution_snapshot(
            self.store.as_ref(),
            &self.distiller_runtime,
            self.redactor.as_ref(),
            &self.host_id,
            project_id,
            active_task_id,
        )
        .await
    }

    /// Lists redacted RSI revision history for a System 1 learning item (`S-39 §五`).
    pub async fn list_learning_revisions(
        &self,
        item_id: &str,
    ) -> Result<Vec<cc_protocol::LearningRevisionDto>, AppError> {
        let mut revs = self
            .store
            .list_learning_revisions(item_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
        for rev in &mut revs {
            if let Some(prev) = &mut rev.prev_content {
                redact_in_place(prev, &self.redactor);
            }
            redact_in_place(&mut rev.next_content, &self.redactor);
            redact_in_place(&mut rev.reason, &self.redactor);
        }
        Ok(revs)
    }

    /// Evaluates Trigger #2 (`FD-8 §8.2`): task pending weight `>= min_pending_weight` AND idle `>= idle_trigger_secs`.
    pub async fn evaluate_idle_weight_distillation_tick(
        &self,
        task_id: &str,
        idle_secs: u64,
        now_ms: i64,
    ) -> Result<Option<cc_protocol::DistillationRunSummaryDto>, AppError> {
        let cfg = self
            .store
            .get_self_evolution_config()
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
        let pending_weight = self
            .store
            .pending_episode_weight_for_task(task_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
        if !crate::memory_distiller::should_trigger_idle_weight_distillation(
            pending_weight,
            idle_secs,
            &cfg,
        ) {
            return Ok(None);
        }
        let (summary, _) = crate::memory_distiller::run_single_flight_distillation(
            self.store.as_ref(),
            self.distiller_runner.as_ref(),
            &self.distiller_runtime,
            &self.broadcast_tx,
            self.redactor.as_ref(),
            &self.learning_home_dir,
            &self.host_id,
            &self.default_triple,
            cc_protocol::DistillationTriggerKind::IdleWeightThreshold,
            None,
            now_ms,
        )
        .await?;
        Ok(Some(summary))
    }

    /// Evaluates Trigger #3 (`FD-8 §8.2`): local `croner` schedule (default `30 * * * *`).
    pub async fn evaluate_cron_distillation_tick(
        &self,
        now_ms: i64,
    ) -> Result<Option<cc_protocol::DistillationRunSummaryDto>, AppError> {
        let cfg = self
            .store
            .get_self_evolution_config()
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
        let last_fire = {
            let guard = self.distiller_runtime.lock().await;
            guard.last_cron_fire_ms
        };
        if !crate::memory_distiller::should_trigger_cron_distillation(
            &cfg,
            last_fire,
            now_ms,
            self.cron_clock.timezone_mode(),
        ) {
            return Ok(None);
        }
        let (summary, _) = crate::memory_distiller::run_single_flight_distillation(
            self.store.as_ref(),
            self.distiller_runner.as_ref(),
            &self.distiller_runtime,
            &self.broadcast_tx,
            self.redactor.as_ref(),
            &self.learning_home_dir,
            &self.host_id,
            &self.default_triple,
            cc_protocol::DistillationTriggerKind::CronScheduled,
            None,
            now_ms,
        )
        .await?;
        Ok(Some(summary))
    }

    /// Periodic background tick called from `cc-daemon run` (`HostRuntimeDispatch::tick_background_schedulers`):
    /// checks Trigger #2 (pending weight `>= min_pending_weight` AND idle `>= idle_trigger_secs`) across active
    /// tasks and Trigger #3 (local `croner` schedule `30 * * * *`), coalesced via Single-Flight (`FD-8 §8.2`).
    pub async fn tick_memory_distillation_schedulers(&self, now_ms: i64) -> Result<(), AppError> {
        let cfg = self
            .store
            .get_self_evolution_config()
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
        if !cfg.enabled {
            return Ok(());
        }
        let pending = self
            .store
            .list_learning_episodes(Some(cc_protocol::LearningEpisodeStatus::Pending), 200)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;

        let mut latest_by_task: HashMap<String, i64> = HashMap::new();
        for ep in &pending {
            if let Some(ref tid) = ep.task_id {
                latest_by_task
                    .entry(tid.clone())
                    .and_modify(|prev| *prev = (*prev).max(ep.created_at_ms))
                    .or_insert(ep.created_at_ms);
            }
        }
        for (tid, latest_ep_ms) in latest_by_task {
            let task_upd_ms = self
                .store
                .get_task(&tid)
                .await
                .ok()
                .flatten()
                .map(|t| t.updated_at_ms)
                .unwrap_or(0);
            let last_activity_ms = latest_ep_ms.max(task_upd_ms);
            let idle_secs = u64::try_from(now_ms.saturating_sub(last_activity_ms).max(0) / 1000)
                .unwrap_or(0);
            if self
                .evaluate_idle_weight_distillation_tick(&tid, idle_secs, now_ms)
                .await?
                .is_some()
            {
                return Ok(());
            }
        }

        let _ = self.evaluate_cron_distillation_tick(now_ms).await?;
        Ok(())
    }

    fn spawn_terminal_memory_distillation(&self, now_ms: i64) {
        let bg = self.clone();
        tokio::spawn(async move {
            let enabled = bg
                .store
                .get_self_evolution_config()
                .await
                .ok()
                .is_some_and(|c| c.enabled);
            if !enabled {
                return;
            }
            let has_pending = bg
                .store
                .list_learning_episodes(Some(cc_protocol::LearningEpisodeStatus::Pending), 1)
                .await
                .ok()
                .is_some_and(|v| !v.is_empty());
            if has_pending {
                let _ = crate::memory_distiller::run_single_flight_distillation(
                    bg.store.as_ref(),
                    bg.distiller_runner.as_ref(),
                    &bg.distiller_runtime,
                    &bg.broadcast_tx,
                    bg.redactor.as_ref(),
                    &bg.learning_home_dir,
                    &bg.host_id,
                    &bg.default_triple,
                    cc_protocol::DistillationTriggerKind::TaskTerminal,
                    None,
                    now_ms,
                )
                .await;
            }
        });
    }

    async fn capture_passive_learning_episode(
        &self,
        task_id: Option<&str>,
        signal: cc_protocol::LearningEpisodeSignal,
        raw_text: &str,
        now_ms: i64,
    ) {
        let project_id = if let Some(tid) = task_id {
            self.store
                .get_task(tid)
                .await
                .ok()
                .flatten()
                .map(|t| t.project_id)
        } else {
            None
        };
        if let Ok(Some((_, mut ep_env))) = crate::memory_kernel::ingest_learning_episode(
            self.store.as_ref(),
            self.redactor.as_ref(),
            &self.host_id,
            project_id,
            task_id.map(str::to_owned),
            signal,
            raw_text,
            now_ms,
        )
        .await
        {
            redact_stream_event(&mut ep_env.event, &self.redactor);
            let _ = self.broadcast_tx.send(ep_env);
        }
    }

    /// Evaluates the live 6-item Host security posture snapshot (`S-33` §五).
    pub async fn get_security_posture(
        &self,
        now_ms: i64,
    ) -> Result<cc_protocol::SecurityPostureReport, AppError> {
        self.security_auditor
            .evaluate(&self.host_id, self.store.as_ref(), now_ms)
            .await
    }

    /// Previews a legacy v1 project manifest strictly `O_RDONLY` (`S-34` §五).
    pub async fn preview_v1_project_import(
        &self,
        manifest_path: &str,
    ) -> Result<cc_protocol::V1ProjectImportPreview, AppError> {
        preview_v1_project_import(
            &self.host_id,
            self.store.as_ref(),
            &self.v1_migration_config,
            manifest_path,
        )
        .await
    }

    /// Evaluates the 7-day shadow burn-in & `GAS-01`–`GAS-04` cutover readiness report (`S-34` §五).
    pub async fn get_burnin_cutover_report(
        &self,
        now_ms: i64,
    ) -> Result<cc_protocol::BurnInCutoverReport, AppError> {
        evaluate_burnin_cutover_report(
            &self.host_id,
            self.store.as_ref(),
            self.burnin_telemetry.as_ref(),
            now_ms,
        )
        .await
    }

    /// Returns live resident process count for `(task_id, role)` (`S-25` 0-idle-process check).
    pub async fn active_role_process_count(&self, task_id: &str, role: &RoleSlot) -> usize {
        let key = format_role_slot_str(role);
        let guard = self.team_runtime.lock().await;
        guard
            .get(task_id)
            .and_then(|rt| rt.active_role_counts.get(&key))
            .copied()
            .unwrap_or(0)
    }

    /// Returns total coalesced Single-Flight stateless wakeups executed for `Orchestrator` on `task_id`.
    pub async fn orchestrator_wakeup_count(&self, task_id: &str) -> u32 {
        let guard = self.team_runtime.lock().await;
        guard
            .get(task_id)
            .map(|rt| rt.orchestrator_wakeup_count)
            .unwrap_or(0)
    }

    /// Injects a deterministic `SupervisorClock` for zero-sleep `S-26` trigger tests.
    pub fn with_supervisor_clock(mut self, clock: Arc<dyn SupervisorClock>) -> Self {
        self.supervisor_clock = clock;
        self
    }

    /// Injects a custom `VapidEscalationNotifier` (`S-26` 15s burst coalescing & DND test hook).
    pub fn with_vapid_notifier(mut self, notifier: Arc<dyn VapidEscalationNotifier>) -> Self {
        self.vapid_notifier = notifier;
        self
    }

    /// Injects the Host zero-Key [`DesignImageGenerator`] (`CodexAdapter` in production, `ScriptedMockHarness` in tests, `S-27`).
    pub fn with_design_generator(mut self, generator: Arc<dyn DesignImageGenerator>) -> Self {
        self.design_generator = Some(generator);
        self
    }

    /// Injects a deterministic [`CronClock`] for zero-sleep `S-28` missed-window compensation tests.
    pub fn with_cron_clock(mut self, clock: Arc<dyn CronClock>) -> Self {
        self.cron_clock = clock;
        self
    }

    /// Injects the Host [`TaskManager`] used when local Cron jobs spawn controlled Worktree/MainDir tasks (`S-28`).
    pub fn with_task_manager(mut self, manager: Arc<TaskManager<S>>) -> Self {
        self.task_manager = Some(manager);
        self
    }

    /// Pure 200ms inline preview validating a 5-field Cron expression and computing its next 3 fire times (`S-28`).
    pub fn preview_cron_schedule(&self, schedule_expr: &str, now_ms: i64) -> CronSchedulePreview {
        engine_preview_cron(schedule_expr, now_ms, self.cron_clock.as_ref())
    }

    /// Lists all Host-local `CronJob` rules, optionally filtered by `project_id` (`S-28`),
    /// applying defense-in-depth outbound `SecretRedactor` scrubbing (`CS-10`).
    pub async fn list_cron_jobs(
        &self,
        project_id: Option<&str>,
    ) -> Result<Vec<CronJobSummary>, AppError> {
        let mut jobs = self
            .store
            .list_cron_jobs(project_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
        for job in &mut jobs {
            redact_cron_job_summary(job, &self.redactor);
        }
        Ok(jobs)
    }

    /// Lists pending approvals on this Host (optionally scoped to `task_id`, `S-29` §五),
    /// applying defense-in-depth outbound `SecretRedactor` scrubbing (`CS-10`).
    pub async fn list_pending_approvals(
        &self,
        task_id: Option<&str>,
    ) -> Result<Vec<PendingApprovalSummary>, AppError> {
        let rows = self
            .store
            .list_pending_approvals(task_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let mut summary = r.to_pending_summary();
                redact_in_place(&mut summary.tool_name, &self.redactor);
                redact_in_place(&mut summary.input_json, &self.redactor);
                if let Some(prefix) = &mut summary.session_trust_prefix {
                    redact_in_place(prefix, &self.redactor);
                }
                summary
            })
            .collect())
    }

    /// Evaluates per-task mute (`B-07`) + global DND + `15 s` burst coalescing for a Host VAPID
    /// content-free wakeup (`S-29` §一 #3).
    pub async fn dispatch_task_vapid_wakeup(
        &self,
        task_id: &str,
        now_ms: i64,
    ) -> VapidEscalationOutcome {
        let task_muted_until_ms = self
            .store
            .get_task(task_id)
            .await
            .ok()
            .flatten()
            .and_then(|t| t.muted_until_ms);
        let settings = self
            .store
            .get_effective_settings()
            .await
            .unwrap_or_else(|_| fallback_effective_settings(&self.host_id));
        let subs = self
            .store
            .list_active_vapid_subscriptions()
            .await
            .unwrap_or_default();
        self.vapid_notifier.notify_task_wakeup(
            &self.host_id,
            task_id,
            task_muted_until_ms,
            &settings,
            &subs,
            now_ms,
        )
    }

    /// Returns total stateless wakeups executed for `RoleSlot::Supervisor` on `task_id` (`S-26`).
    pub async fn supervisor_wakeup_count(&self, task_id: &str) -> u32 {
        let guard = self.team_runtime.lock().await;
        guard
            .get(task_id)
            .map(|rt| rt.supervisor_wakeup_count)
            .unwrap_or(0)
    }

    /// Returns peak concurrent `Supervisor` subprocess count ever observed on `task_id` (`<= 1`, `S-26`).
    pub async fn supervisor_peak_active_processes(&self, task_id: &str) -> usize {
        let guard = self.team_runtime.lock().await;
        guard
            .get(task_id)
            .map(|rt| rt.supervisor_peak_active_procs)
            .unwrap_or(0)
    }

    /// Returns the last `EffortLevel` used by `Supervisor` on `task_id` (`EffortLevel::Low` under Shared Quota Guard).
    pub async fn supervisor_last_effective_effort(&self, task_id: &str) -> Option<EffortLevel> {
        let guard = self.team_runtime.lock().await;
        guard
            .get(task_id)
            .and_then(|rt| rt.supervisor_last_effective_effort)
    }

    /// Waits deterministically until any in-flight `Supervisor` patrol on `task_id` exits to 0 processes.
    pub async fn wait_supervisor_idle(&self, task_id: &str, timeout: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let idle = {
                let guard = self.team_runtime.lock().await;
                match guard.get(task_id) {
                    None => true,
                    Some(rt) => {
                        !rt.supervisor_in_flight
                            && rt.supervisor_pending_digest.is_empty()
                            && rt.active_role_counts.get("supervisor").copied().unwrap_or(0) == 0
                    }
                }
            };
            if idle {
                return true;
            }
            if tokio::time::Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// Evaluates `Periodic15m` (or `45m` throttled under `Shared Quota Guard`) and `Stall20m`
    /// triggers across all active team tasks using the injected `SupervisorClock` (`S-26` §一 #1).
    /// Returns the number of tasks woken (or coalesced) by this tick.
    pub async fn tick_supervisor_schedulers(&self) -> Result<usize, AppError> {
        let now_ms = self.supervisor_clock.now_ms();
        let tasks = self
            .store
            .list_tasks(None)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
        let settings = self
            .store
            .get_effective_settings()
            .await
            .unwrap_or_else(|_| fallback_effective_settings(&self.host_id));
        let quotas: Vec<QuotaSnapshotDto> = self
            .store
            .list_quota_snapshots()
            .await
            .unwrap_or_default()
            .into_iter()
            .map(QuotaSnapshotDto::from)
            .collect();
        let doctor = self.store.get_host_doctor_report().await.ok().flatten();

        let mut triggered_count = 0usize;
        for task in tasks {
            if matches!(task.status, TaskStatus::Completed | TaskStatus::Cancelled) {
                continue;
            }
            let Some(orch) = self
                .store
                .get_task_orchestration_state(&task.task_id)
                .await
                .ok()
                .flatten()
            else {
                continue;
            };
            let Some(template) = orch.template.as_ref() else {
                continue;
            };

            let policy = compute_supervisor_schedule_policy(
                &task,
                template,
                &quotas,
                &settings,
                doctor.as_ref(),
                now_ms,
            );
            let (_, current_progress_seq, last_progress_ts_opt) = self
                .store
                .get_task_progress_watermark(&task.task_id)
                .await
                .unwrap_or((0, 0, Some(task.updated_at_ms)));
            let last_progress_ts_ms = last_progress_ts_opt.unwrap_or(task.created_at_ms);

            let (
                existing_sup_opt,
                last_inspected_seq,
                base_periodic_anchor_ms,
                stall_deadline_opt,
            ) = if let Some(ref sup) = orch.supervisor {
                let anchor = {
                    let rt_guard = self.team_runtime.lock().await;
                    rt_guard
                        .get(&task.task_id)
                        .and_then(|r| r.supervisor_last_periodic_anchor_ms)
                        .or(sup.last_wakeup_at_ms)
                        .unwrap_or(task.created_at_ms)
                };
                (
                    Some(sup.clone()),
                    sup.last_inspected_event_seq,
                    anchor,
                    sup.stall_deadline_at_ms,
                )
            } else {
                // On a freshly created team task with no turns/subtasks yet, the creation event itself
                // is the baseline watermark so 15m with zero new events yields 0 wakeups & 0 tokens.
                let baseline_seq = if task.last_turn_seq == 0 && orch.subtasks.is_empty() {
                    current_progress_seq
                } else {
                    0
                };
                (None, baseline_seq, task.created_at_ms, None)
            };

            // Dynamically recompute periodic due time from `base_periodic_anchor_ms + policy.periodic_interval_ms`
            // so switching into `Shared Quota Guard` (`Warning >= 80%`) immediately stretches 15m -> 45m,
            // and `PausedQuotaExhausted` (`100%`) holds automated periodic checks until reset window!
            let effective_next_periodic_at_ms = if policy.paused_quota_exhausted {
                policy
                    .quota_resets_at_ms
                    .filter(|&r| r > now_ms)
                    .unwrap_or_else(|| {
                        base_periodic_anchor_ms
                            .max(now_ms)
                            .saturating_add(policy.periodic_interval_ms)
                    })
            } else {
                base_periodic_anchor_ms.saturating_add(policy.periodic_interval_ms)
            };
            let effective_stall_deadline =
                if matches!(task.status, TaskStatus::Running | TaskStatus::Planning) {
                    let from_progress =
                        last_progress_ts_ms.saturating_add(SUPERVISOR_STALL_WATCHDOG_MS);
                    Some(stall_deadline_opt.map_or(from_progress, |prev| prev.max(from_progress)))
                } else {
                    None
                };

            let decision = evaluate_supervisor_tick(
                task.status,
                now_ms,
                current_progress_seq,
                last_inspected_seq,
                last_progress_ts_ms,
                effective_next_periodic_at_ms,
                effective_stall_deadline,
                policy.periodic_interval_ms,
            );

            match decision {
                SupervisorTickDecision::NotDue => {
                    // If `shared_quota_throttled` or countdowns drifted, refresh snapshot without spawning any process.
                    let needs_sync = existing_sup_opt.as_ref().is_none_or(|s| {
                        s.shared_quota_throttled != policy.shared_quota_throttled
                            || s.next_periodic_check_at_ms != Some(effective_next_periodic_at_ms)
                            || s.stall_deadline_at_ms != effective_stall_deadline
                    });
                    if needs_sync {
                        let mut next_sup = existing_sup_opt.unwrap_or(SupervisorStatusSnapshot {
                            active_flight: false,
                            zero_resident_process: true,
                            last_inspected_event_seq: last_inspected_seq,
                            last_wakeup_at_ms: None,
                            next_periodic_check_at_ms: Some(effective_next_periodic_at_ms),
                            stall_deadline_at_ms: effective_stall_deadline,
                            shared_quota_throttled: policy.shared_quota_throttled,
                            coalesced_pending_triggers: 0,
                            active_escalation: None,
                            recent_notes: Vec::new(),
                        });
                        next_sup.shared_quota_throttled = policy.shared_quota_throttled;
                        next_sup.next_periodic_check_at_ms = Some(effective_next_periodic_at_ms);
                        next_sup.stall_deadline_at_ms = effective_stall_deadline;
                        if let Ok((_, _, envs)) = self
                            .store
                            .commit_supervisor_patrol_event(SupervisorPatrolCommit {
                                task_id: task.task_id.clone(),
                                session_id: None,
                                template_fallback: None,
                                supervisor: next_sup,
                                role_update: None,
                                emit_note: None,
                                updated_at_ms: now_ms,
                            })
                            .await
                        {
                            for mut env in envs {
                                redact_stream_event(&mut env.event, &self.redactor);
                                let _ = self.broadcast_tx.send(env);
                            }
                        }
                    }
                }
                SupervisorTickDecision::SkipPeriodicNoNewEvents {
                    next_periodic_check_at_ms,
                } => {
                    // Zero wakeups, zero subprocess spawns, zero tokens!
                    {
                        let mut rt_map = self.team_runtime.lock().await;
                        let rt = rt_map.entry(task.task_id.clone()).or_default();
                        rt.supervisor_last_periodic_anchor_ms = Some(now_ms);
                    }
                    let mut next_sup = existing_sup_opt.unwrap_or(SupervisorStatusSnapshot {
                        active_flight: false,
                        zero_resident_process: true,
                        last_inspected_event_seq: last_inspected_seq,
                        last_wakeup_at_ms: None,
                        next_periodic_check_at_ms: Some(next_periodic_check_at_ms),
                        stall_deadline_at_ms: effective_stall_deadline,
                        shared_quota_throttled: policy.shared_quota_throttled,
                        coalesced_pending_triggers: 0,
                        active_escalation: None,
                        recent_notes: Vec::new(),
                    });
                    next_sup.shared_quota_throttled = policy.shared_quota_throttled;
                    next_sup.next_periodic_check_at_ms = Some(next_periodic_check_at_ms);
                    next_sup.stall_deadline_at_ms = effective_stall_deadline;
                    next_sup.zero_resident_process = !next_sup.active_flight;
                    if let Ok((_, _, envs)) = self
                        .store
                        .commit_supervisor_patrol_event(SupervisorPatrolCommit {
                            task_id: task.task_id.clone(),
                            session_id: None,
                            template_fallback: None,
                            supervisor: next_sup,
                            role_update: None,
                            emit_note: None,
                            updated_at_ms: now_ms,
                        })
                        .await
                    {
                        for mut env in envs {
                            redact_stream_event(&mut env.event, &self.redactor);
                            let _ = self.broadcast_tx.send(env);
                        }
                    }
                }
                SupervisorTickDecision::FirePeriodic {
                    current_progress_seq: prog_seq,
                    last_inspected_event_seq: prev_seq,
                    ..
                } => {
                    {
                        let mut rt_map = self.team_runtime.lock().await;
                        let rt = rt_map.entry(task.task_id.clone()).or_default();
                        rt.supervisor_last_periodic_anchor_ms = Some(now_ms);
                    }
                    if policy.paused_quota_exhausted {
                        // Subscription quota is 100% exhausted (`S-20` `PausedQuotaExhausted`):
                        // pause automated periodic Supervisor wakeups with 0 subprocess spawns.
                        let paused_next_due = policy
                            .quota_resets_at_ms
                            .filter(|&r| r > now_ms)
                            .unwrap_or_else(|| now_ms.saturating_add(policy.periodic_interval_ms));
                        let mut next_sup = existing_sup_opt.unwrap_or(SupervisorStatusSnapshot {
                            active_flight: false,
                            zero_resident_process: true,
                            last_inspected_event_seq: last_inspected_seq,
                            last_wakeup_at_ms: None,
                            next_periodic_check_at_ms: Some(paused_next_due),
                            stall_deadline_at_ms: effective_stall_deadline,
                            shared_quota_throttled: true,
                            coalesced_pending_triggers: 0,
                            active_escalation: None,
                            recent_notes: Vec::new(),
                        });
                        next_sup.shared_quota_throttled = true;
                        next_sup.next_periodic_check_at_ms = Some(paused_next_due);
                        next_sup.stall_deadline_at_ms = effective_stall_deadline;
                        next_sup.zero_resident_process = !next_sup.active_flight;
                        if let Ok((_, _, envs)) = self
                            .store
                            .commit_supervisor_patrol_event(SupervisorPatrolCommit {
                                task_id: task.task_id.clone(),
                                session_id: None,
                                template_fallback: None,
                                supervisor: next_sup,
                                role_update: None,
                                emit_note: None,
                                updated_at_ms: now_ms,
                            })
                            .await
                        {
                            for mut env in envs {
                                redact_stream_event(&mut env.event, &self.redactor);
                                let _ = self.broadcast_tx.send(env);
                            }
                        }
                        continue;
                    }
                    let digest = format!(
                        "定时增量巡检：事件水位由 #{prev_seq} 推进至 #{prog_seq}{}",
                        if policy.shared_quota_throttled {
                            "（共享额度保护 45m / Low 降频模式）"
                        } else {
                            ""
                        }
                    );
                    self.enqueue_supervisor_wakeup(
                        &task.task_id,
                        SupervisorTrigger::Periodic15m,
                        digest,
                        now_ms,
                    )
                    .await;
                    triggered_count += 1;
                }
                SupervisorTickDecision::FireStall {
                    stalled_ms,
                    next_stall_deadline_at_ms,
                } => {
                    let mut next_sup = existing_sup_opt.unwrap_or(SupervisorStatusSnapshot {
                        active_flight: false,
                        zero_resident_process: true,
                        last_inspected_event_seq: last_inspected_seq,
                        last_wakeup_at_ms: None,
                        next_periodic_check_at_ms: Some(effective_next_periodic_at_ms),
                        stall_deadline_at_ms: Some(next_stall_deadline_at_ms),
                        shared_quota_throttled: policy.shared_quota_throttled,
                        coalesced_pending_triggers: 0,
                        active_escalation: None,
                        recent_notes: Vec::new(),
                    });
                    next_sup.stall_deadline_at_ms = Some(next_stall_deadline_at_ms);
                    next_sup.shared_quota_throttled = policy.shared_quota_throttled;
                    let _ = self
                        .store
                        .commit_supervisor_patrol_event(SupervisorPatrolCommit {
                            task_id: task.task_id.clone(),
                            session_id: None,
                            template_fallback: None,
                            supervisor: next_sup,
                            role_update: None,
                            emit_note: None,
                            updated_at_ms: now_ms,
                        })
                        .await;
                    let minutes = stalled_ms / 60_000;
                    let digest = format!(
                        "20 分钟卡死看门狗触发：任务处于 {:?} 态且已连续 {minutes} 分钟无新事件推进，请只读诊断卡死根因并按需升级人工告警",
                        task.status
                    );
                    self.enqueue_supervisor_wakeup(
                        &task.task_id,
                        SupervisorTrigger::Stall20m,
                        digest,
                        now_ms,
                    )
                    .await;
                    triggered_count += 1;
                }
            }
        }
        Ok(triggered_count)
    }

    /// Lists all Host SSoT 5-role team templates (`S-25` §五).
    pub async fn list_team_templates(&self) -> Result<Vec<TeamTemplateDto>, AppError> {
        let mut templates = self
            .store
            .list_team_templates()
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
        for tpl in &mut templates {
            redact_team_template(tpl, &self.redactor);
        }
        Ok(templates)
    }

    /// Lists all persisted visual/multimodal assets for a task (`S-27` §五 / `GAS-03`),
    /// scrubbing any prompt/title text with `SecretRedactor`.
    pub async fn list_task_assets(&self, task_id: &str) -> Result<Vec<TaskAssetSummary>, AppError> {
        let mut assets = self
            .store
            .list_task_assets(task_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
        for item in &mut assets {
            if let Some(ref mut prompt) = item.prompt {
                redact_in_place(prompt, &self.redactor);
            }
        }
        Ok(assets)
    }

    pub fn with_daemon_bin(mut self, daemon_bin: impl Into<PathBuf>) -> Self {
        self.daemon_bin = daemon_bin.into();
        self
    }

    pub fn with_default_triple(mut self, triple: ExecutorTriple) -> Self {
        self.default_triple = triple;
        self
    }

    pub fn with_external_scanner(mut self, scanner: Arc<ExternalSessionScanner>) -> Self {
        self.external_scanner = scanner;
        self
    }

    pub fn with_verify_gate_timeout(mut self, timeout: Duration) -> Self {
        self.verify_gate_timeout = timeout;
        self
    }

    /// Incrementally lists external CLI sessions discovered on this Host (`S-22` §五).
    pub async fn list_external_sessions(&self) -> Result<Vec<ExternalSessionSummary>, AppError> {
        engine_list_external_sessions(self.store.as_ref(), &self.external_scanner).await
    }

    /// Returns a zero-copy redacted preview + live lock status for an external session (`S-22` §五).
    pub async fn preview_external_session(
        &self,
        external_id: &str,
        harness: HarnessKind,
    ) -> Result<ExternalSessionPreview, AppError> {
        engine_preview_external_session(
            &self.host_id,
            self.store.as_ref(),
            &self.external_scanner,
            external_id,
            harness,
        )
        .await
    }

    pub fn with_leases(mut self, leases: Arc<WorktreeLeaseManager>) -> Self {
        self.leases = leases;
        self
    }

    pub fn with_git_bin(mut self, git_bin: impl Into<PathBuf>) -> Self {
        self.git_bin = git_bin.into();
        self
    }

    pub fn with_gh_provider(mut self, gh_provider: Arc<dyn GhPrProvider>) -> Self {
        self.gh_provider = gh_provider;
        self
    }

    pub fn with_remote_url_override(mut self, remote_url: impl Into<String>) -> Self {
        self.remote_url_override = Some(remote_url.into());
        self
    }

    pub fn with_doctor_prober(mut self, prober: Arc<HostDoctorProber>) -> Self {
        self.doctor_prober = Some(prober);
        self
    }

    /// Configures finite exponential backoff retry count & base delay for `TurnErrorCategory::TransientNetwork`
    /// (`S-20` §一.2: production default is `2` retries with `1s -> 2s` backoff; tests may shorten delay).
    pub fn with_transient_retry_policy(
        mut self,
        max_retries: u32,
        base_delay: Duration,
    ) -> Self {
        self.max_transient_retries = max_retries;
        self.transient_retry_base_delay = base_delay;
        self
    }

    pub fn with_approval_hibernation_timeout(mut self, timeout: Duration) -> Self {
        self.approvals = Arc::new(
            ApprovalManager::new(
                self.host_id.clone(),
                Arc::clone(&self.store),
                self.broadcast_tx.clone(),
            )
            .with_hibernation_timeout(timeout),
        );
        self
    }

    pub fn approval_manager(&self) -> &Arc<ApprovalManager<S>> {
        &self.approvals
    }

    pub fn subscribe(&self) -> broadcast::Receiver<EventEnvelope> {
        self.broadcast_tx.subscribe()
    }

    pub fn store(&self) -> &Arc<S> {
        &self.store
    }

    pub async fn is_task_running(&self, task_id: &str) -> bool {
        let guard = self.tasks.lock().await;
        guard
            .get(task_id)
            .and_then(|s| s.active.as_ref())
            .is_some()
    }

    pub async fn last_turn_seq(&self, task_id: &str) -> u32 {
        let guard = self.tasks.lock().await;
        guard.get(task_id).map(|s| s.last_turn_seq).unwrap_or(0)
    }

    pub async fn handle_command(
        &self,
        env: ClientCommandEnvelope,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        match env.command {
            ClientCommand::SendTurn {
                task_id,
                prompt,
                mentions,
                asset_hashes,
                expected_last_turn_seq,
            } => {
                self.handle_send_turn(
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    task_id,
                    prompt,
                    mentions,
                    asset_hashes,
                    expected_last_turn_seq,
                    now_ms,
                )
                .await
            }
            ClientCommand::SteerTurn {
                task_id,
                text,
                force_preempt,
            } => {
                let raw_steer = text.clone();
                let res = self.handle_steer_turn(&task_id, text, force_preempt).await;
                if matches!(res, Ok(StreamCommandOutcome::Steered { .. })) {
                    self.capture_passive_learning_episode(
                        Some(&task_id),
                        cc_protocol::LearningEpisodeSignal::MidTurnSteer,
                        &raw_steer,
                        now_ms,
                    )
                    .await;
                }
                res
            }
            ClientCommand::InterruptTask { task_id } => {
                let res = self.handle_interrupt_task(&task_id).await;
                if matches!(res, Ok(StreamCommandOutcome::Interrupted { .. })) {
                    self.capture_passive_learning_episode(
                        Some(&task_id),
                        cc_protocol::LearningEpisodeSignal::InterruptRedirect,
                        &format!("interrupted active turn on task {task_id}"),
                        now_ms,
                    )
                    .await;
                }
                res
            }
            ClientCommand::ResetTaskSession { task_id } => {
                self.handle_reset_task_session(
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    task_id,
                    now_ms,
                )
                .await
            }
            ClientCommand::ResumeSuspendedTurn { task_id } => {
                self.handle_resume_suspended_turn(
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    task_id,
                    now_ms,
                )
                .await
            }
            ClientCommand::ResolveApproval {
                approval_id,
                decision,
                updated_input_json,
                trust_prefix: _,
            } => {
                let deny_note = if matches!(decision, ApprovalResolution::Reject) {
                    updated_input_json
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                } else {
                    None
                };
                let approval_task_id = if deny_note.is_some() {
                    self.store
                        .get_approval(&approval_id)
                        .await
                        .ok()
                        .flatten()
                        .map(|a| a.task_id)
                } else {
                    None
                };
                let res = self
                    .handle_resolve_approval(
                        env.client_cmd_id,
                        &env.client_pubkey_hex,
                        approval_id.clone(),
                        decision,
                        updated_input_json,
                        now_ms,
                    )
                    .await;
                if matches!(res, Ok(StreamCommandOutcome::ApprovalResolved { .. }))
                    && let Some(note) = deny_note.as_deref()
                {
                    self.capture_passive_learning_episode(
                        approval_task_id.as_deref(),
                        cc_protocol::LearningEpisodeSignal::ApprovalDeniedWithNote,
                        note,
                        now_ms,
                    )
                    .await;
                }
                res
            }
            ClientCommand::RevokeSessionTrust { task_id, rule_id } => {
                self.handle_revoke_session_trust(
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    task_id,
                    rule_id,
                    now_ms,
                )
                .await
            }
            ClientCommand::AddDiffComment {
                task_id,
                rel_path,
                line_no,
                side,
                body,
            } => {
                self.handle_add_diff_comment(
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    task_id,
                    rel_path,
                    line_no,
                    side,
                    body,
                    now_ms,
                )
                .await
            }
            ClientCommand::UpdateDiffComment {
                task_id,
                comment_id,
                body,
            } => {
                self.handle_update_diff_comment(
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    task_id,
                    comment_id,
                    body,
                    now_ms,
                )
                .await
            }
            ClientCommand::DeleteDiffComment {
                task_id,
                comment_id,
            } => {
                self.handle_delete_diff_comment(
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    task_id,
                    comment_id,
                    now_ms,
                )
                .await
            }
            ClientCommand::SubmitDiffCommentsBatch {
                task_id,
                comment_ids,
            } => {
                let batch_count = comment_ids.len();
                let res = self
                    .handle_submit_diff_comments_batch(
                        env.client_cmd_id,
                        &env.client_pubkey_hex,
                        task_id.clone(),
                        comment_ids,
                        now_ms,
                    )
                    .await;
                if matches!(
                    res,
                    Ok(StreamCommandOutcome::DiffCommentsBatchSubmitted { submitted_count, .. })
                        if submitted_count > 0
                ) && batch_count > 0
                {
                    self.capture_passive_learning_episode(
                        Some(&task_id),
                        cc_protocol::LearningEpisodeSignal::DiffBatchRework,
                        &format!("submitted {batch_count} inline diff review comments for rework"),
                        now_ms,
                    )
                    .await;
                }
                res
            }
            ClientCommand::RollbackTurn {
                task_id,
                target_turn_seq,
                strategy,
            } => {
                let res = self
                    .handle_rollback_turn(
                        env.client_cmd_id,
                        &env.client_pubkey_hex,
                        task_id.clone(),
                        target_turn_seq,
                        strategy,
                        now_ms,
                    )
                    .await;
                if matches!(res, Ok(StreamCommandOutcome::TurnRolledBack { .. })) {
                    self.capture_passive_learning_episode(
                        Some(&task_id),
                        cc_protocol::LearningEpisodeSignal::TurnRollback,
                        &format!("rolled back turn {target_turn_seq} on task {task_id}"),
                        now_ms,
                    )
                    .await;
                }
                res
            }
            ClientCommand::DisposeTask { task_id, policy } => {
                let res = self
                    .handle_dispose_task(
                        env.client_cmd_id,
                        &env.client_pubkey_hex,
                        task_id,
                        policy,
                        now_ms,
                    )
                    .await;
                if matches!(res, Ok(StreamCommandOutcome::TaskDisposed { .. })) {
                    self.spawn_terminal_memory_distillation(now_ms);
                }
                res
            }
            ClientCommand::SwitchExecutor {
                task_id,
                target,
                channel_id,
                enable_safe_switchback,
            } => {
                let target_clone = target.clone();
                let res = self
                    .handle_switch_executor(
                        env.client_cmd_id,
                        &env.client_pubkey_hex,
                        task_id.clone(),
                        target,
                        channel_id,
                        enable_safe_switchback,
                        now_ms,
                    )
                    .await;
                if matches!(res, Ok(StreamCommandOutcome::ExecutorSwitched { .. })) {
                    self.capture_passive_learning_episode(
                        Some(&task_id),
                        cc_protocol::LearningEpisodeSignal::ManualExecutorOverride,
                        &format!(
                            "manual switch to {:?} ({})",
                            target_clone.harness, target_clone.model_id
                        ),
                        now_ms,
                    )
                    .await;
                    let _ = self
                        .store
                        .record_harness_routing_outcome(
                            "general",
                            target_clone.harness,
                            &target_clone.model_id,
                            true,
                            false,
                            false,
                            now_ms,
                        )
                        .await;
                }
                res
            }
            ClientCommand::CancelSafeSwitchback { task_id } => {
                self.handle_cancel_safe_switchback(
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    task_id,
                    now_ms,
                )
                .await
            }
            ClientCommand::TakeoverExternalSession {
                external_id,
                harness,
            } => {
                let res = engine_takeover_external_session(
                    self.store.as_ref(),
                    &self.external_scanner,
                    &self.redactor,
                    TakeoverExternalSessionCtx {
                        host_id: &self.host_id,
                        cmd_id: env.client_cmd_id,
                        client_pubkey: &env.client_pubkey_hex,
                        external_id: &external_id,
                        harness,
                        now_ms,
                    },
                )
                .await?;
                for mut out_env in res.envelopes {
                    redact_stream_event(&mut out_env.event, &self.redactor);
                    let _ = self.broadcast_tx.send(out_env);
                }
                if res.converged_duplicate {
                    Ok(StreamCommandOutcome::DuplicateIgnored {
                        result_seq: res.event_seq,
                    })
                } else {
                    Ok(StreamCommandOutcome::ExternalSessionTakenOver {
                        task_id: res.task_id,
                        external_id: res.external_id,
                        harness: res.harness,
                        delta_items: res.delta_items,
                        event_seq: res.event_seq,
                    })
                }
            }
            ClientCommand::ReleaseExternalSession { task_id } => {
                let running = self.is_task_running(&task_id).await;
                let res = engine_release_external_session(
                    self.store.as_ref(),
                    &self.redactor,
                    ReleaseExternalSessionCtx {
                        host_id: &self.host_id,
                        cmd_id: env.client_cmd_id,
                        client_pubkey: &env.client_pubkey_hex,
                        task_id: &task_id,
                        is_task_running: running,
                        now_ms,
                    },
                )
                .await?;
                if let Some(mut out_env) = res.envelope {
                    redact_stream_event(&mut out_env.event, &self.redactor);
                    let _ = self.broadcast_tx.send(out_env);
                    Ok(StreamCommandOutcome::ExternalSessionReleased {
                        task_id: res.task_id,
                        external_id: res.external_id,
                        resume_command: res.resume_command,
                        event_seq: res.event_seq,
                    })
                } else {
                    Ok(StreamCommandOutcome::DuplicateIgnored {
                        result_seq: res.event_seq,
                    })
                }
            }
            ClientCommand::SyncExternalSessionDelta { task_id } => {
                let res = engine_sync_external_session_delta(
                    self.store.as_ref(),
                    &self.external_scanner,
                    &self.redactor,
                    SyncExternalSessionDeltaCtx {
                        host_id: &self.host_id,
                        cmd_id: env.client_cmd_id,
                        client_pubkey: &env.client_pubkey_hex,
                        task_id: &task_id,
                        now_ms,
                    },
                )
                .await?;
                if let Some(mut out_env) = res.envelope {
                    redact_stream_event(&mut out_env.event, &self.redactor);
                    let _ = self.broadcast_tx.send(out_env);
                    Ok(StreamCommandOutcome::ExternalSessionDeltaSynced {
                        task_id: res.task_id,
                        external_id: res.external_id,
                        delta_items: res.delta_items,
                        event_seq: res.event_seq,
                    })
                } else {
                    Ok(StreamCommandOutcome::DuplicateIgnored {
                        result_seq: res.event_seq,
                    })
                }
            }
            ClientCommand::ControlGoal { task_id, action } => {
                self.handle_control_goal(
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    task_id,
                    action,
                    now_ms,
                )
                .await
            }
            ClientCommand::DecidePlan {
                plan_id,
                approved,
                feedback,
            } => {
                let reject_fb = if !approved { feedback.clone() } else { None };
                let res = self
                    .handle_decide_plan(
                        env.client_cmd_id,
                        &env.client_pubkey_hex,
                        plan_id,
                        approved,
                        feedback,
                        now_ms,
                    )
                    .await;
                if let Ok(StreamCommandOutcome::PlanDecided {
                    task_id: ref decided_task_id,
                    approved: false,
                    ..
                }) = res
                    && let Some(fb) = reject_fb.as_deref()
                {
                    self.capture_passive_learning_episode(
                        Some(decided_task_id.as_str()),
                        cc_protocol::LearningEpisodeSignal::PlanRejected,
                        fb,
                        now_ms,
                    )
                    .await;
                }
                res
            }
            ClientCommand::UpsertTeamTemplate { template } => {
                self.handle_upsert_team_template(
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    template,
                    now_ms,
                )
                .await
            }
            ClientCommand::DeleteTeamTemplate { template_id } => {
                self.handle_delete_team_template(
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    template_id,
                    now_ms,
                )
                .await
            }
            ClientCommand::DecideAgentsMdSync {
                task_id,
                proposal_id,
                approved,
            } => {
                self.handle_decide_agents_md_sync(
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    task_id,
                    proposal_id,
                    approved,
                    now_ms,
                )
                .await
            }
            ClientCommand::TriggerSupervisorNow { task_id } => {
                self.handle_trigger_supervisor_now(
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    task_id,
                    now_ms,
                )
                .await
            }
            ClientCommand::ResolveSupervisorEscalation {
                task_id,
                escalation_id,
                steer_prompt,
                pause_task,
            } => {
                self.handle_resolve_supervisor_escalation(
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    task_id,
                    escalation_id,
                    steer_prompt,
                    pause_task,
                    now_ms,
                )
                .await
            }
            ClientCommand::GenerateDesignAsset {
                task_id,
                prompt,
                reference_blake3,
            } => {
                self.handle_generate_design_asset(
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    task_id,
                    prompt,
                    reference_blake3,
                    now_ms,
                )
                .await
            }
            ClientCommand::RegisterDesignMockup {
                task_id,
                blake3_hex,
                title,
            } => {
                self.handle_register_design_mockup(
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    task_id,
                    blake3_hex,
                    title,
                    now_ms,
                )
                .await
            }
            ClientCommand::AdoptAsset {
                task_id,
                blake3_hex,
                adopt,
            } => {
                self.handle_adopt_asset(
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    task_id,
                    blake3_hex,
                    adopt,
                    now_ms,
                )
                .await
            }
            ClientCommand::UpsertCronJob { job_json } => {
                self.handle_upsert_cron_job(
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    job_json,
                    now_ms,
                )
                .await
            }
            ClientCommand::SetCronJobEnabled { cron_id, enabled } => {
                self.handle_set_cron_job_enabled(
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    cron_id,
                    enabled,
                    now_ms,
                )
                .await
            }
            ClientCommand::DeleteCronJob { cron_id } => {
                self.handle_delete_cron_job(
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    cron_id,
                    now_ms,
                )
                .await
            }
            ClientCommand::TriggerCronNow { cron_id } => {
                self.handle_trigger_cron_now(
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    cron_id,
                    now_ms,
                )
                .await
            }
            ClientCommand::SetTaskMute {
                task_id,
                muted_until_ms,
            } => {
                self.handle_set_task_mute(
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    task_id,
                    muted_until_ms,
                    now_ms,
                )
                .await
            }
            ClientCommand::ArchiveTask { task_id, archive } => {
                let res = self
                    .handle_archive_task(
                        env.client_cmd_id,
                        &env.client_pubkey_hex,
                        task_id,
                        archive,
                        now_ms,
                    )
                    .await;
                if archive && matches!(res, Ok(StreamCommandOutcome::TaskArchived { .. })) {
                    self.spawn_terminal_memory_distillation(now_ms);
                }
                res
            }
            ClientCommand::ExecuteWorktreeGc {
                task_ids,
                force_dirty,
            } => {
                self.handle_execute_worktree_gc(
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    task_ids,
                    force_dirty,
                    now_ms,
                )
                .await
            }
            ClientCommand::TightenDataDirPermissions => {
                match self
                    .security_auditor
                    .tighten_and_commit(
                        &self.host_id,
                        self.store.as_ref(),
                        env.client_cmd_id,
                        &env.client_pubkey_hex,
                        now_ms,
                    )
                    .await?
                {
                    SecurityTightenOutcome::Updated { report, mut envelope } => {
                        redact_stream_event(&mut envelope.event, &self.redactor);
                        let event_seq = envelope.event_seq;
                        let _ = self.broadcast_tx.send(*envelope);
                        Ok(StreamCommandOutcome::SecurityPostureUpdated {
                            report: Box::new(report),
                            event_seq,
                        })
                    }
                    SecurityTightenOutcome::DuplicateIgnored { result_seq } => {
                        Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
                    }
                }
            }
            ClientCommand::ImportV1Projects {
                manifest_path,
                selected_repo_paths,
            } => {
                match execute_v1_project_import(
                    &self.host_id,
                    self.store.as_ref(),
                    &self.v1_migration_config,
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    &manifest_path,
                    &selected_repo_paths,
                    now_ms,
                )
                .await?
                {
                    V1ImportExecutionOutcome::Applied {
                        imported_count,
                        skipped_count,
                        mut envelopes,
                        ..
                    } => {
                        let event_seq = envelopes.last().map_or(0, |e| e.event_seq);
                        for ev in &mut envelopes {
                            redact_stream_event(&mut ev.event, &self.redactor);
                        }
                        for ev in envelopes {
                            let _ = self.broadcast_tx.send(ev);
                        }
                        Ok(StreamCommandOutcome::V1ProjectsImported {
                            imported_count,
                            skipped_count,
                            event_seq,
                        })
                    }
                    V1ImportExecutionOutcome::DuplicateIgnored { result_seq } => {
                        Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
                    }
                }
            }
            ClientCommand::RecordCutoverSignOff {
                checklist_digest_blake3,
                note,
            } => {
                match execute_record_cutover_signoff(
                    &self.host_id,
                    self.store.as_ref(),
                    self.burnin_telemetry.as_ref(),
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    &checklist_digest_blake3,
                    note.as_deref(),
                    now_ms,
                )
                .await?
                {
                    CutoverSignOffExecutionOutcome::Applied {
                        report,
                        mut envelope,
                        ..
                    } => {
                        redact_stream_event(&mut envelope.event, &self.redactor);
                        let event_seq = envelope.event_seq;
                        let _ = self.broadcast_tx.send(*envelope);
                        Ok(StreamCommandOutcome::CutoverSignOffUpdated { report, event_seq })
                    }
                    CutoverSignOffExecutionOutcome::DuplicateIgnored { result_seq } => {
                        Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
                    }
                }
            }
            ClientCommand::UpsertLearningItem { input } => {
                match crate::memory_kernel::execute_upsert_learning_item(
                    self.store.as_ref(),
                    self.redactor.as_ref(),
                    &self.learning_home_dir,
                    &self.host_id,
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    *input,
                    now_ms,
                )
                .await?
                {
                    cc_db::UpsertLearningItemOutcome::Applied { mut envelopes, .. } => {
                        let event_seq = envelopes.first().map(|e| e.event_seq).unwrap_or(0);
                        for ev in &mut envelopes {
                            redact_stream_event(&mut ev.event, &self.redactor);
                            let _ = self.broadcast_tx.send(ev.clone());
                        }
                        Ok(StreamCommandOutcome::LearningMutated { event_seq })
                    }
                    cc_db::UpsertLearningItemOutcome::Duplicate { result_seq } => {
                        Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
                    }
                }
            }
            ClientCommand::RollbackLearningRevision {
                item_id,
                target_revision_no,
                reason,
            } => {
                match crate::memory_kernel::execute_rollback_learning_revision(
                    self.store.as_ref(),
                    self.redactor.as_ref(),
                    &self.learning_home_dir,
                    &self.host_id,
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    &item_id,
                    target_revision_no,
                    reason,
                    now_ms,
                )
                .await?
                {
                    cc_db::RollbackLearningRevisionOutcome::Applied { mut envelope, .. } => {
                        redact_stream_event(&mut envelope.event, &self.redactor);
                        let event_seq = envelope.event_seq;
                        let _ = self.broadcast_tx.send(*envelope);
                        Ok(StreamCommandOutcome::LearningMutated { event_seq })
                    }
                    cc_db::RollbackLearningRevisionOutcome::Duplicate { result_seq } => {
                        Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
                    }
                }
            }
            ClientCommand::DeleteLearningItem { item_id } => {
                match crate::memory_kernel::execute_delete_learning_item(
                    self.store.as_ref(),
                    &self.learning_home_dir,
                    &self.host_id,
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    &item_id,
                    now_ms,
                )
                .await?
                {
                    cc_db::DeleteLearningItemOutcome::Applied { mut envelope, .. } => {
                        redact_stream_event(&mut envelope.event, &self.redactor);
                        let event_seq = envelope.event_seq;
                        let _ = self.broadcast_tx.send(*envelope);
                        Ok(StreamCommandOutcome::LearningMutated { event_seq })
                    }
                    cc_db::DeleteLearningItemOutcome::Duplicate { result_seq } => {
                        Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
                    }
                }
            }
            ClientCommand::SyncGlobalMemoryBundle { items } => {
                match crate::memory_kernel::execute_sync_global_memory_bundle(
                    self.store.as_ref(),
                    self.redactor.as_ref(),
                    &self.learning_home_dir,
                    &self.host_id,
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    items,
                    now_ms,
                )
                .await?
                {
                    cc_db::SyncGlobalMemoryBundleOutcome::Applied { mut envelopes, .. } => {
                        let event_seq = envelopes.first().map(|e| e.event_seq).unwrap_or(0);
                        for ev in &mut envelopes {
                            redact_stream_event(&mut ev.event, &self.redactor);
                            let _ = self.broadcast_tx.send(ev.clone());
                        }
                        Ok(StreamCommandOutcome::LearningMutated { event_seq })
                    }
                    cc_db::SyncGlobalMemoryBundleOutcome::Duplicate { result_seq } => {
                        Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
                    }
                }
            }
            ClientCommand::UpdateSelfEvolutionConfig { config } => {
                match crate::memory_distiller::execute_update_self_evolution_config(
                    self.store.as_ref(),
                    self.redactor.as_ref(),
                    &self.host_id,
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    *config,
                    now_ms,
                )
                .await?
                {
                    cc_db::UpdateSelfEvolutionConfigOutcome::Applied { mut envelope, .. } => {
                        redact_stream_event(&mut envelope.event, &self.redactor);
                        let event_seq = envelope.event_seq;
                        let _ = self.broadcast_tx.send(*envelope);
                        Ok(StreamCommandOutcome::SelfEvolutionConfigUpdated { event_seq })
                    }
                    cc_db::UpdateSelfEvolutionConfigOutcome::Duplicate { result_seq } => {
                        Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
                    }
                }
            }
            ClientCommand::TriggerMemoryDistillation { project_id } => {
                let (summary, event_seq) =
                    crate::memory_distiller::run_single_flight_distillation(
                        self.store.as_ref(),
                        self.distiller_runner.as_ref(),
                        &self.distiller_runtime,
                        &self.broadcast_tx,
                        self.redactor.as_ref(),
                        &self.learning_home_dir,
                        &self.host_id,
                        &self.default_triple,
                        cc_protocol::DistillationTriggerKind::ManualImmediate,
                        project_id.as_deref(),
                        now_ms,
                    )
                    .await?;
                Ok(StreamCommandOutcome::MemoryDistillationFinished {
                    summary: Box::new(summary),
                    event_seq,
                })
            }
            ClientCommand::InitOptimizationFeatureTree { project_id } => {
                match crate::optimizer_scheduler::execute_init_optimization_feature_tree(
                    self.store.as_ref(),
                    &self.host_id,
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    &project_id,
                    now_ms,
                )
                .await?
                {
                    cc_db::ReplaceFeatureTreeOutcome::Applied { mut envelope, .. } => {
                        redact_stream_event(&mut envelope.event, &self.redactor);
                        let event_seq = envelope.event_seq;
                        let _ = self.broadcast_tx.send(*envelope);
                        Ok(StreamCommandOutcome::OptimizationMutated { event_seq })
                    }
                    cc_db::ReplaceFeatureTreeOutcome::Duplicate { result_seq } => {
                        Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
                    }
                }
            }
            ClientCommand::UpdateOptimizationConfig { config } => {
                match crate::optimizer_scheduler::execute_update_optimization_config(
                    self.store.as_ref(),
                    self.redactor.as_ref(),
                    &self.host_id,
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    *config,
                    now_ms,
                )
                .await?
                {
                    cc_db::UpdateOptimizationConfigOutcome::Applied { mut envelope, .. } => {
                        redact_stream_event(&mut envelope.event, &self.redactor);
                        let event_seq = envelope.event_seq;
                        let _ = self.broadcast_tx.send(*envelope);
                        Ok(StreamCommandOutcome::OptimizationMutated { event_seq })
                    }
                    cc_db::UpdateOptimizationConfigOutcome::Duplicate { result_seq } => {
                        Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
                    }
                }
            }
            ClientCommand::SubmitOptimizationFeedback {
                project_id,
                node_key,
                file_path,
                severity,
                body,
            } => {
                match crate::optimizer_scheduler::execute_submit_optimization_feedback(
                    self.store.as_ref(),
                    self.redactor.as_ref(),
                    &self.host_id,
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    &project_id,
                    node_key.as_deref(),
                    file_path.as_deref(),
                    severity,
                    &body,
                    now_ms,
                )
                .await?
                {
                    cc_db::UpsertOptimizationFindingOutcome::Applied { mut envelope, .. } => {
                        redact_stream_event(&mut envelope.event, &self.redactor);
                        let event_seq = envelope.event_seq;
                        let _ = self.broadcast_tx.send(*envelope);
                        Ok(StreamCommandOutcome::OptimizationMutated { event_seq })
                    }
                    cc_db::UpsertOptimizationFindingOutcome::Duplicate { result_seq } => {
                        Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
                    }
                }
            }
            ClientCommand::StartOptimizationRun { input } => {
                match crate::optimizer_pipeline::execute_start_optimization_run(
                    self.store.as_ref(),
                    &self.optimizer_runtime,
                    self.optimizer_role_runner.as_ref(),
                    self.optimizer_gate_runner.as_ref(),
                    self.safety_guard.as_ref(),
                    self.redactor.as_ref(),
                    &self.host_id,
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    input,
                    &self.default_triple,
                    now_ms,
                )
                .await?
                {
                    crate::optimizer_pipeline::OptimizationPipelineOutcome::Applied {
                        mut envelope,
                        ..
                    } => {
                        redact_stream_event(&mut envelope.event, &self.redactor);
                        let event_seq = envelope.event_seq;
                        let _ = self.broadcast_tx.send(*envelope);
                        Ok(StreamCommandOutcome::OptimizationMutated { event_seq })
                    }
                    crate::optimizer_pipeline::OptimizationPipelineOutcome::Duplicate {
                        result_seq,
                    } => Ok(StreamCommandOutcome::DuplicateIgnored { result_seq }),
                    crate::optimizer_pipeline::OptimizationPipelineOutcome::NoEligibleNode
                    | crate::optimizer_pipeline::OptimizationPipelineOutcome::AlreadySettled {
                        ..
                    } => Ok(StreamCommandOutcome::OptimizationMutated { event_seq: 0 }),
                }
            }
            ClientCommand::ApproveOptimizationMerge { project_id, run_id } => {
                match crate::optimizer_pipeline::execute_approve_optimization_merge(
                    self.store.as_ref(),
                    &self.optimizer_runtime,
                    self.redactor.as_ref(),
                    &self.host_id,
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    &project_id,
                    &run_id,
                    now_ms,
                )
                .await?
                {
                    crate::optimizer_pipeline::OptimizationPipelineOutcome::Applied {
                        mut envelope,
                        ..
                    } => {
                        redact_stream_event(&mut envelope.event, &self.redactor);
                        let event_seq = envelope.event_seq;
                        let _ = self.broadcast_tx.send(*envelope);
                        Ok(StreamCommandOutcome::OptimizationMutated { event_seq })
                    }
                    crate::optimizer_pipeline::OptimizationPipelineOutcome::Duplicate {
                        result_seq,
                    } => Ok(StreamCommandOutcome::DuplicateIgnored { result_seq }),
                    crate::optimizer_pipeline::OptimizationPipelineOutcome::AlreadySettled {
                        ..
                    }
                    | crate::optimizer_pipeline::OptimizationPipelineOutcome::NoEligibleNode => {
                        Ok(StreamCommandOutcome::OptimizationMutated { event_seq: 0 })
                    }
                }
            }
            ClientCommand::DiscardOptimizationRun {
                project_id,
                run_id,
                reason,
            } => {
                match crate::optimizer_pipeline::execute_discard_optimization_run(
                    self.store.as_ref(),
                    &self.optimizer_runtime,
                    self.redactor.as_ref(),
                    &self.host_id,
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    &project_id,
                    &run_id,
                    reason.as_deref(),
                    now_ms,
                )
                .await?
                {
                    crate::optimizer_pipeline::OptimizationPipelineOutcome::Applied {
                        mut envelope,
                        ..
                    } => {
                        redact_stream_event(&mut envelope.event, &self.redactor);
                        let event_seq = envelope.event_seq;
                        let _ = self.broadcast_tx.send(*envelope);
                        Ok(StreamCommandOutcome::OptimizationMutated { event_seq })
                    }
                    crate::optimizer_pipeline::OptimizationPipelineOutcome::Duplicate {
                        result_seq,
                    } => Ok(StreamCommandOutcome::DuplicateIgnored { result_seq }),
                    crate::optimizer_pipeline::OptimizationPipelineOutcome::AlreadySettled {
                        ..
                    }
                    | crate::optimizer_pipeline::OptimizationPipelineOutcome::NoEligibleNode => {
                        Ok(StreamCommandOutcome::OptimizationMutated { event_seq: 0 })
                    }
                }
            }
            _ => Err(AppError::from_code(
                ErrorCode::InternalError,
                Some(self.host_id.clone()),
                Some(self.default_triple.harness),
            )),
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn handle_send_turn(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: String,
        prompt: String,
        mentions: Vec<cc_protocol::ContextMention>,
        asset_hashes: Vec<String>,
        expected_last_turn_seq: Option<u32>,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        let is_team_task = self
            .store
            .get_task_orchestration_state(&task_id)
            .await
            .ok()
            .flatten()
            .and_then(|o| o.template)
            .is_some();
        let entry_role = if is_team_task {
            RoleSlot::Orchestrator
        } else {
            RoleSlot::Implementer
        };
        self.dispatch_send_turn(SendTurnRequest {
            cmd_id,
            client_pubkey,
            task_id,
            role: entry_role,
            prompt,
            mentions,
            asset_hashes,
            expected_last_turn_seq,
            now_ms,
            from_resume: false,
        })
        .await
    }

    async fn dispatch_send_turn(
        &self,
        req: SendTurnRequest<'_>,
    ) -> Result<StreamCommandOutcome, AppError> {
        let SendTurnRequest {
            cmd_id,
            client_pubkey,
            task_id,
            role,
            prompt,
            mentions,
            asset_hashes,
            expected_last_turn_seq,
            now_ms,
            from_resume,
        } = req;
        let redacted_prompt = self.redactor.redact_cow(&prompt).into_owned();
        let (first_steer_tx, first_steer_rx) = mpsc::channel::<MidTurnSteerSignal>(32);
        let steer_slot = Arc::new(std::sync::Mutex::new(SteerRelaySlot {
            live_tx: Some(first_steer_tx),
            buffered: Vec::new(),
            closed: false,
        }));
        let cancel = AdapterCancelToken::new();

        // Idempotent dedup MUST precede the active-turn busy check so retried deliveries
        // of the same `client_cmd_id` while the turn is running return `DuplicateIgnored`.
        if let Some(result_seq) = self
            .store
            .find_dedup_seq(cmd_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            return Ok(StreamCommandOutcome::DuplicateIgnored { result_seq });
        }

        // Fast non-mutating busy check so a second SendTurn while a turn is already actively
        // running or being resumed fails immediately without blocking behind the worktree lease.
        {
            let guard = self.tasks.lock().await;
            if guard
                .get(&task_id)
                .is_some_and(|s| s.active.is_some() || (!from_resume && s.resuming_suspended))
            {
                let mut err = AppError::from_code(
                    ErrorCode::TurnExecutionFailed,
                    Some(self.host_id.clone()),
                    Some(self.default_triple.harness),
                );
                err.summary = "当前任务仍在执行中，请使用插入引导或先中断当前轮次".to_owned();
                return Err(err);
            }
        }

        // Serialize `SendTurn`, `RollbackTurn`, and `DisposeTask` via `WorktreeAccessLease`
        // BEFORE reading `last_turn_seq`, checking terminal status, or reading worktree files (`S-16` §4.2).
        // Non-writing roles (`Orchestrator` / `Reviewer` / `Supervisor` / `Designer`) acquire `SharedReader`
        // so `Orchestrator` dispatching `Implementer` subtasks never deadlocks behind its own turn (`S-25`).
        let write_lease = if role_requires_exclusive_writer_lease(&role) {
            HeldWorktreeLease::Exclusive(self.leases.acquire_exclusive_writer(&task_id).await)
        } else {
            HeldWorktreeLease::Shared(self.leases.acquire_shared_reader(&task_id).await)
        };

        // Hydrate durable task & session metadata while holding the worktree lease.
        let task_detail = self.store.get_task(&task_id).await.ok().flatten();
        if let Some(ref task) = task_detail
            && matches!(task.status, TaskStatus::Cancelled | TaskStatus::Completed)
        {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                Some(task.default_triple.harness),
            )
            .with_summary("当前任务已处于终态，无法继续发送指令"));
        }
        let stored_session = self
            .store
            .get_active_session(&task_id, role.clone())
            .await
            .ok()
            .flatten();
        let orch_state = self
            .store
            .get_task_orchestration_state(&task_id)
            .await
            .ok()
            .flatten();
        let mut resolved_worktree = PathBuf::from(".");
        let mut resolved_triple = self.default_triple.clone();
        let mut resolved_permission = PermissionLevel::Supervised;
        let mut project_id: Option<String> = None;
        let mut project_safe_commands: Vec<String> = Vec::new();
        let mut session_trust_rules = Vec::new();
        let mut active_channel_id = stored_session
            .as_ref()
            .map(|s| s.channel_id.trim())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                task_detail
                    .as_ref()
                    .and_then(|t| t.channel_id.as_deref())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .map(|s| self.redactor.redact_cow(s).into_owned())
            .unwrap_or_else(|| "default".to_owned());

        if let Some(ref task) = task_detail {
            project_id = Some(task.project_id.clone());
            resolved_triple = task.default_triple.clone();
            resolved_permission = task.permission_level;
            session_trust_rules = task.session_trust_rules.clone();
            let proj = self.store.get_project(&task.project_id).await.ok().flatten();
            if let Some(ref p) = proj {
                project_safe_commands = p.safe_commands.clone();
            }
            if let Some(ref wt) = task.worktree_path
                && !wt.trim().is_empty()
            {
                resolved_worktree = expand_tilde_path(wt.trim());
            } else if let Some(ref p) = proj
                && !p.repo_path.trim().is_empty()
            {
                resolved_worktree = expand_tilde_path(p.repo_path.trim());
            }
            if let Some(tpl) = orch_state.as_ref().and_then(|o| o.template.as_ref()) {
                let settings = self
                    .store
                    .get_effective_settings()
                    .await
                    .unwrap_or_else(|_| fallback_effective_settings(&self.host_id));
                let quotas: Vec<QuotaSnapshotDto> = self
                    .store
                    .list_quota_snapshots()
                    .await
                    .unwrap_or_default()
                    .into_iter()
                    .map(|q| QuotaSnapshotDto {
                        harness: q.harness,
                        channel_id: q.channel_id,
                        usage_pct: q.usage_pct,
                        health: q.health,
                        resets_at_ms: q.resets_at_ms,
                        updated_at_ms: q.updated_at_ms,
                    })
                    .collect();
                let doctor = self.store.get_host_doctor_report().await.ok().flatten();
                let target = resolve_role_execution_target(
                    &role,
                    tpl,
                    task.permission_level,
                    &quotas,
                    &settings,
                    doctor.as_ref(),
                    now_ms,
                );
                resolved_triple = target.triple;
                active_channel_id = self.redactor.redact_cow(&target.channel_id).into_owned();
                resolved_permission = target.permission_level;
            }
        }
        if is_forced_readonly_role(&role) {
            resolved_permission = PermissionLevel::ReadOnly;
        }

        if mentions.len() > MAX_MENTIONS_PER_TURN || asset_hashes.len() > MAX_ASSETS_PER_TURN {
            return Err(AppError::from_code(
                ErrorCode::MentionLimitExceeded,
                Some(self.host_id.clone()),
                Some(resolved_triple.harness),
            ));
        }

        // Expand budgeted `@file`/`@dir` context & resolve dual-track image attachments (`FD-2` §2.2–§2.3)
        let expanded_mentions = expand_context_mentions(
            &resolved_worktree,
            &mentions,
            &self.redactor,
            Some(&self.host_id),
            Some(resolved_triple.harness),
        )?;
        let (mut image_attachments, image_notes_block) = TaskAssetStore::resolve_turn_attachments(
            self.store.as_ref(),
            &task_id,
            &resolved_worktree,
            &asset_hashes,
            Some(&self.host_id),
            Some(resolved_triple.harness),
        )
        .await?;

        // S-27 (`GAS-03`): automatically inject all `state == Adopted` design mockups via dual-track
        // ACP `ContentBlock::Image` + `.agents/task/assets/<blake3>.<ext>` relative paths.
        let (adopted_attachments, adopted_hashes, adopted_notes_block) =
            load_adopted_design_attachments(
                self.store.as_ref(),
                &task_id,
                &resolved_worktree,
                Some(&self.host_id),
            )
            .await;
        let mut combined_asset_hashes = asset_hashes.clone();
        for (att, hash) in adopted_attachments.into_iter().zip(adopted_hashes.into_iter()) {
            if !combined_asset_hashes.contains(&hash) {
                combined_asset_hashes.push(hash);
                image_attachments.push(att);
            }
        }

        let mut context_sections = Vec::new();
        let mut pending_handoff_consume_sid: Option<String> = None;
        if let Some(ref sess) = stored_session
            && sess.external_thread_id.is_none()
        {
            let lineage = SessionLineageEnvelope::from_json_str(&sess.lineage_bridge_json);
            if !lineage.handoff_consumed
                && let Some(ref artifact_rel) = lineage.handoff_artifact_path
                && let Ok(verbatim_md) = read_task_artifact_markdown(
                    &resolved_worktree,
                    artifact_rel,
                    &self.redactor,
                    Some(&self.host_id),
                )
            {
                context_sections.push(build_handoff_turn_context(
                    artifact_rel,
                    &verbatim_md,
                    &lineage,
                ));
                pending_handoff_consume_sid = Some(sess.session_id.clone());
            }
        }
        let redacted_missing_mentions = expanded_mentions.missing_paths;
        if !expanded_mentions.context_block.is_empty() {
            context_sections.push(expanded_mentions.context_block);
        }
        if !image_notes_block.is_empty() {
            context_sections.push(image_notes_block);
        }
        if !adopted_notes_block.is_empty() {
            context_sections.push(adopted_notes_block);
        }
        let expanded_context = if context_sections.is_empty() {
            None
        } else {
            Some(context_sections.join("\n\n"))
        };

        let mut redacted_mentions = mentions.clone();
        for m in &mut redacted_mentions {
            redact_in_place(&mut m.rel_path, &self.redactor);
        }
        let mut redacted_asset_hashes = combined_asset_hashes;
        for h in &mut redacted_asset_hashes {
            redact_in_place(h, &self.redactor);
        }

        // Atomically check stale causality (`FD-6` §6.2 & `S-16` §4.2) while holding `write_lease`,
        // prevent concurrent active-turn clobbering, and reserve the active turn slot.
        let reservation = {
            let mut guard = self.tasks.lock().await;
            let entry = guard.entry(task_id.clone()).or_default();
            if let Some(ref task) = task_detail {
                entry.last_turn_seq = entry.last_turn_seq.max(task.last_turn_seq);
            }
            if entry.session_id.is_none()
                && let Some(ref sess) = stored_session
            {
                entry.session_id = Some(sess.session_id.clone());
            }
            if entry.external_thread_id.is_none()
                && let Some(ref sess) = stored_session
            {
                entry.external_thread_id = sess.external_thread_id.clone();
            }
            let current_seq = entry.last_turn_seq;
            let is_stale = expected_last_turn_seq
                .map(|expected| expected < current_seq)
                .unwrap_or(false);
            if is_stale {
                Err((true, current_seq))
            } else if entry.active.is_some() || (!from_resume && entry.resuming_suspended) {
                Err((false, current_seq))
            } else {
                let next_turn_seq = current_seq + 1;
                let (session_id, ext_thread) = if role == RoleSlot::Implementer {
                    let sid = entry
                        .session_id
                        .get_or_insert_with(|| format!("sess-{task_id}-implementer"))
                        .clone();
                    (sid, entry.external_thread_id.clone())
                } else {
                    let role_slug = format_role_slot_str(&role);
                    let sid = stored_session
                        .as_ref()
                        .map(|s| s.session_id.clone())
                        .unwrap_or_else(|| format!("sess-{task_id}-{role_slug}"));
                    let ext = stored_session
                        .as_ref()
                        .and_then(|s| s.external_thread_id.clone());
                    (sid, ext)
                };
                entry.active = Some(ActiveTurnHandle {
                    turn_seq: next_turn_seq,
                    steer_slot: Arc::clone(&steer_slot),
                    cancel: cancel.clone(),
                });
                Ok((next_turn_seq, session_id, ext_thread))
            }
        };

        let (next_turn_seq, session_id, external_thread_id) = match reservation {
            Ok(tuple) => tuple,
            Err((true, _)) => {
                let outcome = self
                    .store
                    .commit_idempotent(
                        cmd_id,
                        client_pubkey,
                        HostMutation::AppendEvent {
                            project_id: project_id.clone(),
                            task_id: Some(task_id.clone()),
                            session_id: None,
                            ts_ms: now_ms,
                            event: DomainEvent::OfflineCommandSkipped {
                                client_cmd_id: cmd_id,
                                reason: OfflineSkipReason::TurnSeqStale,
                                restored_draft: Some(redacted_prompt),
                            },
                        },
                    )
                    .await
                    .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;

                return match outcome {
                    CommitOutcome::Applied { envelope } => {
                        let event_seq = envelope.event_seq;
                        let _ = self.broadcast_tx.send(*envelope);
                        Ok(StreamCommandOutcome::SkippedStale {
                            event_seq,
                            reason: OfflineSkipReason::TurnSeqStale,
                        })
                    }
                    CommitOutcome::Duplicate { result_seq } => {
                        Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
                    }
                };
            }
            Err((false, _)) => {
                let mut err = AppError::from_code(
                    ErrorCode::TurnExecutionFailed,
                    Some(self.host_id.clone()),
                    Some(resolved_triple.harness),
                );
                err.summary = "当前任务仍在执行中，请使用插入引导或先中断当前轮次".to_owned();
                return Err(err);
            }
        };

        let triple = resolved_triple;
        // Capture zero-pollution private Git tree snapshot BEFORE turn mutates worktree (`FD-4` §4.1).
        let pre_checkpoint: Option<StoredTurnCheckpointRecord> = if task_detail.is_some()
            && resolve_git_dir(&self.git_bin, &resolved_worktree)
                .await
                .is_some()
        {
            match capture_pre_turn_tree(
                &self.git_bin,
                &resolved_worktree,
                &task_id,
                next_turn_seq,
                Some(&self.host_id),
            )
            .await
            {
                Ok(captured) => {
                    let rec = StoredTurnCheckpointRecord {
                        task_id: task_id.clone(),
                        turn_seq: next_turn_seq,
                        pre_tree_oid: captured.pre_tree_oid,
                        post_tree_oid: None,
                        post_files_blake3: std::collections::BTreeMap::new(),
                        oversized_untracked: captured.oversized_untracked,
                        user_prompt: redacted_prompt.clone(),
                        mentions: redacted_mentions.clone(),
                        asset_hashes: redacted_asset_hashes.clone(),
                        created_at_ms: now_ms,
                    };
                    let _ = self.store.upsert_turn_checkpoint(rec.clone()).await;
                    Some(rec)
                }
                Err(_) => None,
            }
        } else {
            None
        };

        let commit_res = self
            .store
            .commit_idempotent(
                cmd_id,
                client_pubkey,
                HostMutation::AppendEvent {
                    project_id: project_id.clone(),
                    task_id: Some(task_id.clone()),
                    session_id: Some(session_id.clone()),
                    ts_ms: now_ms,
                    event: DomainEvent::TurnStarted {
                        turn_seq: next_turn_seq,
                        role: role.clone(),
                        triple: triple.clone(),
                        prompt: redacted_prompt.clone(),
                        mentions: redacted_mentions,
                        asset_hashes: redacted_asset_hashes.clone(),
                        missing_mentions: redacted_missing_mentions,
                    },
                },
            )
            .await;

        let commit = match commit_res {
            Ok(outcome) => outcome,
            Err(db_err) => {
                // Roll back active reservation on WAL write error
                let mut guard = self.tasks.lock().await;
                if let Some(entry) = guard.get_mut(&task_id)
                    && entry.active.as_ref().map(|h| h.turn_seq) == Some(next_turn_seq)
                {
                    entry.active = None;
                }
                return Err(db_err.to_app_error(Some(self.host_id.clone())));
            }
        };

        let started_envelope = match commit {
            CommitOutcome::Duplicate { result_seq } => {
                let mut guard = self.tasks.lock().await;
                if let Some(entry) = guard.get_mut(&task_id)
                    && entry.active.as_ref().map(|h| h.turn_seq) == Some(next_turn_seq)
                {
                    entry.active = None;
                }
                return Ok(StreamCommandOutcome::DuplicateIgnored { result_seq });
            }
            CommitOutcome::Applied { envelope } => *envelope,
        };
        let started_seq = started_envelope.event_seq;

        {
            let mut guard = self.tasks.lock().await;
            if let Some(entry) = guard.get_mut(&task_id) {
                entry.last_turn_seq = next_turn_seq;
                // Atomically consume any prior suspended turn BEFORE `tokio::spawn` so a fast-failing
                // resumed turn can never have its freshly persisted `suspended_turn` clobbered.
                entry.suspended_turn = None;
            }
        }

        // Persist active session anchor into existing `sessions` table (zero schema migration)
        let _ = self
            .store
            .upsert_session(StoredSessionRecord {
                session_id: session_id.clone(),
                task_id: task_id.clone(),
                role_slot: role.clone(),
                session_kind: "managed".to_owned(),
                triple: triple.clone(),
                channel_id: active_channel_id.clone(),
                permission_level: resolved_permission,
                external_thread_id: external_thread_id.clone(),
                context_usage_pct: 0.0,
                lineage_bridge_json: stored_session
                    .as_ref()
                    .map(|s| s.lineage_bridge_json.clone())
                    .unwrap_or_else(|| "{}".to_owned()),
                switched_from_id: stored_session.as_ref().and_then(|s| s.switched_from_id.clone()),
                switched_to_id: stored_session.as_ref().and_then(|s| s.switched_to_id.clone()),
                status: "active".to_owned(),
                updated_at_ms: now_ms,
            })
            .await;

        let is_team_managed = orch_state.as_ref().and_then(|o| o.template.as_ref()).is_some();
        if is_team_managed {
            let role_key = format_role_slot_str(&role);
            {
                let mut rt_map = self.team_runtime.lock().await;
                let rt = rt_map.entry(task_id.clone()).or_default();
                *rt.active_role_counts.entry(role_key).or_insert(0) += 1;
                if role == RoleSlot::Orchestrator {
                    rt.orchestrator_running = true;
                }
            }
            self.publish_role_runtime_snapshot(
                &task_id,
                Some(session_id.clone()),
                &role,
                triple.clone(),
                resolved_permission,
                None,
                now_ms,
            )
            .await;
        }

        let _ = self.broadcast_tx.send(started_envelope);

        let mcp_stdio = self
            .ensure_task_mcp_stdio_config(
                &task_id,
                role.clone(),
                resolved_worktree.clone(),
                Some(session_id.clone()),
            )
            .await;

        let approval_handler: Option<Arc<dyn TurnApprovalHandler>> = if is_forced_readonly_role(&role) {
            Some(Arc::new(ReadOnlyEnforcingApprovalHandler::new(
                role.clone(),
                Some(Arc::clone(&self.approvals) as Arc<dyn TurnApprovalHandler>),
            )))
        } else {
            Some(Arc::clone(&self.approvals) as Arc<dyn TurnApprovalHandler>)
        };

        // System 1 Turn-1 memory preamble (`S-38` / `FD-8 §8.3`): injected ONLY into TurnSpec's
        // system context on fresh underlying sessions (Turn 1, after `/new`, or after `/handoff`),
        // keeping `DomainEvent::TurnStarted.prompt` and `TurnSpec.prompt` strictly redacted & pure.
        let is_fresh_underlying_session = next_turn_seq == 1 || external_thread_id.is_none();
        let effective_expanded_context = if is_fresh_underlying_session {
            let mem_items = self
                .store
                .list_learning_items(None, project_id.as_deref())
                .await
                .unwrap_or_default();
            let active_paths: Vec<String> = mentions.iter().map(|m| m.rel_path.clone()).collect();
            let prompt_lower = prompt.to_ascii_lowercase();
            let mentions_deploy = prompt_lower.contains("deploy")
                || prompt_lower.contains("publish")
                || prompt.contains("部署")
                || prompt.contains("发版")
                || prompt.contains("上线");
            let worktree_dirty = if mentions_deploy {
                tokio::process::Command::new(&self.git_bin)
                    .args(["status", "--porcelain"])
                    .current_dir(&resolved_worktree)
                    .output()
                    .await
                    .ok()
                    .is_some_and(|out| out.status.success() && !out.stdout.is_empty())
            } else {
                false
            };
            let is_cold_start_module =
                next_turn_seq == 1 && task_detail.as_ref().is_none_or(|t| t.last_turn_seq == 0);
            let bundle = crate::memory_kernel::assemble_turn1_memory_preamble(
                &mem_items,
                project_id.as_deref(),
                &active_paths,
                &prompt,
                worktree_dirty,
                is_cold_start_module,
                self.redactor.as_ref(),
            );
            if bundle.preamble_text.is_empty() {
                expanded_context
            } else {
                match expanded_context {
                    Some(existing) if !existing.is_empty() => {
                        Some(format!("{}\n\n{existing}", bundle.preamble_text))
                    }
                    _ => Some(bundle.preamble_text),
                }
            }
        } else {
            expanded_context
        };

        let spec = TurnSpec {
            host_id: self.host_id.clone(),
            task_id: task_id.clone(),
            session_id: session_id.clone(),
            turn_seq: next_turn_seq,
            role,
            triple: triple.clone(),
            channel_id: active_channel_id.clone(),
            permission_level: resolved_permission,
            worktree_path: resolved_worktree,
            prompt: redacted_prompt,
            mentions,
            asset_hashes: redacted_asset_hashes,
            expanded_context: effective_expanded_context,
            image_attachments,
            external_thread_id,
            project_safe_commands,
            session_trust_rules,
            approval_handler,
            mcp_stdio,
        };

        let store = Arc::clone(&self.store);
        let adapter = Arc::clone(&self.adapter);
        let redactor = Arc::clone(&self.redactor);
        let tasks = Arc::clone(&self.tasks);
        let broadcast_tx = self.broadcast_tx.clone();
        let host_id = self.host_id.clone();
        let git_bin = self.git_bin.clone();
        let ckpt_worktree = spec.worktree_path.clone();
        let max_transient_retries = self.max_transient_retries;
        let transient_retry_base_delay = self.transient_retry_base_delay;
        let pump_for_switchback = self.clone();

        tokio::spawn(async move {
            let write_lease_guard = write_lease;
            let mut initial_steer_rx = Some(first_steer_rx);
            let steer_slot_for_loop = Arc::clone(&steer_slot);
            let mut ts_cursor = now_ms + 1;
            let mut attempt_spec = spec.clone();
            let mut retry_attempt = 0u32;

            let adapter_result = loop {
                let (event_tx, mut event_rx) = mpsc::channel::<DomainEvent>(128);
                let attempt_steer_rx = if let Some(rx) = initial_steer_rx.take() {
                    rx
                } else {
                    let (next_tx, next_rx) = mpsc::channel::<MidTurnSteerSignal>(32);
                    if let Ok(mut slot) = steer_slot_for_loop.lock() {
                        for buffered_sig in slot.buffered.drain(..) {
                            let _ = next_tx.try_send(buffered_sig);
                        }
                        slot.live_tx = Some(next_tx);
                    }
                    next_rx
                };
                let adapter_task = tokio::spawn({
                    let adapter = Arc::clone(&adapter);
                    let cancel = cancel.clone();
                    let spec_clone = attempt_spec.clone();
                    async move {
                        adapter
                            .run_turn(spec_clone, event_tx, attempt_steer_rx, cancel)
                            .await
                    }
                });

                let mut mutated_during_attempt = false;
                while let Some(mut domain_event) = event_rx.recv().await {
                    if matches!(
                        domain_event,
                        DomainEvent::FileEdited { .. }
                            | DomainEvent::ToolCallStarted {
                                category: cc_protocol::ToolCategory::FileEdit
                                    | cc_protocol::ToolCategory::ShellExec,
                                ..
                            }
                    ) {
                        mutated_during_attempt = true;
                    }
                    redact_stream_event(&mut domain_event, &redactor);
                    let quota_for_switchback = match &domain_event {
                        DomainEvent::QuotaUpdated {
                            harness,
                            channel_id,
                            usage_pct,
                            health,
                            resets_at_ms,
                        } => Some((
                            *harness,
                            channel_id.clone(),
                            *usage_pct,
                            *health,
                            *resets_at_ms,
                        )),
                        _ => None,
                    };
                    ts_cursor += 1;
                    if let Ok(committed) = store
                        .append_system_events(vec![NewHostEvent {
                            project_id: project_id.clone(),
                            task_id: Some(task_id.clone()),
                            session_id: Some(session_id.clone()),
                            ts_ms: ts_cursor,
                            causality_cmd_id: Some(cmd_id),
                            event: domain_event,
                        }])
                        .await
                    {
                        for env in committed {
                            let _ = broadcast_tx.send(env);
                        }
                    }
                    if let Some((q_harness, q_channel, q_pct, q_health, q_reset)) =
                        quota_for_switchback
                    {
                        let _ = pump_for_switchback
                            .evaluate_quota_event_for_switchback(
                                q_harness,
                                &q_channel,
                                q_pct,
                                q_health,
                                q_reset,
                                ts_cursor,
                            )
                            .await;
                    }
                }

                let outcome = adapter_task.await;
                let should_retry_transient = match &outcome {
                    Ok(Ok(TurnOutcome::Failed {
                        category: cc_protocol::TurnErrorCategory::TransientNetwork,
                        retryable: true,
                        external_thread_id,
                        ..
                    })) if !mutated_during_attempt
                        && retry_attempt < max_transient_retries
                        && !cancel.is_cancelled() =>
                    {
                        if let Some(ext) = external_thread_id {
                            attempt_spec.external_thread_id = Some(ext.clone());
                        }
                        true
                    }
                    _ => false,
                };

                if !should_retry_transient {
                    if let Ok(mut slot) = steer_slot_for_loop.lock() {
                        slot.closed = true;
                        slot.live_tx = None;
                        slot.buffered.clear();
                    }
                    break outcome;
                }

                if let Ok(mut slot) = steer_slot_for_loop.lock() {
                    slot.live_tx = None;
                }

                retry_attempt += 1;
                let backoff_factor = 1u32 << (retry_attempt - 1).min(4);
                let backoff_delay = transient_retry_base_delay.saturating_mul(backoff_factor);
                ts_cursor += 1;
                if let Ok(committed) = store
                    .append_system_events(vec![NewHostEvent {
                        project_id: project_id.clone(),
                        task_id: Some(task_id.clone()),
                        session_id: Some(session_id.clone()),
                        ts_ms: ts_cursor,
                        causality_cmd_id: Some(cmd_id),
                        event: DomainEvent::TaskStatusChanged {
                            status: TaskStatus::Running,
                            reason: Some(format!(
                                "网络瞬时波动，正在原位退避重试（第 {retry_attempt}/{max_transient_retries} 次）…"
                            )),
                        },
                    }])
                    .await
                {
                    for env in committed {
                        let _ = broadcast_tx.send(env);
                    }
                }

                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => {
                        if let Ok(mut slot) = steer_slot_for_loop.lock() {
                            slot.closed = true;
                            slot.live_tx = None;
                            slot.buffered.clear();
                        }
                        break Ok(Ok(TurnOutcome::Interrupted { duration_ms: 0 }));
                    }
                    _ = tokio::time::sleep(backoff_delay) => {}
                }
            };

            let mut next_ext_thread: Option<String> = None;
            let mut final_context_pct = 0.0f32;
            let mut final_session_status = "idle";
            let mut should_suspend_turn = false;
            let mut clear_suspended_turn = false;
            let mut turn_completed_normally = false;

            let terminal_event_opt: Option<DomainEvent> = match adapter_result {
                Ok(Ok(TurnOutcome::Completed {
                    token_in,
                    token_out,
                    context_usage_pct,
                    duration_ms,
                    external_thread_id,
                })) => {
                    next_ext_thread = external_thread_id;
                    final_context_pct = context_usage_pct;
                    clear_suspended_turn = true;
                    turn_completed_normally = true;
                    Some(DomainEvent::TurnCompleted {
                        turn_seq: next_turn_seq,
                        token_in,
                        token_out,
                        context_usage_pct,
                        duration_ms,
                    })
                }
                Ok(Ok(TurnOutcome::Interrupted { duration_ms })) => {
                    clear_suspended_turn = true;
                    Some(DomainEvent::TurnCompleted {
                        turn_seq: next_turn_seq,
                        token_in: 0,
                        token_out: 0,
                        context_usage_pct: 0.0,
                        duration_ms,
                    })
                }
                Ok(Ok(TurnOutcome::Hibernated {
                    external_thread_id, ..
                })) => {
                    next_ext_thread = external_thread_id;
                    final_session_status = "hibernated";
                    // CLI subprocess has been cleanly reaped by `ProcessTreeGuard`; release active slot
                    // without completing the turn so delayed approval wakeup can `--resume` seamlessly.
                    None
                }
                Ok(Ok(TurnOutcome::Failed {
                    category,
                    error,
                    retryable,
                    external_thread_id,
                })) => {
                    if external_thread_id.is_some() {
                        next_ext_thread = external_thread_id;
                    }
                    if matches!(
                        category,
                        cc_protocol::TurnErrorCategory::AuthExpired
                            | cc_protocol::TurnErrorCategory::BootTimeout
                            | cc_protocol::TurnErrorCategory::RateLimitExhausted
                    ) {
                        final_session_status = "paused_standby";
                        should_suspend_turn = true;
                    } else {
                        final_session_status = "failed";
                    }
                    Some(DomainEvent::TurnFailed {
                        turn_seq: next_turn_seq,
                        category,
                        error,
                        retryable,
                    })
                }
                Ok(Err(adapter_err)) => {
                    final_session_status = "failed";
                    Some(DomainEvent::TurnFailed {
                        turn_seq: next_turn_seq,
                        category: cc_protocol::TurnErrorCategory::ProcessCrashed,
                        error: adapter_err
                            .to_app_error(Some(host_id.clone()), Some(triple.harness)),
                        retryable: true,
                    })
                }
                Err(_) => {
                    final_session_status = "failed";
                    Some(DomainEvent::TurnFailed {
                        turn_seq: next_turn_seq,
                        category: cc_protocol::TurnErrorCategory::ProcessCrashed,
                        error: AppError::from_code(
                            ErrorCode::TurnExecutionFailed,
                            Some(host_id.clone()),
                            Some(triple.harness),
                        ),
                        retryable: true,
                    })
                }
            };

            // Finalize post-turn private Git tree snapshot & prune sliding 10-turn window (`FD-4` §4.1)
            // BEFORE clearing `state.active` so an immediate follow-up `RollbackTurn` sees `post_files_blake3`.
            if let Some(mut ckpt) = pre_checkpoint
                && let Ok(post) = capture_post_turn_tree(
                    &git_bin,
                    &ckpt_worktree,
                    &task_id,
                    next_turn_seq,
                    &ckpt.pre_tree_oid,
                    Some(&host_id),
                )
                .await
            {
                ckpt.post_tree_oid = Some(post.post_tree_oid);
                ckpt.post_files_blake3 = post.post_files_blake3;
                for big in post.oversized_untracked {
                    if !ckpt.oversized_untracked.contains(&big) {
                        ckpt.oversized_untracked.push(big);
                    }
                }
                let _ = store.upsert_turn_checkpoint(ckpt).await;
                if let Ok(pruned_seqs) = store
                    .prune_turn_checkpoints_keep_latest(&task_id, MAX_CHECKPOINT_WINDOW)
                    .await
                {
                    prune_checkpoint_refs(&git_bin, &ckpt_worktree, &task_id, &pruned_seqs).await;
                }
            }

            // Persist returned `external_thread_id` & `context_usage_pct` BEFORE clearing active
            // and broadcasting `TurnCompleted` so immediate follow-up turns or hibernated wakeups inherit `--resume`.
            let persisted_ext_thread = {
                let mut guard = tasks.lock().await;
                if let Some(state) = guard.get_mut(&task_id) {
                    if spec.role == RoleSlot::Implementer
                        && let Some(ext) = next_ext_thread.take()
                    {
                        state.external_thread_id = Some(ext);
                    }
                    if should_suspend_turn {
                        state.suspended_turn = Some(SuspendedTurnState {
                            prompt: spec.prompt.clone(),
                            mentions: spec.mentions.clone(),
                            asset_hashes: spec.asset_hashes.clone(),
                        });
                    } else if clear_suspended_turn {
                        state.suspended_turn = None;
                    }
                    if state
                        .active
                        .as_ref()
                        .map(|h| h.turn_seq == next_turn_seq)
                        .unwrap_or(false)
                    {
                        state.active = None;
                    }
                    if spec.role == RoleSlot::Implementer {
                        state.external_thread_id.clone()
                    } else {
                        next_ext_thread.or_else(|| spec.external_thread_id.clone())
                    }
                } else {
                    next_ext_thread.or_else(|| spec.external_thread_id.clone())
                }
            };

            ts_cursor += 1;
            let _ = store
                .upsert_session(StoredSessionRecord {
                    session_id: session_id.clone(),
                    task_id: task_id.clone(),
                    role_slot: spec.role.clone(),
                    session_kind: "managed".to_owned(),
                    triple: triple.clone(),
                    channel_id: active_channel_id.clone(),
                    permission_level: resolved_permission,
                    external_thread_id: persisted_ext_thread,
                    context_usage_pct: final_context_pct,
                    lineage_bridge_json: "{}".to_owned(),
                    switched_from_id: None,
                    switched_to_id: None,
                    status: final_session_status.to_owned(),
                    updated_at_ms: ts_cursor,
                })
                .await;

            // Mark first-turn handoff context consumed atomically via in-transaction JSON field
            // patch (`mark_session_handoff_consumed`) so concurrent lock-free `CancelSafeSwitchback`
            // or `pending_safe_point` promotions can NEVER be clobbered or resurrected!
            if clear_suspended_turn
                && let Some(consume_sid) = pending_handoff_consume_sid
            {
                let _ = store
                    .mark_session_handoff_consumed(&consume_sid, ts_cursor)
                    .await;
            }

            if let Some(mut terminal_event) = terminal_event_opt {
                // Unconditionally scrub all terminal outbound fields before WAL persistence & broadcast (`CS-10`)
                redact_stream_event(&mut terminal_event, &redactor);
                if let Ok(committed) = store
                    .append_system_events(vec![NewHostEvent {
                        project_id,
                        task_id: Some(task_id.clone()),
                        session_id: Some(session_id.clone()),
                        ts_ms: ts_cursor,
                        causality_cmd_id: Some(cmd_id),
                        event: terminal_event,
                    }])
                    .await
                {
                    for env in committed {
                        let _ = broadcast_tx.send(env);
                    }
                }
            }

            // Release worktree lease BEFORE updating idle role state or running safe-point switchback
            // so follow-up writers never deadlock.
            drop(write_lease_guard);

            if is_team_managed {
                let role_key = format_role_slot_str(&spec.role);
                let mut should_drain_orch_wakeup = false;
                let mut supervisor_event_reason: Option<String> = None;
                {
                    let mut rt_map = pump_for_switchback.team_runtime.lock().await;
                    if let Some(rt) = rt_map.get_mut(&task_id) {
                        if let Some(cnt) = rt.active_role_counts.get_mut(&role_key) {
                            *cnt = cnt.saturating_sub(1);
                        }
                        if spec.role == RoleSlot::Orchestrator {
                            if rt.pending_orchestrator_notifications.is_empty() {
                                rt.orchestrator_running = false;
                            } else {
                                should_drain_orch_wakeup = true;
                            }
                        }
                        if final_session_status == "hibernated" {
                            supervisor_event_reason = Some(
                                "检测到审批挂起超温休眠（ApprovalHibernated），触发只读监督巡检"
                                    .to_owned(),
                            );
                        } else if final_session_status == "failed" {
                            rt.supervisor_consecutive_turn_failures =
                                rt.supervisor_consecutive_turn_failures.saturating_add(1);
                            if rt.supervisor_consecutive_turn_failures >= 2 {
                                supervisor_event_reason = Some(format!(
                                    "检测到连续 {} 轮执行失败（TurnFailed），触发只读监督巡检",
                                    rt.supervisor_consecutive_turn_failures
                                ));
                            }
                        } else if turn_completed_normally {
                            rt.supervisor_consecutive_turn_failures = 0;
                        }
                    }
                }
                pump_for_switchback
                    .publish_role_runtime_snapshot(
                        &task_id,
                        Some(session_id.clone()),
                        &spec.role,
                        triple.clone(),
                        resolved_permission,
                        Some(final_context_pct),
                        ts_cursor + 1,
                    )
                    .await;
                if should_drain_orch_wakeup {
                    pump_for_switchback
                        .spawn_orchestrator_wakeup_loop(task_id.clone(), ts_cursor + 2);
                }
                if let Some(sup_reason) = supervisor_event_reason {
                    pump_for_switchback
                        .enqueue_supervisor_wakeup(
                            &task_id,
                            SupervisorTrigger::Event,
                            sup_reason,
                            ts_cursor + 2,
                        )
                        .await;
                }
            }

            if final_session_status != "hibernated" {
                let _ = pump_for_switchback
                    .maybe_execute_pending_safe_switchback(&task_id, ts_cursor + 1)
                    .await;
                if turn_completed_normally {
                    let _ = pump_for_switchback
                        .settle_goal_after_turn(&task_id, final_context_pct, ts_cursor + 2)
                        .await;
                }
            }
            let _ = pump_for_switchback
                .drain_queued_cron_turns(ts_cursor + 3)
                .await;
        });

        Ok(StreamCommandOutcome::TurnStarted {
            turn_seq: next_turn_seq,
            event_seq: started_seq,
        })
    }

    async fn handle_rollback_turn(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: String,
        target_turn_seq: u32,
        strategy: RollbackStrategy,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        if let Some(result_seq) = self
            .store
            .find_dedup_seq(cmd_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            return Ok(StreamCommandOutcome::DuplicateIgnored { result_seq });
        }

        // Guard: reject rollback while any turn is actively running (`S-16` §二 row 7 & §4.2).
        {
            let guard = self.tasks.lock().await;
            if guard.get(&task_id).and_then(|s| s.active.as_ref()).is_some() {
                return Err(AppError::from_code(
                    ErrorCode::TurnExecutionFailed,
                    Some(self.host_id.clone()),
                    None,
                )
                .with_summary("任务正在执行中，请先中断后再回滚或交付"));
            }
        }

        let _write_lease = self.leases.acquire_exclusive_writer(&task_id).await;

        // Re-check active turn after acquiring lease to prevent race with concurrent `SendTurn` (`S-16` §4.2).
        {
            let guard = self.tasks.lock().await;
            if guard.get(&task_id).and_then(|s| s.active.as_ref()).is_some() {
                return Err(AppError::from_code(
                    ErrorCode::TurnExecutionFailed,
                    Some(self.host_id.clone()),
                    None,
                )
                .with_summary("任务正在执行中，请先中断后再回滚或交付"));
            }
        }

        let Some(task) = self
            .store
            .get_task(&task_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        else {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("目标任务不存在，无法执行回滚"));
        };
        if matches!(task.status, TaskStatus::Running | TaskStatus::Planning) {
            return Err(AppError::from_code(
                ErrorCode::TurnExecutionFailed,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("任务正在执行中，请先中断后再回滚或交付"));
        }
        if task.status == TaskStatus::Cancelled {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("已取消的任务无法执行回滚"));
        }

        let project = self
            .store
            .get_project(&task.project_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
        let worktree = task
            .worktree_path
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(expand_tilde_path)
            .or_else(|| {
                project
                    .as_ref()
                    .map(|p| expand_tilde_path(p.repo_path.trim()))
            })
            .ok_or_else(|| {
                AppError::from_code(
                    ErrorCode::RollbackCheckpointExpired,
                    Some(self.host_id.clone()),
                    None,
                )
            })?;

        let checkpoints = self
            .store
            .list_turn_checkpoints(&task_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;

        let summary = execute_turn_rollback(
            &self.git_bin,
            &worktree,
            &self.redactor,
            Some(&self.host_id),
            &task_id,
            target_turn_seq,
            strategy,
            &checkpoints,
        )
        .await
        .map_err(|mut err| {
            redact_app_error(&mut err, &self.redactor);
            err
        })?;

        let safe_prompt = Some(self.redactor.redact_cow(&summary.restored_prompt).into_owned());
        let mut safe_mentions = summary.restored_mentions.clone();
        for m in &mut safe_mentions {
            redact_in_place(&mut m.rel_path, &self.redactor);
        }
        let mut safe_hashes = summary.restored_asset_hashes.clone();
        for h in &mut safe_hashes {
            redact_in_place(h, &self.redactor);
        }

        // Clear CLI external thread anchor so the next rewritten turn starts fresh against restored files.
        let _ = self
            .store
            .reset_active_session(&task_id, RoleSlot::Implementer, now_ms)
            .await;

        let outcome = self
            .store
            .commit_idempotent(
                cmd_id,
                client_pubkey,
                HostMutation::RollbackTurn {
                    project_id: Some(task.project_id.clone()),
                    task_id: task_id.clone(),
                    session_id: None,
                    target_turn_seq: summary.target_turn_seq,
                    strategy: summary.strategy,
                    restored_files: summary.restored_files,
                    kept_external_files: summary.kept_external_files,
                    restored_prompt: safe_prompt.clone(),
                    restored_mentions: safe_mentions.clone(),
                    restored_asset_hashes: safe_hashes.clone(),
                    rolled_back_at_ms: now_ms,
                },
            )
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;

        match outcome {
            CommitOutcome::Duplicate { result_seq } => {
                Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
            }
            CommitOutcome::Applied { envelope } => {
                {
                    let mut guard = self.tasks.lock().await;
                    let entry = guard.entry(task_id.clone()).or_default();
                    entry.last_turn_seq =
                        entry.last_turn_seq.max(task.last_turn_seq).max(target_turn_seq) + 1;
                    entry.external_thread_id = None;
                    entry.suspended_turn = None;
                }
                let event_seq = envelope.event_seq;
                let _ = self.broadcast_tx.send(*envelope);
                Ok(StreamCommandOutcome::TurnRolledBack {
                    target_turn_seq: summary.target_turn_seq,
                    strategy: summary.strategy,
                    restored_files: summary.restored_files,
                    kept_external_files: summary.kept_external_files,
                    restored_prompt: safe_prompt,
                    restored_mentions: safe_mentions,
                    restored_asset_hashes: safe_hashes,
                    event_seq,
                })
            }
        }
    }

    async fn handle_dispose_task(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: String,
        policy: DisposalPolicy,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        if let Some(result_seq) = self
            .store
            .find_dedup_seq(cmd_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            return Ok(StreamCommandOutcome::DuplicateIgnored { result_seq });
        }

        {
            let guard = self.tasks.lock().await;
            if guard.get(&task_id).and_then(|s| s.active.as_ref()).is_some() {
                return Err(AppError::from_code(
                    ErrorCode::TurnExecutionFailed,
                    Some(self.host_id.clone()),
                    None,
                )
                .with_summary("任务正在执行中，请先中断后再回滚或交付"));
            }
        }

        let _write_lease = self.leases.acquire_exclusive_writer(&task_id).await;

        // Re-check active turn after acquiring lease to prevent race with concurrent `SendTurn` (`S-16` §4.2).
        {
            let guard = self.tasks.lock().await;
            if guard.get(&task_id).and_then(|s| s.active.as_ref()).is_some() {
                return Err(AppError::from_code(
                    ErrorCode::TurnExecutionFailed,
                    Some(self.host_id.clone()),
                    None,
                )
                .with_summary("任务正在执行中，请先中断后再回滚或交付"));
            }
        }

        let Some(task) = self
            .store
            .get_task(&task_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        else {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("目标任务不存在，无法执行交付收尾"));
        };
        if matches!(task.status, TaskStatus::Running | TaskStatus::Planning) {
            return Err(AppError::from_code(
                ErrorCode::TurnExecutionFailed,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("任务正在执行中，请先中断后再回滚或交付"));
        }
        if task.status == TaskStatus::Cancelled {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("已取消的任务无法执行交付收尾"));
        }
        let Some(project) = self
            .store
            .get_project(&task.project_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        else {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("所属项目不存在，无法执行交付收尾"));
        };

        // Stream live deploy output into `event_log` + live subscribers while `merge_push_deploy` runs (`S-16` §一.2).
        let (deploy_tx, deploy_stream_task) = if policy == DisposalPolicy::MergePushDeploy {
            let (tx, mut rx) = mpsc::channel::<DeployLogEvent>(32);
            let store_c = Arc::clone(&self.store);
            let broadcast_c = self.broadcast_tx.clone();
            let redactor_c = Arc::clone(&self.redactor);
            let proj_id = task.project_id.clone();
            let t_id = task_id.clone();
            let call_id = format!("deploy-{cmd_id}");
            let handle = tokio::spawn(async move {
                let mut ts = now_ms;
                while let Some(ev) = rx.recv().await {
                    ts += 1;
                    let mut domain = match ev {
                        DeployLogEvent::Started { command } => DomainEvent::ToolCallStarted {
                            call_id: call_id.clone(),
                            category: cc_protocol::ToolCategory::ShellExec,
                            title: "Deploy".to_owned(),
                            summary: command,
                        },
                        DeployLogEvent::Chunk { text } => DomainEvent::ToolCallOutputDelta {
                            call_id: call_id.clone(),
                            chunk: text,
                        },
                        DeployLogEvent::Finished {
                            ok,
                            exit_code,
                            duration_ms,
                        } => DomainEvent::ToolCallCompleted {
                            call_id: call_id.clone(),
                            ok,
                            duration_ms,
                            exit_code,
                            output_truncated: false,
                        },
                    };
                    redact_stream_event(&mut domain, &redactor_c);
                    if let Ok(committed) = store_c
                        .append_system_events(vec![NewHostEvent {
                            project_id: Some(proj_id.clone()),
                            task_id: Some(t_id.clone()),
                            session_id: None,
                            ts_ms: ts,
                            causality_cmd_id: Some(cmd_id),
                            event: domain,
                        }])
                        .await
                    {
                        for env in committed {
                            let _ = broadcast_c.send(env);
                        }
                    }
                }
            });
            (Some(tx), Some(handle))
        } else {
            (None, None)
        };

        let result_res = execute_task_disposal(
            &self.git_bin,
            self.gh_provider.as_ref(),
            &self.redactor,
            &self.host_id,
            &project,
            &task,
            policy,
            self.remote_url_override.as_deref(),
            deploy_tx,
        )
        .await;
        if let Some(handle) = deploy_stream_task {
            let _ = handle.await;
        }
        let mut result = result_res.map_err(|mut err| {
            redact_app_error(&mut err, &self.redactor);
            err
        })?;
        if let Some(ref mut pr) = result.pr_url {
            redact_in_place(pr, &self.redactor);
        }
        if let Some(ref mut cmp) = result.compare_url {
            redact_in_place(cmp, &self.redactor);
        }
        if let Some(ref mut deploy_out) = result.deploy_output {
            redact_in_place(deploy_out, &self.redactor);
        }
        for f in &mut result.conflict_files {
            redact_in_place(f, &self.redactor);
        }
        if let Some(ref mut err) = result.error {
            redact_app_error(err, &self.redactor);
        }

        let outcome = self
            .store
            .commit_idempotent(
                cmd_id,
                client_pubkey,
                HostMutation::CompleteTaskDisposal {
                    project_id: Some(task.project_id.clone()),
                    task_id: task_id.clone(),
                    policy: result.policy,
                    mark_completed: result.mark_completed,
                    pr_url: result.pr_url.clone(),
                    compare_url: result.compare_url.clone(),
                    conflict_files: result.conflict_files.clone(),
                    deploy_output: result.deploy_output.clone(),
                    error: result.error.clone(),
                    disposed_at_ms: now_ms,
                },
            )
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;

        let event_seq = match outcome {
            CommitOutcome::Duplicate { result_seq } => {
                return Ok(StreamCommandOutcome::DuplicateIgnored { result_seq });
            }
            CommitOutcome::Applied { envelope } => {
                let seq = envelope.event_seq;
                let _ = self.broadcast_tx.send(*envelope);
                seq
            }
        };

        if result.mark_completed {
            self.teardown_task_mcp_servers(&task_id).await;
        }

        if let Some(err) = result.error {
            return Err(err);
        }

        Ok(StreamCommandOutcome::TaskDisposed {
            policy: result.policy,
            pr_url: result.pr_url,
            compare_url: result.compare_url,
            conflict_files: result.conflict_files,
            deploy_output: result.deploy_output,
            event_seq,
        })
    }

    async fn handle_resolve_approval(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        approval_id: String,
        decision: ApprovalResolution,
        updated_input_json: Option<String>,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        let res = self
            .approvals
            .resolve_approval(
                cmd_id,
                client_pubkey,
                approval_id,
                decision,
                updated_input_json,
                None,
                now_ms,
            )
            .await?;

        match res {
            ApprovalResolveOutcome::DuplicateIgnored { result_seq } => {
                Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
            }
            ApprovalResolveOutcome::Resolved {
                approval_id,
                task_id,
                decision,
                event_seq,
                woke_hibernated,
                tool_name,
                effective_input_json,
                reject_note,
            } => {
                if woke_hibernated {
                    // Wait briefly if the hibernated turn task is finishing releasing `entry.active`
                    for _ in 0..40 {
                        if !self.is_task_running(&task_id).await {
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                    let wakeup_prompt = build_hibernated_wakeup_prompt_with_note(
                        decision,
                        &tool_name,
                        &effective_input_json,
                        reject_note.as_deref(),
                    );
                    let wakeup_cmd_id = Uuid::now_v7();
                    if let Err(wakeup_err) = self
                        .handle_send_turn(
                            wakeup_cmd_id,
                            client_pubkey,
                            task_id.clone(),
                            wakeup_prompt,
                            Vec::new(),
                            Vec::new(),
                            None,
                            now_ms + 1,
                        )
                        .await
                    {
                        let project_id = self
                            .store
                            .get_task(&task_id)
                            .await
                            .ok()
                            .flatten()
                            .map(|t| t.project_id);
                        if let Ok(committed) = self
                            .store
                            .append_system_events(vec![NewHostEvent {
                                project_id,
                                task_id: Some(task_id),
                                session_id: None,
                                causality_cmd_id: Some(wakeup_cmd_id),
                                ts_ms: now_ms + 2,
                                event: DomainEvent::TurnFailed {
                                    turn_seq: 0,
                                    category: cc_protocol::TurnErrorCategory::ProcessCrashed,
                                    error: wakeup_err.clone(),
                                    retryable: true,
                                },
                            }])
                            .await
                        {
                            for env in committed {
                                let _ = self.broadcast_tx.send(env);
                            }
                        }
                        return Err(wakeup_err);
                    }
                } else {
                    let _ = self
                        .maybe_execute_pending_safe_switchback(&task_id, now_ms + 1)
                        .await;
                    let deferred_pct = {
                        let mut guard = self.tasks.lock().await;
                        guard
                            .get_mut(&task_id)
                            .and_then(|s| s.deferred_goal_settlement_context_pct.take())
                    };
                    if let Some(pct) = deferred_pct {
                        let _ = self
                            .settle_goal_after_turn(&task_id, pct, now_ms + 2)
                            .await;
                    }
                }
                Ok(StreamCommandOutcome::ApprovalResolved {
                    approval_id,
                    event_seq,
                    woke_hibernated,
                })
            }
        }
    }

    async fn handle_revoke_session_trust(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: String,
        rule_id: Option<String>,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        match self
            .approvals
            .revoke_session_trust(cmd_id, client_pubkey, task_id, rule_id, now_ms)
            .await?
        {
            Ok(event_seq) => Ok(StreamCommandOutcome::SessionTrustRevoked { event_seq }),
            Err(result_seq) => Ok(StreamCommandOutcome::DuplicateIgnored { result_seq }),
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn handle_add_diff_comment(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: String,
        rel_path: String,
        line_no: u32,
        side: DiffSide,
        body: String,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        let trimmed_body = body.trim();
        if trimmed_body.is_empty() {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                None,
            ));
        }
        let safe_rel_path = validate_safe_worktree_rel_path(&rel_path).map_err(|_| {
            AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                None,
            )
        })?;
        let redacted_path = self.redactor.redact_cow(&safe_rel_path).into_owned();
        let redacted_body = self.redactor.redact_cow(trimmed_body).into_owned();
        let comment_id = self.redactor.redact_cow(&format!("cmt-{cmd_id}")).into_owned();
        let redacted_task_id = self.redactor.redact_cow(&task_id).into_owned();
        let project_id = self
            .store
            .get_task(&task_id)
            .await
            .ok()
            .flatten()
            .map(|t| t.project_id);

        let commit = self
            .store
            .commit_idempotent(
                cmd_id,
                client_pubkey,
                HostMutation::AddDiffComment {
                    project_id,
                    comment: DiffCommentItem {
                        comment_id: comment_id.clone(),
                        task_id: redacted_task_id,
                        rel_path: redacted_path,
                        line_no: line_no.max(1),
                        side,
                        body: redacted_body,
                        status: "draft".to_owned(),
                        created_at_ms: now_ms,
                    },
                },
            )
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;

        match commit {
            CommitOutcome::Applied { envelope } => {
                let seq = envelope.event_seq;
                let _ = self.broadcast_tx.send(*envelope);
                Ok(StreamCommandOutcome::DiffCommentUpdated {
                    comment_id: Some(comment_id),
                    event_seq: seq,
                })
            }
            CommitOutcome::Duplicate { result_seq } => {
                Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
            }
        }
    }

    async fn handle_update_diff_comment(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: String,
        comment_id: String,
        body: String,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        let trimmed_body = body.trim();
        if trimmed_body.is_empty() {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                None,
            ));
        }
        let redacted_body = self.redactor.redact_cow(trimmed_body).into_owned();
        let redacted_comment_id = self.redactor.redact_cow(&comment_id).into_owned();
        let project_id = self
            .store
            .get_task(&task_id)
            .await
            .ok()
            .flatten()
            .map(|t| t.project_id);
        let commit = self
            .store
            .commit_idempotent(
                cmd_id,
                client_pubkey,
                HostMutation::UpdateDiffComment {
                    project_id,
                    task_id,
                    comment_id,
                    body: redacted_body,
                    updated_at_ms: now_ms,
                },
            )
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;

        match commit {
            CommitOutcome::Applied { envelope } => {
                let seq = envelope.event_seq;
                let _ = self.broadcast_tx.send(*envelope);
                Ok(StreamCommandOutcome::DiffCommentUpdated {
                    comment_id: Some(redacted_comment_id),
                    event_seq: seq,
                })
            }
            CommitOutcome::Duplicate { result_seq } => {
                Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
            }
        }
    }

    async fn handle_delete_diff_comment(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: String,
        comment_id: String,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        let redacted_comment_id = self.redactor.redact_cow(&comment_id).into_owned();
        let project_id = self
            .store
            .get_task(&task_id)
            .await
            .ok()
            .flatten()
            .map(|t| t.project_id);
        let commit = self
            .store
            .commit_idempotent(
                cmd_id,
                client_pubkey,
                HostMutation::DeleteDiffComment {
                    project_id,
                    task_id,
                    comment_id,
                    deleted_at_ms: now_ms,
                },
            )
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;

        match commit {
            CommitOutcome::Applied { envelope } => {
                let seq = envelope.event_seq;
                let _ = self.broadcast_tx.send(*envelope);
                Ok(StreamCommandOutcome::DiffCommentUpdated {
                    comment_id: Some(redacted_comment_id),
                    event_seq: seq,
                })
            }
            CommitOutcome::Duplicate { result_seq } => {
                Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
            }
        }
    }

    async fn handle_submit_diff_comments_batch(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: String,
        comment_ids: Vec<String>,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        let project_id = self
            .store
            .get_task(&task_id)
            .await
            .ok()
            .flatten()
            .map(|t| t.project_id);

        // Atomically select & transition ONLY matching `draft` comments inside the single-writer
        // SQLite transaction (`S-14` §4.2 zero-duplicate-turn & zero-wildcard guarantee).
        let (commit, transitioned) = self
            .store
            .submit_diff_comments_batch_idempotent(
                cmd_id,
                client_pubkey,
                project_id,
                task_id.clone(),
                comment_ids,
                now_ms,
            )
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;

        let applied_seq = match commit {
            CommitOutcome::Applied { envelope } => {
                let seq = envelope.event_seq;
                let _ = self.broadcast_tx.send(*envelope);
                seq
            }
            CommitOutcome::Duplicate { result_seq } => {
                return Ok(StreamCommandOutcome::DuplicateIgnored { result_seq });
            }
        };

        if transitioned.is_empty() {
            return Ok(StreamCommandOutcome::DiffCommentsBatchSubmitted {
                submitted_count: 0,
                event_seq: applied_seq,
                rework_turn_seq: None,
            });
        }

        let rework_prompt = format_diff_comments_rework_prompt(&transitioned);
        let mut mention_paths = std::collections::BTreeSet::new();
        for c in &transitioned {
            mention_paths.insert(c.rel_path.clone());
        }
        let mentions: Vec<ContextMention> = mention_paths
            .into_iter()
            .take(MAX_MENTIONS_PER_TURN)
            .map(|rel_path| ContextMention {
                rel_path,
                is_dir: false,
                start_line: None,
                end_line: None,
            })
            .collect();

        let rework_turn_seq = if self.is_task_running(&task_id).await {
            match self.handle_steer_turn(&task_id, rework_prompt, false).await? {
                StreamCommandOutcome::Steered { turn_seq } => Some(turn_seq),
                _ => None,
            }
        } else {
            let rework_cmd_id = Uuid::now_v7();
            match self
                .handle_send_turn(
                    rework_cmd_id,
                    client_pubkey,
                    task_id,
                    rework_prompt,
                    mentions,
                    Vec::new(),
                    None,
                    now_ms + 1,
                )
                .await?
            {
                StreamCommandOutcome::TurnStarted { turn_seq, .. } => Some(turn_seq),
                _ => None,
            }
        };

        Ok(StreamCommandOutcome::DiffCommentsBatchSubmitted {
            submitted_count: transitioned.len(),
            event_seq: applied_seq,
            rework_turn_seq,
        })
    }

    async fn handle_steer_turn(
        &self,
        task_id: &str,
        text: String,
        force_preempt: bool,
    ) -> Result<StreamCommandOutcome, AppError> {
        let active = {
            let guard = self.tasks.lock().await;
            guard
                .get(task_id)
                .and_then(|s| s.active.as_ref())
                .map(|h| (h.turn_seq, Arc::clone(&h.steer_slot)))
        };

        let Some((turn_seq, steer_slot)) = active else {
            return Err(AppError::from_code(
                ErrorCode::TaskAlreadyIdle,
                Some(self.host_id.clone()),
                Some(self.default_triple.harness),
            ));
        };

        let clean = self.redactor.redact_cow(&text).into_owned();
        let sig = MidTurnSteerSignal {
            text: clean,
            force_preempt,
        };

        let live_tx_opt = {
            let mut slot = steer_slot.lock().map_err(|_| {
                AppError::from_code(
                    ErrorCode::TaskAlreadyIdle,
                    Some(self.host_id.clone()),
                    Some(self.default_triple.harness),
                )
            })?;
            if slot.closed {
                return Err(AppError::from_code(
                    ErrorCode::TaskAlreadyIdle,
                    Some(self.host_id.clone()),
                    Some(self.default_triple.harness),
                ));
            }
            match slot.live_tx.clone() {
                Some(tx) => Some(tx),
                None => {
                    if slot.buffered.len() < 32 {
                        slot.buffered.push(sig);
                    }
                    return Ok(StreamCommandOutcome::Steered { turn_seq });
                }
            }
        };

        if let Some(tx) = live_tx_opt
            && let Err(mpsc::error::SendError(unsent)) = tx.send(sig).await
        {
            let mut slot = steer_slot.lock().map_err(|_| {
                AppError::from_code(
                    ErrorCode::TaskAlreadyIdle,
                    Some(self.host_id.clone()),
                    Some(self.default_triple.harness),
                )
            })?;
            if slot.closed {
                return Err(AppError::from_code(
                    ErrorCode::TaskAlreadyIdle,
                    Some(self.host_id.clone()),
                    Some(self.default_triple.harness),
                ));
            }
            let forwarded = if let Some(ref newer_tx) = slot.live_tx
                && !newer_tx.same_channel(&tx)
            {
                match newer_tx.try_send(unsent) {
                    Ok(()) => None,
                    Err(mpsc::error::TrySendError::Closed(ret))
                    | Err(mpsc::error::TrySendError::Full(ret)) => {
                        slot.live_tx = None;
                        Some(ret)
                    }
                }
            } else {
                slot.live_tx = None;
                Some(unsent)
            };
            if let Some(pending_sig) = forwarded
                && slot.buffered.len() < 32
            {
                slot.buffered.push(pending_sig);
            }
        }

        Ok(StreamCommandOutcome::Steered { turn_seq })
    }

    async fn handle_interrupt_task(&self, task_id: &str) -> Result<StreamCommandOutcome, AppError> {
        let active = {
            let guard = self.tasks.lock().await;
            guard
                .get(task_id)
                .and_then(|s| s.active.as_ref())
                .map(|h| (h.turn_seq, h.cancel.clone()))
        };

        let Some((turn_seq, cancel)) = active else {
            return Err(AppError::from_code(
                ErrorCode::TaskAlreadyIdle,
                Some(self.host_id.clone()),
                Some(self.default_triple.harness),
            ));
        };

        cancel.cancel();
        Ok(StreamCommandOutcome::Interrupted { turn_seq })
    }

    async fn handle_resume_suspended_turn(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: String,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        if let Some(result_seq) = self
            .store
            .find_dedup_seq(cmd_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            return Ok(StreamCommandOutcome::DuplicateIgnored { result_seq });
        }

        let task_detail = self
            .store
            .get_task(&task_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
        let stored_session = self
            .store
            .get_active_session(&task_id, RoleSlot::Implementer)
            .await
            .ok()
            .flatten();
        let harness = task_detail
            .as_ref()
            .map(|t| t.default_triple.harness)
            .unwrap_or(self.default_triple.harness);

        if let Some(ref task) = task_detail
            && matches!(task.status, TaskStatus::Cancelled | TaskStatus::Completed)
        {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                Some(harness),
            )
            .with_summary("当前任务已处于终态，无法恢复挂起轮次"));
        }

        // `tasks.status` is also `PausedStandby` after normal `TurnCompleted`; only `sessions.status == "paused_standby"`
        // uniquely identifies a turn suspended by `AuthExpired` / `BootTimeout` (`stream_pump.rs` TurnFailed projection).
        let is_paused_standby = stored_session
            .as_ref()
            .is_some_and(|s| s.status == "paused_standby");

        // Atomically enforce single-flight multi-device resume (`S-17` §4.2 row 2) AND strict
        // `PausedStandby` / suspended precondition under `self.tasks` lock before awaiting I/O.
        let (expected_turn_seq, in_mem_suspended) = {
            let mut guard = self.tasks.lock().await;
            let entry = guard.entry(task_id.clone()).or_default();
            if entry.active.is_some() || entry.resuming_suspended {
                return Err(AppError::from_code(
                    ErrorCode::TurnExecutionFailed,
                    Some(self.host_id.clone()),
                    Some(harness),
                )
                .with_summary("该轮次已由另一端恢复并正在执行中"));
            }
            if entry.suspended_turn.is_none() && !is_paused_standby {
                return Err(AppError::from_code(
                    ErrorCode::TaskAlreadyIdle,
                    Some(self.host_id.clone()),
                    Some(harness),
                )
                .with_summary("当前任务没有待恢复的挂起轮次"));
            }
            entry.resuming_suspended = true;
            let expected_seq = entry.last_turn_seq.max(
                task_detail
                    .as_ref()
                    .map(|t| t.last_turn_seq)
                    .unwrap_or(0),
            );
            (expected_seq, entry.suspended_turn.clone())
        };

        let outcome = self
            .execute_resume_suspended_turn_inner(ResumeSuspendedContext {
                cmd_id,
                client_pubkey,
                task_id: &task_id,
                harness,
                expected_turn_seq,
                in_mem_suspended,
                is_paused_standby,
                now_ms,
            })
            .await;

        {
            let mut guard = self.tasks.lock().await;
            if let Some(state) = guard.get_mut(&task_id) {
                state.resuming_suspended = false;
            }
        }

        outcome
    }

    async fn execute_resume_suspended_turn_inner(
        &self,
        ctx: ResumeSuspendedContext<'_>,
    ) -> Result<StreamCommandOutcome, AppError> {
        let ResumeSuspendedContext {
            cmd_id,
            client_pubkey,
            task_id,
            harness,
            expected_turn_seq,
            in_mem_suspended,
            is_paused_standby,
            now_ms,
        } = ctx;
        // Verify live host authentication state via `HostDoctorProber` when configured (`S-17` §三 row 5),
        // atomically persisting the refreshed `HostDoctorReport` into SQLite and broadcasting updates.
        if let Some(ref prober) = self.doctor_prober {
            let mut report = prober.probe_report(&self.host_id, now_ms).await?;
            report.tools_json = self.redactor.redact(&report.tools_json);
            for model in &mut report.discovered_models {
                redact_in_place(&mut model.canonical_id, &self.redactor);
                redact_in_place(&mut model.display_name, &self.redactor);
                for alias in &mut model.aliases {
                    redact_in_place(alias, &self.redactor);
                }
            }
            let items: Vec<cc_protocol::HostToolProbeItem> =
                serde_json::from_str(&report.tools_json).unwrap_or_default();
            let target_tool = match harness {
                cc_protocol::HarnessKind::Agy => cc_protocol::HostToolKind::Agy,
                cc_protocol::HarnessKind::Claude => cc_protocol::HostToolKind::Claude,
                cc_protocol::HarnessKind::Codex => cc_protocol::HostToolKind::Codex,
                cc_protocol::HarnessKind::Droid => cc_protocol::HostToolKind::Droid,
            };
            let is_ready = items.iter().any(|item| {
                item.tool == target_tool
                    && item.installed
                    && item.auth_state == cc_protocol::HostToolAuthState::Ready
            });
            for ch in &mut report.channels {
                redact_in_place(&mut ch.channel_id, &self.redactor);
                redact_in_place(&mut ch.display_name, &self.redactor);
            }
            if let Ok(CommitOutcome::Applied { envelope }) = self
                .store
                .commit_idempotent(
                    Uuid::now_v7(),
                    client_pubkey,
                    HostMutation::SaveHostDoctorReport {
                        tools_json: report.tools_json.clone(),
                        service_active: report.service_active,
                        discovered_models: report.discovered_models.clone(),
                        channels: report.channels.clone(),
                        checked_at_ms: report.checked_at_ms,
                    },
                )
                .await
            {
                let _ = self.broadcast_tx.send(*envelope);
            }
            if !is_ready {
                let summary = match harness {
                    cc_protocol::HarnessKind::Agy => {
                        "仍未检测到有效 AGY 登录态，请确认终端中已完成 agy login"
                    }
                    cc_protocol::HarnessKind::Claude => {
                        "仍未检测到有效 Claude 登录态，请确认终端中已完成 claude login"
                    }
                    cc_protocol::HarnessKind::Codex => {
                        "仍未检测到有效 Codex 登录态，请确认终端中已完成 codex login"
                    }
                    cc_protocol::HarnessKind::Droid => {
                        "仍未检测到有效 Droid 登录态，请确认终端中已完成 droid login"
                    }
                };
                return Err(AppError::from_code(
                    ErrorCode::HarnessAuthExpired,
                    Some(self.host_id.clone()),
                    Some(harness),
                )
                .with_summary(summary));
            }
        }

        // Recover suspended turn prompt + mentions + image attachments from memory,
        // or from durable checkpoints strictly when session status is persisted `paused_standby` (daemon restart).
        let suspended = match in_mem_suspended {
            Some(s) => s,
            None if is_paused_standby => {
                let ckpts = self
                    .store
                    .list_turn_checkpoints(task_id)
                    .await
                    .unwrap_or_default();
                if let Some(latest) = ckpts.into_iter().last() {
                    SuspendedTurnState {
                        prompt: latest.user_prompt,
                        mentions: latest.mentions,
                        asset_hashes: latest.asset_hashes,
                    }
                } else {
                    return Err(AppError::from_code(
                        ErrorCode::TaskAlreadyIdle,
                        Some(self.host_id.clone()),
                        Some(harness),
                    )
                    .with_summary("当前任务没有待恢复的挂起轮次"));
                }
            }
            None => {
                return Err(AppError::from_code(
                    ErrorCode::TaskAlreadyIdle,
                    Some(self.host_id.clone()),
                    Some(harness),
                )
                .with_summary("当前任务没有待恢复的挂起轮次"));
            }
        };

        self.dispatch_send_turn(SendTurnRequest {
            cmd_id,
            client_pubkey,
            task_id: task_id.to_owned(),
            role: RoleSlot::Implementer,
            prompt: suspended.prompt,
            mentions: suspended.mentions,
            asset_hashes: suspended.asset_hashes,
            expected_last_turn_seq: Some(expected_turn_seq),
            now_ms: now_ms + 1,
            from_resume: true,
        })
        .await
    }

    /// Restricted read-only access to `.agents/task/` redacted artifacts (`S-21` §三/§五 `readTaskArtifact`).
    pub async fn read_task_artifact(
        &self,
        task_id: &str,
        rel_path: &str,
    ) -> Result<String, AppError> {
        let Some(task) = self
            .store
            .get_task(task_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        else {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("目标任务不存在，无法读取任务交接产物"));
        };
        let worktree = self.resolve_task_worktree(&task).await;
        read_task_artifact_markdown(&worktree, rel_path, &self.redactor, Some(&self.host_id))
    }

    /// Records a subscription quota update into SQLite WAL (`quota_snapshots` + `event_log`),
    /// broadcasts `DomainEvent::QuotaUpdated`, and evaluates all armed `Safe-Point Switchback`
    /// tasks on this host (`S-21` §一 #2 / `GAS-02`).
    pub async fn record_quota_update(
        &self,
        harness: HarnessKind,
        channel_id: String,
        usage_pct: f32,
        health: QuotaHealth,
        resets_at_ms: Option<i64>,
        now_ms: i64,
    ) -> Result<Vec<EventEnvelope>, AppError> {
        let clean_channel = self
            .redactor
            .redact_cow(&crate::quota_router::normalize_channel_id(Some(&channel_id)))
            .into_owned();
        let mut emitted = self
            .store
            .append_system_events(vec![NewHostEvent {
                project_id: None,
                task_id: None,
                session_id: None,
                ts_ms: now_ms,
                causality_cmd_id: None,
                event: DomainEvent::QuotaUpdated {
                    harness,
                    channel_id: clean_channel.clone(),
                    usage_pct,
                    health,
                    resets_at_ms,
                },
            }])
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
        for env in &emitted {
            let _ = self.broadcast_tx.send(env.clone());
        }
        let followups = self
            .evaluate_quota_event_for_switchback(
                harness,
                &clean_channel,
                usage_pct,
                health,
                resets_at_ms,
                now_ms + 1,
            )
            .await?;
        emitted.extend(followups);
        Ok(emitted)
    }

    async fn resolve_task_worktree(&self, task: &cc_protocol::TaskDetail) -> PathBuf {
        if let Some(ref wt) = task.worktree_path
            && !wt.trim().is_empty()
        {
            return expand_tilde_path(wt.trim());
        }
        if let Ok(Some(proj)) = self.store.get_project(&task.project_id).await
            && !proj.repo_path.trim().is_empty()
        {
            return expand_tilde_path(proj.repo_path.trim());
        }
        PathBuf::from(".")
    }

    async fn evaluate_quota_event_for_switchback(
        &self,
        harness: HarnessKind,
        channel_id: &str,
        usage_pct: f32,
        health: QuotaHealth,
        resets_at_ms: Option<i64>,
        now_ms: i64,
    ) -> Result<Vec<EventEnvelope>, AppError> {
        let settings = self
            .store
            .get_effective_settings()
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
        let eff_health = crate::quota_router::compute_effective_quota_health(
            usage_pct,
            health,
            settings.quota_warning_pct,
            resets_at_ms,
            now_ms,
            now_ms,
        );
        if eff_health != QuotaHealth::Healthy {
            return Ok(Vec::new());
        }

        let norm_event_channel = crate::quota_router::normalize_channel_id(Some(channel_id));
        let all_tasks = self
            .store
            .list_tasks(None)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
        let mut emitted = Vec::new();

        for task in all_tasks {
            if matches!(task.status, TaskStatus::Completed | TaskStatus::Cancelled) {
                continue;
            }
            let Some(sb) = task.safe_switchback.clone() else {
                continue;
            };
            if sb.preferred_triple.harness != harness {
                continue;
            }
            let pref_ch =
                crate::quota_router::normalize_channel_id(sb.preferred_channel_id.as_deref());
            if pref_ch != norm_event_channel {
                continue;
            }
            if task.default_triple == sb.preferred_triple
                && crate::quota_router::normalize_channel_id(task.channel_id.as_deref()) == pref_ch
            {
                continue;
            }

            let pending_approvals = self
                .store
                .list_pending_approvals(Some(&task.task_id))
                .await
                .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
            let busy = {
                let guard = self.tasks.lock().await;
                guard
                    .get(&task.task_id)
                    .is_some_and(|s| s.active.is_some() || s.resuming_suspended)
            };

            if busy || !pending_approvals.is_empty() {
                // Safe-Point Redline (`domain-spec.md` §3.3 #4): NEVER interrupt an active turn or
                // pending approval; atomically arm `pending_safe_point = true` ONLY if still armed
                // in SQLite (preventing resurrection after a concurrent `CancelSafeSwitchback`).
                if !sb.pending_safe_point {
                    let deferred = self
                        .mark_safe_switchback_pending_if_armed(&task.task_id, now_ms)
                        .await;
                    emitted.extend(deferred);
                }
            } else {
                // At exact safe point right now: execute reverse lossless `/handoff` switchback
                // with `HandoffTrigger::AutoSafePointSwitchback` (NEVER cancels active turns;
                // atomically re-checks lease + pending approvals + armed state, deferring to
                // `pending_safe_point = true` if a turn started concurrently).
                let switch_res = self
                    .execute_cross_harness_handoff(
                        Uuid::now_v7(),
                        "host-safe-switchback",
                        task.task_id.clone(),
                        sb.preferred_triple.clone(),
                        Some(pref_ch),
                        false,
                        now_ms,
                        HandoffTrigger::AutoSafePointSwitchback,
                    )
                    .await;
                if let Ok((_, switch_envs)) = switch_res {
                    emitted.extend(switch_envs);
                }
            }
        }

        Ok(emitted)
    }

    async fn maybe_execute_pending_safe_switchback(
        &self,
        task_id: &str,
        now_ms: i64,
    ) -> Result<(), AppError> {
        let busy = {
            let guard = self.tasks.lock().await;
            guard
                .get(task_id)
                .is_some_and(|s| s.active.is_some() || s.resuming_suspended)
        };
        if busy {
            return Ok(());
        }
        let pending_approvals = self
            .store
            .list_pending_approvals(Some(task_id))
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
        if !pending_approvals.is_empty() {
            return Ok(());
        }
        let Some(task) = self
            .store
            .get_task(task_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        else {
            return Ok(());
        };
        if matches!(task.status, TaskStatus::Completed | TaskStatus::Cancelled) {
            return Ok(());
        }
        let Some(sb) = task.safe_switchback.clone() else {
            return Ok(());
        };
        let pref_ch = crate::quota_router::normalize_channel_id(sb.preferred_channel_id.as_deref());
        let mut ready_to_switchback = sb.pending_safe_point;
        if !ready_to_switchback {
            let settings = self
                .store
                .get_effective_settings()
                .await
                .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
            if let Ok(snapshots) = self.store.list_quota_snapshots().await
                && let Some(snap) = snapshots.iter().find(|q| {
                    q.harness == sb.preferred_triple.harness
                        && crate::quota_router::normalize_channel_id(Some(&q.channel_id))
                            == pref_ch
                })
            {
                let eff_health = crate::quota_router::compute_effective_quota_health(
                    snap.usage_pct,
                    snap.health,
                    settings.quota_warning_pct,
                    snap.resets_at_ms,
                    snap.updated_at_ms,
                    now_ms,
                );
                ready_to_switchback = eff_health == QuotaHealth::Healthy;
            }
        }
        if !ready_to_switchback {
            return Ok(());
        }

        let _ = self
            .execute_cross_harness_handoff(
                Uuid::now_v7(),
                "host-safe-switchback",
                task_id.to_owned(),
                sb.preferred_triple,
                Some(pref_ch),
                false,
                now_ms,
                HandoffTrigger::AutoSafePointSwitchback,
            )
            .await?;
        Ok(())
    }

    async fn handle_cancel_safe_switchback(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: String,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        if let Some(result_seq) = self
            .store
            .find_dedup_seq(cmd_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            return Ok(StreamCommandOutcome::DuplicateIgnored { result_seq });
        }

        let Some(task) = self
            .store
            .get_task(&task_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        else {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("目标任务不存在，无法取消自动回切"));
        };
        if matches!(task.status, TaskStatus::Completed | TaskStatus::Cancelled) {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                Some(task.default_triple.harness),
            )
            .with_summary("已完结任务无法修改自动回切状态"));
        }

        // Non-interrupting control command (`S-21` §三 row 4): intentionally does NOT acquire
        // `_write_lease` and NEVER cancels an active streaming turn!
        let active_session = self
            .store
            .get_active_session(&task_id, RoleSlot::Implementer)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
        let (sid_opt, updated_json_opt) = if let Some(sess) = active_session {
            let mut lineage = SessionLineageEnvelope::from_json_str(&sess.lineage_bridge_json);
            lineage.safe_switchback = None;
            let json = lineage.to_json_string()?;
            (Some(sess.session_id), Some(json))
        } else {
            (None, None)
        };

        let commit = self
            .store
            .commit_safe_switchback_update_idempotent(
                cmd_id,
                client_pubkey,
                task_id.clone(),
                sid_opt,
                updated_json_opt,
                None,
                now_ms,
            )
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;

        match commit {
            CommitOutcome::Duplicate { result_seq } => {
                Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
            }
            CommitOutcome::Applied { envelope } => {
                let event_seq = envelope.event_seq;
                let _ = self.broadcast_tx.send(*envelope);
                Ok(StreamCommandOutcome::SafeSwitchbackCancelled { task_id, event_seq })
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn handle_switch_executor(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: String,
        mut target: ExecutorTriple,
        channel_id: Option<String>,
        enable_safe_switchback: bool,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        if let Some(result_seq) = self
            .store
            .find_dedup_seq(cmd_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            return Ok(StreamCommandOutcome::DuplicateIgnored { result_seq });
        }

        let Some(pre_task) = self
            .store
            .get_task(&task_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        else {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                Some(target.harness),
            )
            .with_summary("目标任务不存在，请刷新任务列表后重试"));
        };

        if matches!(pre_task.status, TaskStatus::Completed | TaskStatus::Cancelled) {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                Some(pre_task.default_triple.harness),
            )
            .with_summary("已完结任务不可切换执行器"));
        }

        let is_same_harness_pre = target.harness == pre_task.default_triple.harness;

        if is_same_harness_pre {
            // Preserve `S-19` same-harness zero-handoff channel switch fast busy guard.
            {
                let guard = self.tasks.lock().await;
                if guard
                    .get(&task_id)
                    .is_some_and(|s| s.active.is_some() || s.resuming_suspended)
                {
                    return Err(AppError::from_code(
                        ErrorCode::TurnExecutionFailed,
                        Some(self.host_id.clone()),
                        Some(target.harness),
                    )
                    .with_summary("当前任务正在执行中，请等待本轮完成或中断后再切换订阅通道"));
                }
            }

            let _write_lease = self.leases.acquire_exclusive_writer(&task_id).await;
            if let Some(result_seq) = self
                .store
                .find_dedup_seq(cmd_id)
                .await
                .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
            {
                return Ok(StreamCommandOutcome::DuplicateIgnored { result_seq });
            }
            {
                let guard = self.tasks.lock().await;
                if guard
                    .get(&task_id)
                    .is_some_and(|s| s.active.is_some() || s.resuming_suspended)
                {
                    return Err(AppError::from_code(
                        ErrorCode::TurnExecutionFailed,
                        Some(self.host_id.clone()),
                        Some(target.harness),
                    )
                    .with_summary("当前任务正在执行中，请等待本轮完成或中断后再切换订阅通道"));
                }
            }

            let Some(task) = self
                .store
                .get_task(&task_id)
                .await
                .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
            else {
                return Err(AppError::from_code(
                    ErrorCode::InvalidProjectConfig,
                    Some(self.host_id.clone()),
                    Some(target.harness),
                )
                .with_summary("目标任务不存在，请刷新任务列表后重试"));
            };
            if matches!(task.status, TaskStatus::Completed | TaskStatus::Cancelled) {
                return Err(AppError::from_code(
                    ErrorCode::InvalidProjectConfig,
                    Some(self.host_id.clone()),
                    Some(task.default_triple.harness),
                )
                .with_summary("已完结任务不可切换执行器"));
            }

            let next_channel = match channel_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(ch) => self.redactor.redact_cow(ch).into_owned(),
                None => {
                    return Err(AppError::from_code(
                        ErrorCode::InvalidProjectConfig,
                        Some(self.host_id.clone()),
                        Some(target.harness),
                    )
                    .with_summary("请指定要切换的订阅通道名称"));
                }
            };
            if target.model_id.trim().is_empty() {
                target.model_id = task.default_triple.model_id.clone();
            } else {
                target.model_id = self.redactor.redact_cow(target.model_id.trim()).into_owned();
            }
            let cached_doctor = self.store.get_host_doctor_report().await.ok().flatten();
            target.effort = crate::quota_router::clamp_effort_for_harness(
                target.harness,
                &target.model_id,
                target.effort,
                cached_doctor.as_ref(),
            );
            if let Some(ref report) = cached_doctor {
                let harness_channels: Vec<&str> = report
                    .channels
                    .iter()
                    .filter(|c| c.harness == target.harness)
                    .map(|c| c.channel_id.as_str())
                    .collect();
                if !harness_channels.is_empty()
                    && next_channel != "default"
                    && !harness_channels.contains(&next_channel.as_str())
                {
                    return Err(AppError::from_code(
                        ErrorCode::InvalidProjectConfig,
                        Some(self.host_id.clone()),
                        Some(target.harness),
                    )
                    .with_summary("宿主机未配置目标订阅通道，请先在环境体检中核对通道配置"));
                }
            }

            let active_session = self
                .store
                .get_active_session(&task_id, RoleSlot::Implementer)
                .await
                .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
            let current_channel = active_session
                .as_ref()
                .map(|s| crate::quota_router::normalize_channel_id(Some(&s.channel_id)))
                .unwrap_or_else(|| {
                    crate::quota_router::normalize_channel_id(task.channel_id.as_deref())
                });
            if active_session.is_some()
                && task.default_triple == target
                && current_channel == next_channel
            {
                let result_seq = self
                    .store
                    .record_converged_dedup(cmd_id, client_pubkey, &task_id, now_ms)
                    .await
                    .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
                return Ok(StreamCommandOutcome::DuplicateIgnored { result_seq });
            }

            let commit = self
                .store
                .commit_idempotent(
                    cmd_id,
                    client_pubkey,
                    HostMutation::SwitchSessionChannel {
                        task_id: task_id.clone(),
                        target: target.clone(),
                        channel_id: next_channel.clone(),
                        updated_at_ms: now_ms,
                    },
                )
                .await
                .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;

            return match commit {
                CommitOutcome::Duplicate { result_seq } => {
                    Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
                }
                CommitOutcome::Applied { envelope } => {
                    let seq = envelope.event_seq;
                    let _ = self.broadcast_tx.send(*envelope);
                    Ok(StreamCommandOutcome::ExecutorSwitched {
                        task_id,
                        to: target,
                        channel_id: next_channel,
                        event_seq: seq,
                    })
                }
            };
        }

        let (outcome, _) = self
            .execute_cross_harness_handoff(
                cmd_id,
                client_pubkey,
                task_id,
                target,
                channel_id,
                enable_safe_switchback,
                now_ms,
                HandoffTrigger::ManualCommand,
            )
            .await?;
        Ok(outcome)
    }

    async fn mark_safe_switchback_pending_if_armed(
        &self,
        task_id: &str,
        now_ms: i64,
    ) -> Vec<EventEnvelope> {
        let Ok(Some(task)) = self.store.get_task(task_id).await else {
            return Vec::new();
        };
        let Some(sb) = task.safe_switchback else {
            return Vec::new();
        };
        if sb.pending_safe_point {
            return Vec::new();
        }
        let Ok(Some(sess)) = self
            .store
            .get_active_session(task_id, RoleSlot::Implementer)
            .await
        else {
            return Vec::new();
        };
        let mut lineage = SessionLineageEnvelope::from_json_str(&sess.lineage_bridge_json);
        let Some(current_sb) = lineage.safe_switchback.clone() else {
            return Vec::new();
        };
        if current_sb.pending_safe_point {
            return Vec::new();
        }
        let next_sb = SafeSwitchbackState {
            pending_safe_point: true,
            ..current_sb
        };
        lineage.safe_switchback = Some(next_sb.clone());
        let Ok(updated_json) = lineage.to_json_string() else {
            return Vec::new();
        };
        if let Ok(CommitOutcome::Applied { envelope }) = self
            .store
            .commit_safe_switchback_update_idempotent(
                Uuid::now_v7(),
                "host-safe-switchback",
                task_id.to_owned(),
                Some(sess.session_id),
                Some(updated_json),
                Some(next_sb),
                now_ms,
            )
            .await
        {
            let env = *envelope;
            let _ = self.broadcast_tx.send(env.clone());
            return vec![env];
        }
        Vec::new()
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_cross_harness_handoff(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: String,
        mut target: ExecutorTriple,
        channel_id: Option<String>,
        enable_safe_switchback: bool,
        now_ms: i64,
        trigger: HandoffTrigger,
    ) -> Result<(StreamCommandOutcome, Vec<EventEnvelope>), AppError> {
        if let Some(result_seq) = self
            .store
            .find_dedup_seq(cmd_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            return Ok((
                StreamCommandOutcome::DuplicateIgnored { result_seq },
                Vec::new(),
            ));
        }

        let _write_lease = match trigger {
            HandoffTrigger::ManualCommand => {
                // Guard (`S-21` §二 row 7): block manual cross-harness switch while any pending approval awaits decision.
                let pending_approvals = self
                    .store
                    .list_pending_approvals(Some(&task_id))
                    .await
                    .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
                if !pending_approvals.is_empty() {
                    return Err(AppError::from_code(
                        ErrorCode::InvalidProjectConfig,
                        Some(self.host_id.clone()),
                        Some(target.harness),
                    )
                    .with_summary("请先处理当前待决权限审批，再执行跨执行器热切换"));
                }

                // Step 1 Safe Pause (`S-21` §一 Step 1): if a turn is running (with 0 pending approvals),
                // cooperatively pause it via `AdapterCancelToken` and wait for `_write_lease` so no
                // in-flight file writes remain before Preflight BLAKE3 snapshot.
                let cancel_opt = {
                    let guard = self.tasks.lock().await;
                    guard
                        .get(&task_id)
                        .and_then(|s| s.active.as_ref())
                        .map(|h| h.cancel.clone())
                };
                if let Some(cancel_tok) = cancel_opt {
                    cancel_tok.cancel();
                }

                tokio::time::timeout(
                    Duration::from_secs(10),
                    self.leases.acquire_exclusive_writer(&task_id),
                )
                .await
                .map_err(|_| {
                    AppError::from_code(
                        ErrorCode::TurnExecutionFailed,
                        Some(self.host_id.clone()),
                        Some(target.harness),
                    )
                    .with_summary("等待当前轮次安全暂停超时，请稍后重试热切换")
                })?
            }
            HandoffTrigger::AutoSafePointSwitchback | HandoffTrigger::GoalAutoContextRotation => {
                // Safe-Point Redline (`domain-spec.md` §3.3 #4 & `S-23` §4.2): NEVER cancel an active turn!
                // Non-blockingly try to acquire `_write_lease`; if busy, defer cleanly to pending safe point.
                let Some(lease) = self.leases.try_acquire_exclusive_writer(&task_id).await else {
                    let deferred = if trigger == HandoffTrigger::AutoSafePointSwitchback {
                        self.mark_safe_switchback_pending_if_armed(&task_id, now_ms)
                            .await
                    } else {
                        Vec::new()
                    };
                    return Ok((
                        StreamCommandOutcome::DuplicateIgnored { result_seq: 0 },
                        deferred,
                    ));
                };
                lease
            }
        };

        if let Some(result_seq) = self
            .store
            .find_dedup_seq(cmd_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            return Ok((
                StreamCommandOutcome::DuplicateIgnored { result_seq },
                Vec::new(),
            ));
        }

        let pending_after_lease = self
            .store
            .list_pending_approvals(Some(&task_id))
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;

        if matches!(
            trigger,
            HandoffTrigger::AutoSafePointSwitchback | HandoffTrigger::GoalAutoContextRotation
        ) {
            let busy_under_lease = {
                let guard = self.tasks.lock().await;
                guard
                    .get(&task_id)
                    .is_some_and(|s| s.active.is_some() || s.resuming_suspended)
            };
            if busy_under_lease || !pending_after_lease.is_empty() {
                drop(_write_lease);
                let deferred = if trigger == HandoffTrigger::AutoSafePointSwitchback {
                    self.mark_safe_switchback_pending_if_armed(&task_id, now_ms)
                        .await
                } else {
                    Vec::new()
                };
                return Ok((
                    StreamCommandOutcome::DuplicateIgnored { result_seq: 0 },
                    deferred,
                ));
            }
        } else if !pending_after_lease.is_empty() {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                Some(target.harness),
            )
            .with_summary("请先处理当前待决权限审批，再执行跨执行器热切换"));
        }

        let Some(task) = self
            .store
            .get_task(&task_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        else {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                Some(target.harness),
            )
            .with_summary("目标任务不存在，请刷新任务列表后重试"));
        };
        if matches!(task.status, TaskStatus::Completed | TaskStatus::Cancelled) {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                Some(task.default_triple.harness),
            )
            .with_summary("已完结任务不可切换执行器"));
        }

        // TOCTOU race guard against concurrent `CancelSafeSwitchback`: re-verify under `_write_lease`
        // that `safe_switchback` is still armed before performing an automatic switchback!
        if trigger == HandoffTrigger::AutoSafePointSwitchback && task.safe_switchback.is_none() {
            return Ok((
                StreamCommandOutcome::DuplicateIgnored { result_seq: 0 },
                Vec::new(),
            ));
        }

        let next_channel = match channel_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(ch) => self.redactor.redact_cow(ch).into_owned(),
            None => "default".to_owned(),
        };
        if target.model_id.trim().is_empty() {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                Some(target.harness),
            )
            .with_summary("请指定目标执行器的模型 ID"));
        }
        target.model_id = self.redactor.redact_cow(target.model_id.trim()).into_owned();

        let cached_doctor = self.store.get_host_doctor_report().await.ok().flatten();
        target.effort = crate::quota_router::clamp_effort_for_harness(
            target.harness,
            &target.model_id,
            target.effort,
            cached_doctor.as_ref(),
        );
        if let Some(ref report) = cached_doctor {
            let harness_channels: Vec<&str> = report
                .channels
                .iter()
                .filter(|c| c.harness == target.harness)
                .map(|c| c.channel_id.as_str())
                .collect();
            if !harness_channels.is_empty()
                && next_channel != "default"
                && !harness_channels.contains(&next_channel.as_str())
            {
                return Err(AppError::from_code(
                    ErrorCode::InvalidProjectConfig,
                    Some(self.host_id.clone()),
                    Some(target.harness),
                )
                .with_summary("宿主机未配置目标订阅通道，请先在环境体检中核对通道配置"));
            }
        }

        let active_session = self
            .store
            .get_active_session(&task_id, RoleSlot::Implementer)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
        let current_channel = active_session
            .as_ref()
            .map(|s| crate::quota_router::normalize_channel_id(Some(&s.channel_id)))
            .unwrap_or_else(|| {
                crate::quota_router::normalize_channel_id(task.channel_id.as_deref())
            });

        // Dual-device race convergence (`S-20` §4.2 row 1): if sibling device already switched to
        // the exact requested target while waiting on `_write_lease`, converge as single-winner no-op.
        // Same-harness `GoalAutoContextRotation` (`S-23` §一 #3) deliberately bypasses this guard so
        // it opens a fresh clean context window on the same `(default_triple, channel_id)`.
        if trigger != HandoffTrigger::GoalAutoContextRotation
            && active_session.is_some()
            && task.default_triple == target
            && current_channel == next_channel
        {
            let result_seq = self
                .store
                .record_converged_dedup(cmd_id, client_pubkey, &task_id, now_ms)
                .await
                .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
            return Ok((
                StreamCommandOutcome::DuplicateIgnored { result_seq },
                Vec::new(),
            ));
        }

        let source_triple = task.default_triple.clone();
        let worktree = self.resolve_task_worktree(&task).await;

        // Step 1b: Capture Preflight dirty-worktree BLAKE3 snapshot (excluding `.git/` & `.agents/task/`).
        let before_blake3 = capture_dirty_worktree_blake3(
            &self.git_bin,
            &worktree,
            Some(&self.host_id),
            Some(source_triple.harness),
        )
        .await?;

        // Step 2: Determine authoritative `/handoff` eligibility vs deterministic local fallback synthesis.
        let recent_events = self
            .store
            .fetch_events_before(&task_id, u64::MAX, 80)
            .await
            .unwrap_or_default();
        let warning_pct = self
            .store
            .get_effective_settings()
            .await
            .map(|s| s.quota_warning_pct)
            .unwrap_or(80);
        let source_quota_snap = self
            .store
            .list_quota_snapshots()
            .await
            .ok()
            .and_then(|snaps| {
                snaps.into_iter().find(|q| {
                    q.harness == source_triple.harness
                        && crate::quota_router::normalize_channel_id(Some(&q.channel_id))
                            == current_channel
                })
            });
        let source_quota_exhausted = source_quota_snap.as_ref().is_some_and(|q| {
            crate::quota_router::compute_effective_quota_health(
                q.usage_pct,
                q.health,
                warning_pct,
                q.resets_at_ms,
                q.updated_at_ms,
                now_ms,
            ) == QuotaHealth::Exhausted
        });
        let source_failed_unavailable = recent_events.first().is_some_and(|env| match &env.event {
            DomainEvent::TurnFailed {
                category: cc_protocol::TurnErrorCategory::AuthExpired,
                ..
            } => true,
            DomainEvent::TurnFailed {
                category: cc_protocol::TurnErrorCategory::RateLimitExhausted,
                ..
            } => {
                // If quota window reset or a fresher non-exhausted snapshot superseded this failure,
                // the source harness is healthy again and eligible for authoritative `/handoff`.
                let recovered_since_failure = source_quota_snap.as_ref().is_some_and(|q| {
                    let reset_passed = q
                        .resets_at_ms
                        .is_some_and(|r| env.ts_ms < r && r <= now_ms);
                    let fresher_healthy = q.updated_at_ms > env.ts_ms && !source_quota_exhausted;
                    reset_passed || fresher_healthy
                });
                !recovered_since_failure
            }
            _ => false,
        });
        let source_doctor_unavailable = cached_doctor.as_ref().is_some_and(|rep| {
            let items: Vec<cc_protocol::HostToolProbeItem> =
                serde_json::from_str(&rep.tools_json).unwrap_or_default();
            let tool_kind = match source_triple.harness {
                HarnessKind::Claude => cc_protocol::HostToolKind::Claude,
                HarnessKind::Codex => cc_protocol::HostToolKind::Codex,
                HarnessKind::Agy => cc_protocol::HostToolKind::Agy,
                HarnessKind::Droid => cc_protocol::HostToolKind::Droid,
            };
            items.iter().any(|item| {
                item.tool == tool_kind
                    && (!item.installed
                        || item.auth_state == cc_protocol::HostToolAuthState::AuthRequired)
            })
        });

        let source_ext_anchor = active_session
            .as_ref()
            .and_then(|s| s.external_thread_id.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let (final_markdown, authoritative_verbatim) = if let Some(anchor) = source_ext_anchor
            && !source_failed_unavailable
            && !source_quota_exhausted
            && !source_doctor_unavailable
        {
            match self
                .adapter
                .extract_authoritative_handoff_for(source_triple.harness, anchor, &worktree)
                .await
            {
                Ok(Some(raw)) if !raw.trim().is_empty() => {
                    // Verbatim preservation (`domain-spec.md` §3.3 #1): scrub secrets ONLY!
                    (self.redactor.redact_cow(&raw).into_owned(), true)
                }
                _ => {
                    let diff_stat = capture_git_diff_stat(&self.git_bin, &worktree).await;
                    (
                        synthesize_fallback_handoff_markdown(
                            &task.title,
                            task.branch_name.as_deref(),
                            &source_triple,
                            &target,
                            &recent_events,
                            &diff_stat,
                            &before_blake3,
                            &self.redactor,
                        ),
                        false,
                    )
                }
            }
        } else {
            let diff_stat = capture_git_diff_stat(&self.git_bin, &worktree).await;
            (
                synthesize_fallback_handoff_markdown(
                    &task.title,
                    task.branch_name.as_deref(),
                    &source_triple,
                    &target,
                    &recent_events,
                    &diff_stat,
                    &before_blake3,
                    &self.redactor,
                ),
                false,
            )
        };

        let existing_sessions = self
            .store
            .list_task_sessions(&task_id)
            .await
            .unwrap_or_default();
        let mut handoff_seq = (existing_sessions
            .iter()
            .filter(|s| s.role_slot == RoleSlot::Implementer && s.status == "switched_out")
            .count() as u32)
            + 1;
        while worktree
            .join(".agents")
            .join("task")
            .join(format!("handoff-{handoff_seq}.md"))
            .exists()
        {
            handoff_seq += 1;
        }

        let (artifact_path, preview_markdown) = write_handoff_artifacts(
            &worktree,
            handoff_seq,
            &final_markdown,
            Some(&self.host_id),
            Some(source_triple.harness),
        )?;

        // Step 4 Preflight Post-Check: verify worktree dirty source files are 100% byte-identical
        // BEFORE mutating SQLite (`S-21` §一 Step 4).
        let after_blake3 = capture_dirty_worktree_blake3(
            &self.git_bin,
            &worktree,
            Some(&self.host_id),
            Some(source_triple.harness),
        )
        .await?;
        if before_blake3 != after_blake3 {
            return Err(AppError::from_code(
                ErrorCode::HandoffArtifactFailed,
                Some(self.host_id.clone()),
                Some(source_triple.harness),
            ));
        }

        // Step 3: Multi-hop cumulative Lineage Bridge & Safe-Point Switchback state resolution.
        let prev_lineage = active_session
            .as_ref()
            .map(|s| SessionLineageEnvelope::from_json_str(&s.lineage_bridge_json))
            .unwrap_or_default();
        let prev_safe_switchback = prev_lineage.safe_switchback.clone();
        let next_safe_switchback = if trigger == HandoffTrigger::GoalAutoContextRotation {
            prev_safe_switchback.clone()
        } else if enable_safe_switchback {
            if let Some(prev_sb) = prev_safe_switchback.clone() {
                let prev_ch = crate::quota_router::normalize_channel_id(
                    prev_sb.preferred_channel_id.as_deref(),
                );
                if prev_sb.preferred_triple == target && prev_ch == next_channel {
                    None
                } else {
                    Some(prev_sb)
                }
            } else {
                Some(SafeSwitchbackState {
                    preferred_triple: source_triple.clone(),
                    preferred_channel_id: Some(current_channel.clone()),
                    pending_safe_point: false,
                })
            }
        } else {
            None
        };
        let emit_safe_switchback = if prev_safe_switchback != next_safe_switchback {
            Some(next_safe_switchback.clone())
        } else {
            None
        };

        let next_lineage = accumulate_lineage_bridge(
            &worktree,
            &prev_lineage,
            artifact_path.clone(),
            next_safe_switchback,
            &self.redactor,
        );
        let lineage_count = next_lineage.lineage_count();
        let lineage_bridge_json = next_lineage.to_json_string()?;

        let (commit, envelopes) = self
            .store
            .commit_cross_harness_handoff_idempotent(
                cmd_id,
                client_pubkey,
                CrossHarnessHandoffCommit {
                    task_id: task_id.clone(),
                    from_triple: source_triple,
                    target: target.clone(),
                    channel_id: next_channel.clone(),
                    authoritative_verbatim,
                    artifact_path,
                    preview_markdown: Some(preview_markdown),
                    lineage_bridge_json,
                    lineage_count,
                    emit_safe_switchback,
                    updated_at_ms: now_ms,
                },
            )
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;

        match commit {
            CommitOutcome::Duplicate { result_seq } => Ok((
                StreamCommandOutcome::DuplicateIgnored { result_seq },
                Vec::new(),
            )),
            CommitOutcome::Applied { envelope } => {
                let seq = envelope.event_seq;
                if let DomainEvent::ExecutorSwitched {
                    ref to_session_id, ..
                } = envelope.event
                {
                    let mut guard = self.tasks.lock().await;
                    let state = guard.entry(task_id.clone()).or_default();
                    state.session_id = Some(to_session_id.clone());
                    state.external_thread_id = None;
                }
                for env in &envelopes {
                    let _ = self.broadcast_tx.send(env.clone());
                }
                let is_team_task = self
                    .store
                    .get_task_orchestration_state(&task_id)
                    .await
                    .ok()
                    .flatten()
                    .and_then(|o| o.template)
                    .is_some();
                if is_team_task {
                    let handoff_digest = format!(
                        "发生跨 Harness /handoff 热切换至 {:?} · {}，触发只读监督巡检确认上下文连续性",
                        target.harness, target.model_id
                    );
                    self.enqueue_supervisor_wakeup(
                        &task_id,
                        SupervisorTrigger::Event,
                        handoff_digest,
                        now_ms + 1,
                    )
                    .await;
                }
                Ok((
                    StreamCommandOutcome::ExecutorSwitched {
                        task_id,
                        to: target,
                        channel_id: next_channel,
                        event_seq: seq,
                    },
                    envelopes,
                ))
            }
        }
    }

    async fn handle_control_goal(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: String,
        action: GoalControlAction,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        if let Some(result_seq) = self
            .store
            .find_dedup_seq(cmd_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            return Ok(StreamCommandOutcome::DuplicateIgnored { result_seq });
        }

        let Some(task) = self
            .store
            .get_task(&task_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        else {
            return Err(AppError::from_code(
                ErrorCode::InvalidGoalContract,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("目标任务不存在，请刷新任务列表后重试"));
        };
        if matches!(task.status, TaskStatus::Completed | TaskStatus::Cancelled) {
            return Err(AppError::from_code(
                ErrorCode::InvalidGoalContract,
                Some(self.host_id.clone()),
                Some(task.default_triple.harness),
            )
            .with_summary("当前任务已处于终态，无法操作 Goal 2.0 契约"));
        }

        let worktree = self.resolve_task_worktree(&task).await;
        let active_session = self
            .store
            .get_active_session(&task_id, RoleSlot::Implementer)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
        let active_sid = active_session.as_ref().map(|s| s.session_id.clone());
        let current_ctx_pct = active_session
            .as_ref()
            .map(|s| s.context_usage_pct)
            .unwrap_or(0.0);

        let mut should_launch_autonomous_turn = false;
        let mut resume_deferred_rotation_eligible = false;
        let mut next_task_status: Option<TaskStatus> = None;
        let mut status_change_reason: Option<String> = None;
        let mut next_state: GoalStateSnapshot;

        match action {
            GoalControlAction::Arm { contract_json } => {
                let mut contract = validate_and_sanitize_goal_contract(
                    &contract_json,
                    self.safety_guard.as_ref(),
                    &self.redactor,
                    Some(&self.host_id),
                )?;
                if let Some(prev) = task.goal_state.as_deref() {
                    enforce_ratchet_on_client_update(
                        &prev.contract,
                        &mut contract,
                        Some(&self.host_id),
                    )?;
                }
                next_state = GoalStateSnapshot {
                    contract,
                    status: GoalRunStatus::ArmedRunning,
                    current_iteration: 0,
                    context_usage_pct: current_ctx_pct,
                    last_verify_exit_code: None,
                    last_verify_output_excerpt: None,
                    consecutive_stalled_turns: 0,
                    status_reason: Some(
                        "已启用 Goal 2.0 自主闭环，正在按棘轮契约推进首轮迭代".to_owned(),
                    ),
                };
                redact_goal_state(&mut next_state, &self.redactor);
                write_workspace_goal_json(&worktree, &next_state, Some(&self.host_id))?;
                let baseline = capture_dirty_worktree_blake3(
                    &self.git_bin,
                    &worktree,
                    Some(&self.host_id),
                    Some(task.default_triple.harness),
                )
                .await
                .ok();
                {
                    let mut guard = self.tasks.lock().await;
                    let st = guard.entry(task_id.clone()).or_default();
                    st.last_goal_worktree_blake3 = baseline;
                    st.deferred_goal_settlement_context_pct = None;
                }
                should_launch_autonomous_turn = true;
            }
            GoalControlAction::Update { contract_json } => {
                let Some(prev) = task.goal_state.as_deref().cloned() else {
                    return Err(AppError::from_code(
                        ErrorCode::InvalidGoalContract,
                        Some(self.host_id.clone()),
                        Some(task.default_triple.harness),
                    )
                    .with_summary("当前任务尚未挂载 Goal 2.0 契约，请先启用"));
                };
                let mut contract = validate_and_sanitize_goal_contract(
                    &contract_json,
                    self.safety_guard.as_ref(),
                    &self.redactor,
                    Some(&self.host_id),
                )?;
                enforce_ratchet_on_client_update(
                    &prev.contract,
                    &mut contract,
                    Some(&self.host_id),
                )?;
                next_state = GoalStateSnapshot {
                    contract,
                    status_reason: Some(
                        "已保存 Goal 2.0 契约调整并同步 .agents/task/goal.json".to_owned(),
                    ),
                    ..prev
                };
                redact_goal_state(&mut next_state, &self.redactor);
                write_workspace_goal_json(&worktree, &next_state, Some(&self.host_id))?;
            }
            GoalControlAction::Pause => {
                let Some(mut prev) = task.goal_state.as_deref().cloned() else {
                    return Err(AppError::from_code(
                        ErrorCode::InvalidGoalContract,
                        Some(self.host_id.clone()),
                        Some(task.default_triple.harness),
                    )
                    .with_summary("当前任务尚未挂载 Goal 2.0 契约"));
                };
                if matches!(prev.status, GoalRunStatus::Stopped | GoalRunStatus::Completed) {
                    return Err(AppError::from_code(
                        ErrorCode::InvalidGoalContract,
                        Some(self.host_id.clone()),
                        Some(task.default_triple.harness),
                    )
                    .with_summary("当前 Goal 2.0 已结束，无法执行暂停"));
                }
                prev.status = GoalRunStatus::Paused;
                prev.status_reason = Some(
                    "已暂停 Goal 2.0 自动续跑；如存在在途轮次将在本轮安全落定后停止".to_owned(),
                );
                redact_goal_state(&mut prev, &self.redactor);
                write_workspace_goal_json(&worktree, &prev, Some(&self.host_id))?;
                if !self.is_task_running(&task_id).await && task.status == TaskStatus::Running {
                    next_task_status = Some(TaskStatus::PausedStandby);
                    status_change_reason = prev.status_reason.clone();
                }
                next_state = prev;
            }
            GoalControlAction::Resume => {
                let Some(mut prev) = task.goal_state.as_deref().cloned() else {
                    return Err(AppError::from_code(
                        ErrorCode::InvalidGoalContract,
                        Some(self.host_id.clone()),
                        Some(task.default_triple.harness),
                    )
                    .with_summary("当前任务尚未挂载 Goal 2.0 契约"));
                };
                if matches!(prev.status, GoalRunStatus::Stopped | GoalRunStatus::Completed) {
                    return Err(AppError::from_code(
                        ErrorCode::InvalidGoalContract,
                        Some(self.host_id.clone()),
                        Some(task.default_triple.harness),
                    )
                    .with_summary("当前 Goal 2.0 已结束，请重新启用 Goal 2.0"));
                }
                if prev.current_iteration >= prev.contract.max_iterations {
                    return Err(AppError::from_code(
                        ErrorCode::InvalidGoalContract,
                        Some(self.host_id.clone()),
                        Some(task.default_triple.harness),
                    )
                    .with_summary("已达到最大迭代轮次上限，请先调高最大轮次后再恢复续跑"));
                }
                prev.status = GoalRunStatus::ArmedRunning;
                prev.consecutive_stalled_turns = 0;
                prev.context_usage_pct = prev.context_usage_pct.max(current_ctx_pct);
                prev.status_reason = Some(
                    "已恢复 Goal 2.0 自主闭环，正在续跑下一轮迭代".to_owned(),
                );
                redact_goal_state(&mut prev, &self.redactor);
                write_workspace_goal_json(&worktree, &prev, Some(&self.host_id))?;
                let baseline = capture_dirty_worktree_blake3(
                    &self.git_bin,
                    &worktree,
                    Some(&self.host_id),
                    Some(task.default_triple.harness),
                )
                .await
                .ok();
                {
                    let mut guard = self.tasks.lock().await;
                    let st = guard.entry(task_id.clone()).or_default();
                    if st.last_goal_worktree_blake3.is_none() {
                        st.last_goal_worktree_blake3 = baseline;
                    }
                    st.deferred_goal_settlement_context_pct = None;
                }
                should_launch_autonomous_turn = true;
                resume_deferred_rotation_eligible = prev.contract.auto_rotate_context
                    && prev.context_usage_pct >= f32::from(prev.contract.context_rotate_percent);
                next_state = prev;
            }
            GoalControlAction::VerifyNow => {
                let Some(mut prev) = task.goal_state.as_deref().cloned() else {
                    return Err(AppError::from_code(
                        ErrorCode::InvalidGoalContract,
                        Some(self.host_id.clone()),
                        Some(task.default_triple.harness),
                    )
                    .with_summary("当前任务尚未挂载 Goal 2.0 契约"));
                };
                if self.is_task_running(&task_id).await {
                    return Err(AppError::from_code(
                        ErrorCode::TurnExecutionFailed,
                        Some(self.host_id.clone()),
                        Some(task.default_triple.harness),
                    )
                    .with_summary("当前轮次正在执行中，请等待本轮结束后再手动运行 Verify Gate"));
                }
                let _write_lease = tokio::time::timeout(
                    Duration::from_secs(10),
                    self.leases.acquire_exclusive_writer(&task_id),
                )
                .await
                .map_err(|_| {
                    AppError::from_code(
                        ErrorCode::TurnExecutionFailed,
                        Some(self.host_id.clone()),
                        Some(task.default_triple.harness),
                    )
                    .with_summary("等待工作区写租约超时，请稍后重试 Verify Gate")
                })?;

                let initial_status = prev.status;
                let merge = merge_ratchet_from_workspace_goal_file(
                    &prev,
                    &worktree,
                    &self.redactor,
                    Some(&self.host_id),
                )?;
                prev.contract = merge.merged_contract;

                if let Some(cmd) = prev.contract.verify_command.clone() {
                    let outcome = run_host_verify_gate(
                        &cmd,
                        &worktree,
                        self.safety_guard.as_ref(),
                        &self.redactor,
                        self.verify_gate_timeout,
                        Some(&self.host_id),
                    )
                    .await?;
                    prev.last_verify_exit_code = Some(outcome.exit_code);
                    prev.last_verify_output_excerpt = if outcome.output_excerpt.is_empty() {
                        None
                    } else {
                        Some(outcome.output_excerpt)
                    };
                } else {
                    prev.last_verify_exit_code = Some(0);
                    prev.last_verify_output_excerpt = None;
                }

                // Re-read authoritative task state after `run_host_verify_gate` (which may run up
                // to 30s) so concurrent `Update`/`Pause`/`Stop` or terminal transitions are NEVER
                // clobbered (`S-23` §4.2 row 1).
                let Some(latest_task) = self
                    .store
                    .get_task(&task_id)
                    .await
                    .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
                else {
                    return Err(AppError::from_code(
                        ErrorCode::InvalidGoalContract,
                        Some(self.host_id.clone()),
                        Some(task.default_triple.harness),
                    )
                    .with_summary("目标任务不存在，已取消本次 Verify Gate 写入"));
                };
                if matches!(latest_task.status, TaskStatus::Completed | TaskStatus::Cancelled) {
                    return Err(AppError::from_code(
                        ErrorCode::InvalidGoalContract,
                        Some(self.host_id.clone()),
                        Some(latest_task.default_triple.harness),
                    )
                    .with_summary("当前任务已处于终态，无法操作 Goal 2.0 契约"));
                }
                let Some(latest_goal) = latest_task.goal_state.as_deref() else {
                    return Err(AppError::from_code(
                        ErrorCode::InvalidGoalContract,
                        Some(self.host_id.clone()),
                        Some(latest_task.default_triple.harness),
                    )
                    .with_summary("当前任务尚未挂载 Goal 2.0 契约"));
                };

                let mut reconciled_contract = latest_goal.contract.clone();
                let verified_by_id: HashMap<&str, &cc_protocol::GoalAcceptanceCriterion> = prev
                    .contract
                    .acceptance_criteria
                    .iter()
                    .map(|ac| (ac.id.as_str(), ac))
                    .collect();
                for ac in &mut reconciled_contract.acceptance_criteria {
                    if let Some(v_ac) = verified_by_id.get(ac.id.as_str()) {
                        if v_ac.locked {
                            ac.passes = true;
                            ac.locked = true;
                        }
                        if !v_ac.evidence.is_empty() {
                            ac.evidence = v_ac.evidence.clone();
                        }
                    }
                }
                prev.contract = reconciled_contract;
                prev.current_iteration = prev.current_iteration.max(latest_goal.current_iteration);
                prev.context_usage_pct = latest_goal.context_usage_pct;
                prev.consecutive_stalled_turns = latest_goal.consecutive_stalled_turns;

                let concurrently_stopped = latest_goal.status == GoalRunStatus::Stopped
                    && initial_status != GoalRunStatus::Stopped;
                let concurrently_paused = latest_goal.status == GoalRunStatus::Paused
                    && initial_status != GoalRunStatus::Paused;
                let already_stopped = latest_goal.status == GoalRunStatus::Stopped;

                let all_acs_passed = !prev.contract.acceptance_criteria.is_empty()
                    && prev.contract.acceptance_criteria.iter().all(|ac| ac.passes);
                let verify_passed = prev.contract.verify_command.is_none()
                    || prev.last_verify_exit_code == Some(0);

                if concurrently_stopped || already_stopped {
                    prev.status = GoalRunStatus::Stopped;
                    prev.status_reason = latest_goal.status_reason.clone();
                } else if concurrently_paused {
                    prev.status = GoalRunStatus::Paused;
                    prev.status_reason = latest_goal.status_reason.clone();
                } else if !merge.ratchet_violated && all_acs_passed && verify_passed {
                    prev.status = GoalRunStatus::Completed;
                    prev.status_reason = Some(
                        "Goal 2.0 全部验收标准已锁定且宿主机 Verify Gate 验证通过，等待审阅 Diff"
                            .to_owned(),
                    );
                    next_task_status = Some(TaskStatus::UnderReview);
                    status_change_reason = prev.status_reason.clone();
                } else if merge.ratchet_violated {
                    prev.status = latest_goal.status;
                    prev.status_reason = merge.violation_detail;
                } else if !verify_passed {
                    prev.status = latest_goal.status;
                    prev.status_reason = Some(format!(
                        "宿主机 Verify Gate 验证未通过（退出码 {}）",
                        prev.last_verify_exit_code.unwrap_or(-1)
                    ));
                } else {
                    prev.status = latest_goal.status;
                    prev.status_reason = Some("仍有未通过的验收标准，等待继续修复".to_owned());
                }

                redact_goal_state(&mut prev, &self.redactor);
                write_workspace_goal_json(&worktree, &prev, Some(&self.host_id))?;
                next_state = prev;
            }
            GoalControlAction::Stop => {
                let Some(mut prev) = task.goal_state.as_deref().cloned() else {
                    return Err(AppError::from_code(
                        ErrorCode::InvalidGoalContract,
                        Some(self.host_id.clone()),
                        Some(task.default_triple.harness),
                    )
                    .with_summary("当前任务尚未挂载 Goal 2.0 契约"));
                };
                prev.status = GoalRunStatus::Stopped;
                prev.status_reason = Some(
                    "已终止 Goal 2.0 自主模式，已保留全部代码改动与普通会话历史".to_owned(),
                );
                redact_goal_state(&mut prev, &self.redactor);
                write_workspace_goal_json(&worktree, &prev, Some(&self.host_id))?;
                if !self.is_task_running(&task_id).await && task.status == TaskStatus::Running {
                    next_task_status = Some(TaskStatus::PausedStandby);
                    status_change_reason = prev.status_reason.clone();
                }
                next_state = prev;
            }
        }

        let (commit, envelopes) = self
            .store
            .commit_goal_control_idempotent(
                cmd_id,
                client_pubkey,
                GoalControlCommit {
                    task_id: task_id.clone(),
                    session_id: active_sid,
                    goal_state: next_state.clone(),
                    next_task_status,
                    status_change_reason,
                    rotated: false,
                    circuit_broken: next_state.status == GoalRunStatus::CircuitBroken,
                    updated_at_ms: now_ms,
                },
            )
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;

        match commit {
            CommitOutcome::Duplicate { result_seq } => {
                Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
            }
            CommitOutcome::Applied { envelope } => {
                let event_seq = envelope.event_seq;
                for mut env in envelopes {
                    redact_stream_event(&mut env.event, &self.redactor);
                    let _ = self.broadcast_tx.send(env);
                }

                if should_launch_autonomous_turn && !self.is_task_running(&task_id).await {
                    let pending_approvals = self
                        .store
                        .list_pending_approvals(Some(&task_id))
                        .await
                        .unwrap_or_default();
                    if pending_approvals.is_empty() {
                        let mut launch_state = next_state.clone();
                        let mut resume_rotated = false;
                        // Deferred safe-point rotation (`S-23` §4.2 row 2): if `Pause` deferred a
                        // `>= context_rotate_percent` rotation, execute `/handoff` cleanly on Resume!
                        if resume_deferred_rotation_eligible
                            && let Ok((StreamCommandOutcome::ExecutorSwitched { .. }, _)) = self
                                .execute_cross_harness_handoff(
                                    Uuid::now_v7(),
                                    "host-goal-resume-rotate",
                                    task_id.clone(),
                                    task.default_triple.clone(),
                                    task.channel_id.clone(),
                                    false,
                                    now_ms + 1,
                                    HandoffTrigger::GoalAutoContextRotation,
                                )
                                .await
                        {
                            resume_rotated = true;
                            launch_state.context_usage_pct = 0.0;
                            launch_state.status_reason = Some(format!(
                                "恢复续跑时上下文达 {}%，已在安全点执行 /handoff 轮转并无缝续跑",
                                launch_state.contract.context_rotate_percent
                            ));
                            redact_goal_state(&mut launch_state, &self.redactor);
                            let _ = write_workspace_goal_json(
                                &worktree,
                                &launch_state,
                                Some(&self.host_id),
                            );
                            let rotated_sid = self
                                .store
                                .get_active_session(&task_id, RoleSlot::Implementer)
                                .await
                                .ok()
                                .flatten()
                                .map(|s| s.session_id);
                            if let Ok(rot_envs) = self
                                .store
                                .commit_goal_settlement(GoalControlCommit {
                                    task_id: task_id.clone(),
                                    session_id: rotated_sid,
                                    goal_state: launch_state.clone(),
                                    next_task_status: None,
                                    status_change_reason: None,
                                    rotated: true,
                                    circuit_broken: false,
                                    updated_at_ms: now_ms + 2,
                                })
                                .await
                            {
                                for mut env in rot_envs {
                                    redact_stream_event(&mut env.event, &self.redactor);
                                    let _ = self.broadcast_tx.send(env);
                                }
                            }
                        }

                        let prompt = build_goal_continuation_prompt(
                            &launch_state,
                            false,
                            None,
                            resume_rotated,
                        );
                        let _ = Box::pin(self.dispatch_send_turn(SendTurnRequest {
                            cmd_id: Uuid::now_v7(),
                            client_pubkey: "host-goal-engine",
                            task_id: task_id.clone(),
                            role: RoleSlot::Implementer,
                            prompt,
                            mentions: Vec::new(),
                            asset_hashes: Vec::new(),
                            expected_last_turn_seq: None,
                            now_ms: now_ms + 3,
                            from_resume: false,
                        }))
                        .await;
                    }
                }

                Ok(StreamCommandOutcome::GoalControlled {
                    task_id,
                    status: next_state.status,
                    iteration: next_state.current_iteration,
                    event_seq,
                })
            }
        }
    }

    /// Ensures a live Host-local `(task_id, role)`-scoped `rmcp` endpoint exists and builds
    /// the `cc-daemon mcp-stdio` injection config for `TurnSpec.mcp_stdio` (`S-24` §一 #1).
    async fn ensure_task_mcp_stdio_config(
        &self,
        task_id: &str,
        role: RoleSlot,
        worktree_path: PathBuf,
        session_id: Option<String>,
    ) -> Option<cc_adapters::McpStdioServerConfig> {
        let role_str = format_role_slot_str(&role);
        let cache_key = (task_id.to_owned(), role_str.clone());
        let existing_path = {
            let guard = self.scoped_mcp_servers.lock().await;
            guard.get(&cache_key).map(|h| h.endpoint_path().to_path_buf())
        };
        let endpoint_path = match existing_path {
            Some(path) if path.exists() => path,
            _ => {
                let handle = spawn_local_scoped_mcp_server(ScopedMcpServerConfig {
                    host_id: self.host_id.clone(),
                    task_id: task_id.to_owned(),
                    role,
                    session_id,
                    worktree_path,
                    store: Arc::clone(&self.store),
                    broadcast_tx: self.broadcast_tx.clone(),
                    redactor: Arc::clone(&self.redactor),
                    team_bridge: Some(Arc::new(self.clone())),
                    socket_dir: None,
                })
                .await
                .ok()?;
                let path = handle.endpoint_path().to_path_buf();
                let mut guard = self.scoped_mcp_servers.lock().await;
                guard.insert(cache_key, handle);
                path
            }
        };
        let endpoint_str = endpoint_path.to_string_lossy().into_owned();
        Some(cc_adapters::McpStdioServerConfig {
            name: "cc-local-orchestrator".to_owned(),
            command: self.daemon_bin.clone(),
            args: vec![
                "mcp-stdio".to_owned(),
                "--task".to_owned(),
                task_id.to_owned(),
                "--role".to_owned(),
                role_str.clone(),
                "--socket".to_owned(),
                endpoint_str.clone(),
            ],
            env: vec![
                ("CC_MCP_SOCKET".to_owned(), endpoint_str),
                ("CC_MCP_TASK_ID".to_owned(), task_id.to_owned()),
                ("CC_MCP_ROLE".to_owned(), role_str),
            ],
        })
    }

    /// Shuts down and removes any cached scoped MCP endpoints for a disposed/cancelled task.
    pub async fn teardown_task_mcp_servers(&self, task_id: &str) {
        let removed: Vec<LocalScopedMcpServerHandle> = {
            let mut guard = self.scoped_mcp_servers.lock().await;
            let keys: Vec<(String, String)> = guard
                .keys()
                .filter(|(tid, _)| tid == task_id)
                .cloned()
                .collect();
            keys.into_iter().filter_map(|k| guard.remove(&k)).collect()
        };
        for handle in removed {
            handle.shutdown().await;
        }
    }

    /// Spawns a Host-local `rmcp 3.16.0` IPC server strictly bound to `(task_id, role)` (`S-24` / `SR-09`).
    pub async fn spawn_scoped_mcp_server(
        &self,
        task_id: &str,
        role: RoleSlot,
        socket_dir: Option<&std::path::Path>,
    ) -> Result<LocalScopedMcpServerHandle, AppError> {
        let Some(task) = self
            .store
            .get_task(task_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        else {
            return Err(AppError::from_code(
                ErrorCode::InvalidPlanDag,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("目标任务不存在，无法创建作用域隔离 MCP 服务"));
        };
        let worktree = self.resolve_task_worktree(&task).await;
        let session_id = self
            .store
            .get_active_session(task_id, role.clone())
            .await
            .ok()
            .flatten()
            .map(|s| s.session_id);
        spawn_local_scoped_mcp_server(ScopedMcpServerConfig {
            host_id: self.host_id.clone(),
            task_id: task_id.to_owned(),
            role,
            session_id,
            worktree_path: worktree,
            store: Arc::clone(&self.store),
            broadcast_tx: self.broadcast_tx.clone(),
            redactor: Arc::clone(&self.redactor),
            team_bridge: Some(Arc::new(self.clone())),
            socket_dir,
        })
        .await
        .map_err(|detail| {
            AppError::from_code(ErrorCode::InternalError, Some(self.host_id.clone()), None)
                .with_summary(detail)
        })
    }

    async fn handle_decide_plan(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        plan_id: String,
        approved: bool,
        feedback: Option<String>,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        let clean_plan_id = plan_id.trim().to_owned();
        if clean_plan_id.is_empty() {
            return Err(
                AppError::from_code(ErrorCode::InvalidPlanDag, Some(self.host_id.clone()), None)
                    .with_summary("缺少有效的 plan_id，无法执行计划裁决"),
            );
        }

        let clean_feedback = if approved {
            feedback
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| self.redactor.redact_cow(s).into_owned())
        } else {
            let trimmed = feedback.as_deref().map(str::trim).unwrap_or("");
            let len = trimmed.chars().count();
            if !(PLAN_MIN_FEEDBACK_CHARS..=PLAN_MAX_FEEDBACK_CHARS).contains(&len) {
                return Err(AppError::from_code(
                    ErrorCode::InvalidPlanDag,
                    Some(self.host_id.clone()),
                    None,
                )
                .with_summary("请填写至少一句具体修改意见后再退回重排"));
            }
            Some(self.redactor.redact_cow(trimmed).into_owned())
        };

        let decided_by = self
            .store
            .list_authorized_clients()
            .await
            .ok()
            .and_then(|clients| {
                clients
                    .into_iter()
                    .find(|c| c.client_pubkey_hex == client_pubkey)
                    .map(|c| c.device_alias)
            })
            .filter(|s| !s.trim().is_empty())
            .map(|s| self.redactor.redact_cow(&s).into_owned())
            .unwrap_or_else(|| "本机客户端".to_owned());

        let outcome = self
            .store
            .commit_plan_decision_idempotent(
                cmd_id,
                client_pubkey,
                PlanDecisionCommit {
                    plan_id: clean_plan_id.clone(),
                    approved,
                    feedback: clean_feedback.clone(),
                    decided_by: decided_by.clone(),
                    decided_at_ms: now_ms,
                },
            )
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;

        match outcome {
            PlanDecisionOutcome::Duplicate { result_seq } => {
                Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
            }
            PlanDecisionOutcome::NotFound => Err(AppError::from_code(
                ErrorCode::InvalidPlanDag,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("未找到对应的待确认执行计划，请同步最新状态")),
            PlanDecisionOutcome::TaskTerminal { .. } => Err(AppError::from_code(
                ErrorCode::InvalidPlanDag,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("已完结任务不可操作历史计划")),
            PlanDecisionOutcome::AlreadyDecided { .. } => Err(AppError::from_code(
                ErrorCode::PlanAlreadyDecided,
                Some(self.host_id.clone()),
                None,
            )),
            PlanDecisionOutcome::Applied {
                task_id,
                plan,
                envelopes,
            } => {
                if let Ok(Some(task)) = self.store.get_task(&task_id).await {
                    let worktree = self.resolve_task_worktree(&task).await;
                    let _ = write_workspace_plan_json(
                        &worktree,
                        &plan,
                        &self.redactor,
                        Some(&self.host_id),
                    );
                }
                let event_seq = envelopes.last().map(|e| e.event_seq).unwrap_or(0);
                for mut env in envelopes {
                    redact_stream_event(&mut env.event, &self.redactor);
                    let _ = self.broadcast_tx.send(env);
                }

                // Wake the orchestrator/task turn cleanly when idle so execution or re-planning resumes.
                if !self.is_task_running(&task_id).await {
                    let resume_prompt = if approved {
                        format!(
                            "[Plan Approved · {}] 已由 {} 批准当前 {} 步 DAG 执行计划，请按拓扑依赖顺序开始推进实施。",
                            clean_plan_id,
                            decided_by,
                            plan.steps.len()
                        )
                    } else {
                        format!(
                            "[Plan Revision Requested · {}] 已由 {} 退回重排，修订意见：{}。请据此重新整理并调用 submit_plan 提交修订版计划。",
                            clean_plan_id,
                            decided_by,
                            clean_feedback.as_deref().unwrap_or("")
                        )
                    };
                    let has_team_template = self
                        .store
                        .get_task_orchestration_state(&task_id)
                        .await
                        .ok()
                        .flatten()
                        .and_then(|o| o.template)
                        .is_some();
                    let wakeup_role = if approved && !has_team_template {
                        RoleSlot::Implementer
                    } else {
                        RoleSlot::Orchestrator
                    };
                    let _ = Box::pin(self.dispatch_send_turn(SendTurnRequest {
                        cmd_id: Uuid::now_v7(),
                        client_pubkey: "host-plan-engine",
                        task_id: task_id.clone(),
                        role: wakeup_role,
                        prompt: resume_prompt,
                        mentions: Vec::new(),
                        asset_hashes: Vec::new(),
                        expected_last_turn_seq: None,
                        now_ms: now_ms + 1,
                        from_resume: false,
                    }))
                    .await;
                }

                Ok(StreamCommandOutcome::PlanDecided {
                    task_id,
                    plan_id: clean_plan_id,
                    approved,
                    event_seq,
                })
            }
        }
    }

    fn settle_goal_after_turn<'a>(
        &'a self,
        task_id: &'a str,
        final_context_pct: f32,
        now_ms: i64,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<(), AppError>> + Send + 'a>,
    > {
        Box::pin(async move {
        let busy = {
            let guard = self.tasks.lock().await;
            guard
                .get(task_id)
                .is_some_and(|s| s.active.is_some() || s.resuming_suspended)
        };
        if busy {
            return Ok(());
        }

        let Some(pre_task) = self
            .store
            .get_task(task_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        else {
            return Ok(());
        };
        if matches!(pre_task.status, TaskStatus::Completed | TaskStatus::Cancelled) {
            return Ok(());
        }
        let Some(pre_goal) = pre_task.goal_state.as_deref() else {
            return Ok(());
        };
        if pre_goal.status != GoalRunStatus::ArmedRunning {
            return Ok(());
        }

        // Safe-Point Redline (`S-23` §4.2 row 2): defer settlement & context rotation if any
        // approval awaits user decision.
        let pending_approvals = self
            .store
            .list_pending_approvals(Some(task_id))
            .await
            .unwrap_or_default();
        if !pending_approvals.is_empty() {
            let mut guard = self.tasks.lock().await;
            guard
                .entry(task_id.to_owned())
                .or_default()
                .deferred_goal_settlement_context_pct = Some(final_context_pct);
            return Ok(());
        }

        let Some(write_lease) = self.leases.try_acquire_exclusive_writer(task_id).await else {
            return Ok(());
        };

        let Some(task) = self
            .store
            .get_task(task_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        else {
            return Ok(());
        };
        if matches!(task.status, TaskStatus::Completed | TaskStatus::Cancelled) {
            return Ok(());
        }
        let Some(mut goal_state) = task.goal_state.as_deref().cloned() else {
            return Ok(());
        };
        if goal_state.status != GoalRunStatus::ArmedRunning {
            return Ok(());
        }
        let pending_under_lease = self
            .store
            .list_pending_approvals(Some(task_id))
            .await
            .unwrap_or_default();
        if !pending_under_lease.is_empty() {
            let mut guard = self.tasks.lock().await;
            guard
                .entry(task_id.to_owned())
                .or_default()
                .deferred_goal_settlement_context_pct = Some(final_context_pct);
            return Ok(());
        }

        let worktree = self.resolve_task_worktree(&task).await;
        let active_sid = self
            .store
            .get_active_session(task_id, RoleSlot::Implementer)
            .await
            .ok()
            .flatten()
            .map(|s| s.session_id);

        goal_state.current_iteration = goal_state.current_iteration.saturating_add(1);
        goal_state.context_usage_pct = final_context_pct;

        // Helper: re-read authoritative task state before committing any settlement branch so
        // concurrent `Pause`/`Stop`/`Update` or terminal cancellation is NEVER clobbered (`S-23` §4.2).
        let reconcile_with_latest = |latest_task: cc_protocol::TaskDetail,
                                     computed: &GoalStateSnapshot,
                                     intended_status: GoalRunStatus,
                                     intended_task_status: Option<TaskStatus>,
                                     intended_reason: Option<String>|
         -> Option<(GoalStateSnapshot, Option<TaskStatus>, Option<String>, bool)> {
            if matches!(latest_task.status, TaskStatus::Completed | TaskStatus::Cancelled) {
                return None;
            }
            let latest_goal = latest_task.goal_state.as_deref()?;
            // Merge monotonic locked ACs from `computed` onto latest authoritative `contract`
            // so concurrent `Update` edits to unlocked ACs / objective / max_iterations are preserved!
            let mut merged_contract = latest_goal.contract.clone();
            let computed_by_id: HashMap<&str, &cc_protocol::GoalAcceptanceCriterion> = computed
                .contract
                .acceptance_criteria
                .iter()
                .map(|ac| (ac.id.as_str(), ac))
                .collect();
            for ac in &mut merged_contract.acceptance_criteria {
                if let Some(c_ac) = computed_by_id.get(ac.id.as_str()) {
                    if c_ac.locked {
                        ac.passes = true;
                        ac.locked = true;
                    }
                    if !c_ac.evidence.is_empty() {
                        ac.evidence = c_ac.evidence.clone();
                    }
                }
            }
            let user_interrupted = matches!(
                latest_goal.status,
                GoalRunStatus::Paused | GoalRunStatus::Stopped
            );
            let final_status = if user_interrupted {
                latest_goal.status
            } else {
                intended_status
            };
            let final_reason = if user_interrupted {
                latest_goal.status_reason.clone()
            } else {
                intended_reason
            };
            let final_task_status = if user_interrupted {
                None
            } else {
                intended_task_status
            };
            let mut merged_state = GoalStateSnapshot {
                contract: merged_contract,
                status: final_status,
                current_iteration: computed.current_iteration,
                context_usage_pct: computed.context_usage_pct,
                last_verify_exit_code: computed.last_verify_exit_code,
                last_verify_output_excerpt: computed.last_verify_output_excerpt.clone(),
                consecutive_stalled_turns: computed.consecutive_stalled_turns,
                status_reason: final_reason.clone(),
            };
            redact_goal_state(&mut merged_state, &self.redactor);
            Some((merged_state, final_task_status, final_reason, !user_interrupted))
        };

        let merge = match merge_ratchet_from_workspace_goal_file(
            &goal_state,
            &worktree,
            &self.redactor,
            Some(&self.host_id),
        ) {
            Ok(m) => m,
            Err(err) => {
                // Symlink escape or unsafe `.agents/task/goal.json` -> fail closed into CircuitBroken
                // while respecting any concurrent `Stopped`/terminal transition.
                if let Ok(Some(latest_task)) = self.store.get_task(task_id).await
                    && let Some((final_state, final_task_status, final_reason, allow_break)) =
                        reconcile_with_latest(
                            latest_task,
                            &goal_state,
                            GoalRunStatus::CircuitBroken,
                            Some(TaskStatus::PausedStandby),
                            Some(err.summary),
                        )
                    && let Ok(envelopes) = self
                        .store
                        .commit_goal_settlement(GoalControlCommit {
                            task_id: task_id.to_owned(),
                            session_id: active_sid,
                            goal_state: final_state,
                            next_task_status: final_task_status,
                            status_change_reason: final_reason,
                            rotated: false,
                            circuit_broken: allow_break,
                            updated_at_ms: now_ms,
                        })
                        .await
                {
                    for mut env in envelopes {
                        redact_stream_event(&mut env.event, &self.redactor);
                        let _ = self.broadcast_tx.send(env);
                    }
                }
                return Ok(());
            }
        };
        goal_state.contract = merge.merged_contract;

        let prev_verify_exit_code = goal_state.last_verify_exit_code;
        if let Some(cmd) = goal_state.contract.verify_command.clone() {
            match run_host_verify_gate(
                &cmd,
                &worktree,
                self.safety_guard.as_ref(),
                &self.redactor,
                self.verify_gate_timeout,
                Some(&self.host_id),
            )
            .await
            {
                Ok(outcome) => {
                    goal_state.last_verify_exit_code = Some(outcome.exit_code);
                    goal_state.last_verify_output_excerpt = if outcome.output_excerpt.is_empty() {
                        None
                    } else {
                        Some(outcome.output_excerpt)
                    };
                }
                Err(err) => {
                    if let Ok(Some(latest_task)) = self.store.get_task(task_id).await
                        && let Some((final_state, final_task_status, final_reason, allow_break)) =
                            reconcile_with_latest(
                                latest_task,
                                &goal_state,
                                GoalRunStatus::CircuitBroken,
                                Some(TaskStatus::PausedStandby),
                                Some(err.summary),
                            )
                    {
                        let _ = write_workspace_goal_json(&worktree, &final_state, Some(&self.host_id));
                        if let Ok(envelopes) = self
                            .store
                            .commit_goal_settlement(GoalControlCommit {
                                task_id: task_id.to_owned(),
                                session_id: active_sid,
                                goal_state: final_state,
                                next_task_status: final_task_status,
                                status_change_reason: final_reason,
                                rotated: false,
                                circuit_broken: allow_break,
                                updated_at_ms: now_ms,
                            })
                            .await
                        {
                            for mut env in envelopes {
                                redact_stream_event(&mut env.event, &self.redactor);
                                let _ = self.broadcast_tx.send(env);
                            }
                        }
                    }
                    return Ok(());
                }
            }
        } else {
            goal_state.last_verify_exit_code = Some(0);
            goal_state.last_verify_output_excerpt = None;
        }

        let current_blake3 = capture_dirty_worktree_blake3(
            &self.git_bin,
            &worktree,
            Some(&self.host_id),
            Some(task.default_triple.harness),
        )
        .await
        .ok();
        let prev_blake3 = {
            let mut guard = self.tasks.lock().await;
            let st = guard.entry(task_id.to_owned()).or_default();
            std::mem::replace(&mut st.last_goal_worktree_blake3, current_blake3.clone())
        };
        let files_changed = match (&prev_blake3, &current_blake3) {
            (Some(prev), Some(curr)) => prev != curr,
            (None, Some(curr)) => !curr.is_empty(),
            _ => false,
        };

        let all_acs_passed = !goal_state.contract.acceptance_criteria.is_empty()
            && goal_state
                .contract
                .acceptance_criteria
                .iter()
                .all(|ac| ac.passes);
        let verify_passed = goal_state.contract.verify_command.is_none()
            || goal_state.last_verify_exit_code == Some(0);
        let satisfied = !merge.ratchet_violated && all_acs_passed && verify_passed;

        if satisfied || files_changed || merge.newly_locked_count > 0 {
            goal_state.consecutive_stalled_turns = 0;
        } else {
            let same_failure_signature = match (prev_verify_exit_code, goal_state.last_verify_exit_code) {
                (None, Some(_)) => true,
                (Some(prev), Some(curr)) => prev == curr,
                (None, None) => true,
                _ => false,
            };
            if same_failure_signature {
                goal_state.consecutive_stalled_turns =
                    goal_state.consecutive_stalled_turns.saturating_add(1);
            } else {
                goal_state.consecutive_stalled_turns = 1;
            }
        }

        // Branch A: All ACs passed + Host Verify Gate exit 0 + Zero ratchet violation -> UnderReview!
        if satisfied {
            let reason = Some(
                "Goal 2.0 全部验收标准已锁定且宿主机 Verify Gate 验证通过，等待审阅 Diff"
                    .to_owned(),
            );
            let mut still_all_passed_after_merge = true;
            if let Ok(Some(latest_task)) = self.store.get_task(task_id).await
                && let Some((final_state, final_task_status, final_reason, _)) =
                    reconcile_with_latest(
                        latest_task,
                        &goal_state,
                        GoalRunStatus::Completed,
                        Some(TaskStatus::UnderReview),
                        reason,
                    )
            {
                let latest_all_passed = !final_state.contract.acceptance_criteria.is_empty()
                    && final_state
                        .contract
                        .acceptance_criteria
                        .iter()
                        .all(|ac| ac.passes);
                if latest_all_passed {
                    let _ =
                        write_workspace_goal_json(&worktree, &final_state, Some(&self.host_id));
                    if let Ok(envelopes) = self
                        .store
                        .commit_goal_settlement(GoalControlCommit {
                            task_id: task_id.to_owned(),
                            session_id: active_sid,
                            goal_state: final_state,
                            next_task_status: final_task_status,
                            status_change_reason: final_reason,
                            rotated: false,
                            circuit_broken: false,
                            updated_at_ms: now_ms,
                        })
                        .await
                    {
                        for mut env in envelopes {
                            redact_stream_event(&mut env.event, &self.redactor);
                            let _ = self.broadcast_tx.send(env);
                        }
                    }
                    return Ok(());
                }
                // A concurrent `Update` added an unpassed AC while Verify Gate ran: fall through to Branch B/C.
                goal_state.contract = final_state.contract;
                still_all_passed_after_merge = false;
            }
            if still_all_passed_after_merge {
                return Ok(());
            }
        }

        // Reconcile latest authoritative `contract` (e.g. concurrent `Update` raising or lowering
        // `max_iterations` during Verify Gate) BEFORE evaluating Branch B vs Branch C (`S-23` §4.2).
        let Some(latest_for_b) = self.store.get_task(task_id).await.ok().flatten() else {
            return Ok(());
        };
        let Some((reconciled_for_b, _, _, _)) = reconcile_with_latest(
            latest_for_b,
            &goal_state,
            GoalRunStatus::ArmedRunning,
            None,
            goal_state.status_reason.clone(),
        ) else {
            return Ok(());
        };
        goal_state.contract = reconciled_for_b.contract;

        // Branch B: Stall Circuit Breaker (3 consecutive zero-progress turns) or max_iterations reached!
        if goal_state.consecutive_stalled_turns >= GOAL_DEFAULT_STALL_THRESHOLD
            || goal_state.current_iteration >= goal_state.contract.max_iterations
        {
            let reason = if goal_state.consecutive_stalled_turns >= GOAL_DEFAULT_STALL_THRESHOLD {
                "连续 3 轮无有效进展，Goal 2.0 已自动熔断暂停以防空烧额度".to_owned()
            } else {
                format!(
                    "已达到最大自主迭代轮次上限（{}/{}），Goal 2.0 已自动熔断暂停",
                    goal_state.current_iteration, goal_state.contract.max_iterations
                )
            };
            if let Ok(Some(latest_task)) = self.store.get_task(task_id).await
                && let Some((final_state, final_task_status, final_reason, allow_break)) =
                    reconcile_with_latest(
                        latest_task,
                        &goal_state,
                        GoalRunStatus::CircuitBroken,
                        Some(TaskStatus::PausedStandby),
                        Some(reason),
                    )
            {
                let _ = write_workspace_goal_json(&worktree, &final_state, Some(&self.host_id));
                if let Ok(envelopes) = self
                    .store
                    .commit_goal_settlement(GoalControlCommit {
                        task_id: task_id.to_owned(),
                        session_id: active_sid,
                        goal_state: final_state,
                        next_task_status: final_task_status,
                        status_change_reason: final_reason,
                        rotated: false,
                        circuit_broken: allow_break,
                        updated_at_ms: now_ms,
                    })
                    .await
                {
                    for mut env in envelopes {
                        redact_stream_event(&mut env.event, &self.redactor);
                        let _ = self.broadcast_tx.send(env);
                    }
                }
            }
            return Ok(());
        }

        // Branch C: Continue autonomous loop (with optional safe-point `>= context_rotate_percent` /handoff rotation).
        let branch_c_reason = if merge.ratchet_violated {
            merge.violation_detail.clone()
        } else {
            Some(format!(
                "第 {}/{} 轮结算完成，正在自动进入下一轮修复剩余项…",
                goal_state.current_iteration, goal_state.contract.max_iterations
            ))
        };
        let Some(latest_before_write) = self.store.get_task(task_id).await.ok().flatten() else {
            return Ok(());
        };
        let Some((reconciled_pre_c, _, _, pre_c_armed)) = reconcile_with_latest(
            latest_before_write,
            &goal_state,
            GoalRunStatus::ArmedRunning,
            None,
            branch_c_reason,
        ) else {
            return Ok(());
        };
        goal_state = reconciled_pre_c;
        let _ = write_workspace_goal_json(&worktree, &goal_state, Some(&self.host_id));

        let should_rotate = pre_c_armed
            && goal_state.contract.auto_rotate_context
            && goal_state.context_usage_pct >= f32::from(goal_state.contract.context_rotate_percent);
        let rotate_triple = task.default_triple.clone();
        let rotate_channel = task.channel_id.clone();

        // Drop exclusive write lease BEFORE calling `execute_cross_harness_handoff` so it can acquire cleanly.
        drop(write_lease);

        let mut rotated = false;
        if should_rotate && !self.is_task_running(task_id).await {
            let still_armed = self
                .store
                .get_task(task_id)
                .await
                .ok()
                .flatten()
                .and_then(|t| t.goal_state)
                .is_some_and(|g| g.status == GoalRunStatus::ArmedRunning);
            let still_no_approvals = self
                .store
                .list_pending_approvals(Some(task_id))
                .await
                .unwrap_or_default()
                .is_empty();
            if still_armed
                && still_no_approvals
                && let Ok((StreamCommandOutcome::ExecutorSwitched { .. }, _)) = self
                    .execute_cross_harness_handoff(
                        Uuid::now_v7(),
                        "host-goal-rotate",
                        task_id.to_owned(),
                        rotate_triple,
                        rotate_channel,
                        false,
                        now_ms + 1,
                        HandoffTrigger::GoalAutoContextRotation,
                    )
                    .await
            {
                rotated = true;
                goal_state.context_usage_pct = 0.0;
                if !merge.ratchet_violated {
                    goal_state.status_reason = Some(format!(
                        "上下文达 {}%，已在安全点执行 /handoff 轮转并无缝续跑",
                        goal_state.contract.context_rotate_percent
                    ));
                }
            }
        }

        let latest_sid = self
            .store
            .get_active_session(task_id, RoleSlot::Implementer)
            .await
            .ok()
            .flatten()
            .map(|s| s.session_id)
            .or(active_sid);

        let Some(latest_task_before_c) = self.store.get_task(task_id).await.ok().flatten() else {
            return Ok(());
        };
        let Some((mut final_c_state, _, _, still_armed_after_merge)) = reconcile_with_latest(
            latest_task_before_c,
            &goal_state,
            GoalRunStatus::ArmedRunning,
            None,
            goal_state.status_reason.clone(),
        ) else {
            return Ok(());
        };

        // Guard against a concurrent `Update` lowering `max_iterations` during `/handoff` rotation.
        let max_iter_breached_during_c = still_armed_after_merge
            && final_c_state.current_iteration >= final_c_state.contract.max_iterations;
        let mut commit_next_task_status: Option<TaskStatus> = None;
        let mut commit_status_reason: Option<String> = None;
        if max_iter_breached_during_c {
            let reason = format!(
                "已达到最大自主迭代轮次上限（{}/{}），Goal 2.0 已自动熔断暂停",
                final_c_state.current_iteration, final_c_state.contract.max_iterations
            );
            final_c_state.status = GoalRunStatus::CircuitBroken;
            final_c_state.status_reason = Some(reason.clone());
            commit_next_task_status = Some(TaskStatus::PausedStandby);
            commit_status_reason = Some(reason);
        }
        let _ = write_workspace_goal_json(&worktree, &final_c_state, Some(&self.host_id));

        if let Ok(envelopes) = self
            .store
            .commit_goal_settlement(GoalControlCommit {
                task_id: task_id.to_owned(),
                session_id: latest_sid,
                goal_state: final_c_state.clone(),
                next_task_status: commit_next_task_status,
                status_change_reason: commit_status_reason,
                rotated,
                circuit_broken: max_iter_breached_during_c,
                updated_at_ms: now_ms + 2,
            })
            .await
        {
            for mut env in envelopes {
                redact_stream_event(&mut env.event, &self.redactor);
                let _ = self.broadcast_tx.send(env);
            }
        }

        // Re-verify still armed, below `max_iterations`, & idle before launching the next turn.
        let ready_for_next = still_armed_after_merge
            && !max_iter_breached_during_c
            && final_c_state.current_iteration < final_c_state.contract.max_iterations
            && self
                .store
                .get_task(task_id)
                .await
                .ok()
                .flatten()
                .and_then(|t| t.goal_state)
                .is_some_and(|g| {
                    g.status == GoalRunStatus::ArmedRunning
                        && g.current_iteration < g.contract.max_iterations
                })
            && !self.is_task_running(task_id).await
            && self
                .store
                .list_pending_approvals(Some(task_id))
                .await
                .unwrap_or_default()
                .is_empty();
        if ready_for_next {
            let prompt = build_goal_continuation_prompt(
                &final_c_state,
                merge.ratchet_violated,
                merge.violation_detail.as_deref(),
                rotated,
            );
            let _ = self
                .dispatch_send_turn(SendTurnRequest {
                    cmd_id: Uuid::now_v7(),
                    client_pubkey: "host-goal-engine",
                    task_id: task_id.to_owned(),
                    role: RoleSlot::Implementer,
                    prompt,
                    mentions: Vec::new(),
                    asset_hashes: Vec::new(),
                    expected_last_turn_seq: None,
                    now_ms: now_ms + 3,
                    from_resume: false,
                })
                .await;
        }

        Ok(())
        })
    }

    async fn handle_reset_task_session(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: String,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        let task_detail = self.store.get_task(&task_id).await.ok().flatten();
        let project_id = task_detail.as_ref().map(|t| t.project_id.clone());
        let harness = task_detail
            .as_ref()
            .map(|t| t.default_triple.harness)
            .unwrap_or(self.default_triple.harness);

        // Terminal tasks (`Cancelled` / `Completed`) cannot be resurrected via `/new`
        if let Some(ref task) = task_detail
            && matches!(task.status, TaskStatus::Cancelled | TaskStatus::Completed)
        {
            let mut err = AppError::from_code(
                ErrorCode::TurnExecutionFailed,
                Some(self.host_id.clone()),
                Some(harness),
            );
            err.summary = "当前任务已处于终态，无法开启新会话".to_owned();
            return Err(err);
        }

        let new_session_id = format!("sess-{task_id}-implementer-{}", Uuid::now_v7());
        {
            let guard = self.tasks.lock().await;
            if guard.get(&task_id).is_some_and(|e| e.active.is_some()) {
                let mut err = AppError::from_code(
                    ErrorCode::TurnExecutionFailed,
                    Some(self.host_id.clone()),
                    Some(harness),
                );
                err.summary = "当前任务正在执行中，请先中断当前轮次再开启新会话".to_owned();
                return Err(err);
            }
        }

        // Check `cmd_dedup_log` idempotency BEFORE mutating active session or clearing `external_thread_id`
        let commit = self
            .store
            .commit_idempotent(
                cmd_id,
                client_pubkey,
                HostMutation::AppendEvent {
                    project_id,
                    task_id: Some(task_id.clone()),
                    session_id: Some(new_session_id.clone()),
                    ts_ms: now_ms,
                    event: DomainEvent::TaskStatusChanged {
                        status: TaskStatus::Queued,
                        reason: Some("已在当前工作区开启新会话".to_owned()),
                    },
                },
            )
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;

        match commit {
            CommitOutcome::Duplicate { result_seq } => {
                Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
            }
            CommitOutcome::Applied { envelope } => {
                {
                    let mut guard = self.tasks.lock().await;
                    let entry = guard.entry(task_id.clone()).or_default();
                    entry.external_thread_id = None;
                    entry.suspended_turn = None;
                    entry.session_id = Some(new_session_id.clone());
                }
                let _ = self
                    .store
                    .reset_active_session(&task_id, RoleSlot::Implementer, now_ms)
                    .await;

                let event_seq = envelope.event_seq;
                let _ = self.broadcast_tx.send(*envelope);
                Ok(StreamCommandOutcome::SessionReset {
                    session_id: new_session_id,
                    event_seq,
                })
            }
        }
    }

    async fn resolve_client_device_alias(&self, client_pubkey: &str) -> String {
        self.store
            .list_authorized_clients()
            .await
            .ok()
            .and_then(|clients| {
                clients
                    .into_iter()
                    .find(|c| c.client_pubkey_hex == client_pubkey)
                    .map(|c| c.device_alias)
            })
            .filter(|s| !s.trim().is_empty())
            .map(|s| self.redactor.redact_cow(&s).into_owned())
            .unwrap_or_else(|| "本机客户端".to_owned())
    }

    async fn handle_upsert_team_template(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        template: TeamTemplateDto,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        if let Some(result_seq) = self
            .store
            .find_dedup_seq(cmd_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            return Ok(StreamCommandOutcome::DuplicateIgnored { result_seq });
        }

        let validated =
            validate_and_sanitize_team_template(template, &self.redactor, Some(&self.host_id))?;

        if let Some(existing) = self
            .store
            .get_team_template(&validated.template_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
            && existing.is_builtin
        {
            return Err(AppError::from_code(
                ErrorCode::BuiltinTemplateImmutable,
                Some(self.host_id.clone()),
                None,
            ));
        }

        let template_id = validated.template_id.clone();
        let (commit, mut templates) = self
            .store
            .upsert_team_template_idempotent(cmd_id, client_pubkey, validated, now_ms)
            .await
            .map_err(|e| match e {
                cc_db::DbError::InvalidArgument(ref msg)
                    if msg.contains("BUILTIN_TEMPLATE_IMMUTABLE") =>
                {
                    AppError::from_code(
                        ErrorCode::BuiltinTemplateImmutable,
                        Some(self.host_id.clone()),
                        None,
                    )
                }
                other => other.to_app_error(Some(self.host_id.clone())),
            })?;
        for tpl in &mut templates {
            redact_team_template(tpl, &self.redactor);
        }

        match commit {
            CommitOutcome::Duplicate { result_seq } => {
                Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
            }
            CommitOutcome::Applied { mut envelope } => {
                redact_stream_event(&mut envelope.event, &self.redactor);
                let event_seq = envelope.event_seq;
                let _ = self.broadcast_tx.send(*envelope);
                Ok(StreamCommandOutcome::TeamTemplateUpserted {
                    template_id,
                    templates,
                    event_seq,
                })
            }
        }
    }

    async fn handle_delete_team_template(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        template_id: String,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        let clean_id = template_id.trim().to_owned();
        if clean_id.is_empty() {
            return Err(AppError::from_code(
                ErrorCode::InvalidTeamTemplate,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("缺少有效的团队模板 ID"));
        }

        match self
            .store
            .delete_team_template_idempotent(cmd_id, client_pubkey, clean_id.clone(), now_ms)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            DeleteTeamTemplateOutcome::Duplicate { result_seq } => {
                Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
            }
            DeleteTeamTemplateOutcome::BuiltinImmutable => Err(AppError::from_code(
                ErrorCode::BuiltinTemplateImmutable,
                Some(self.host_id.clone()),
                None,
            )),
            DeleteTeamTemplateOutcome::NotFound => Err(AppError::from_code(
                ErrorCode::InvalidTeamTemplate,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("未找到指定的团队模板，请刷新列表后重试")),
            DeleteTeamTemplateOutcome::Applied {
                mut envelope,
                mut templates,
            } => {
                redact_stream_event(&mut envelope.event, &self.redactor);
                for tpl in &mut templates {
                    redact_team_template(tpl, &self.redactor);
                }
                let event_seq = envelope.event_seq;
                let _ = self.broadcast_tx.send(*envelope);
                Ok(StreamCommandOutcome::TeamTemplateDeleted {
                    template_id: clean_id,
                    templates,
                    event_seq,
                })
            }
        }
    }

    async fn handle_decide_agents_md_sync(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: String,
        proposal_id: String,
        approved: bool,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        let clean_task_id = task_id.trim().to_owned();
        let clean_proposal_id = proposal_id.trim().to_owned();
        if clean_task_id.is_empty() || clean_proposal_id.is_empty() {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("缺少有效的任务或 AGENTS.md 提案编号"));
        }

        // Serialize AGENTS.md decisions so concurrent Device A + Device B approval converges
        // cleanly to `AlreadyDecided` instead of triggering a false `AgentsMdBaselineConflict` (`S-25` §4.2).
        let _decision_guard = self.agents_md_decision_lock.lock().await;

        if let Some(result_seq) = self
            .store
            .find_dedup_seq(cmd_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            return Ok(StreamCommandOutcome::DuplicateIgnored { result_seq });
        }

        let Some(task) = self
            .store
            .get_task(&clean_task_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        else {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("目标任务不存在，请同步最新状态"));
        };
        if matches!(task.status, TaskStatus::Completed | TaskStatus::Cancelled) {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("已完结任务不可操作历史 AGENTS.md 规则同步提案"));
        }

        let orch = self
            .store
            .get_task_orchestration_state(&clean_task_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
            .unwrap_or_default();
        let Some(proposal) = orch
            .agents_md_proposals
            .iter()
            .find(|p| p.proposal_id == clean_proposal_id)
            .cloned()
        else {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("未找到对应的 AGENTS.md 规则同步提案，请同步最新状态"));
        };

        if proposal.status != PlanDecisionStatus::PendingApproval {
            let seq = self
                .store
                .record_converged_dedup(cmd_id, client_pubkey, &clean_task_id, now_ms)
                .await
                .unwrap_or(0);
            return Ok(StreamCommandOutcome::AgentsMdSyncDecided {
                task_id: clean_task_id,
                proposal_id: clean_proposal_id,
                approved: proposal.status == PlanDecisionStatus::Approved,
                event_seq: seq,
            });
        }

        let worktree = self.resolve_task_worktree(&task).await;
        if approved {
            apply_approved_agents_md_proposal(
                &worktree,
                &proposal,
                &self.redactor,
                Some(&self.host_id),
            )?;
        }

        let decided_by = self.resolve_client_device_alias(client_pubkey).await;
        match self
            .store
            .commit_agents_md_decision_idempotent(
                cmd_id,
                client_pubkey,
                AgentsMdDecisionCommit {
                    task_id: clean_task_id.clone(),
                    proposal_id: clean_proposal_id.clone(),
                    approved,
                    decided_by,
                    decided_at_ms: now_ms,
                },
            )
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            AgentsMdDecisionOutcome::Duplicate { result_seq } => {
                Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
            }
            AgentsMdDecisionOutcome::AlreadyDecided { proposal: decided } => {
                let seq = self
                    .store
                    .record_converged_dedup(cmd_id, client_pubkey, &clean_task_id, now_ms)
                    .await
                    .unwrap_or(0);
                Ok(StreamCommandOutcome::AgentsMdSyncDecided {
                    task_id: clean_task_id,
                    proposal_id: clean_proposal_id,
                    approved: decided.status == PlanDecisionStatus::Approved,
                    event_seq: seq,
                })
            }
            AgentsMdDecisionOutcome::NotFound => Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("未找到对应的 AGENTS.md 规则同步提案")),
            AgentsMdDecisionOutcome::TaskTerminal => Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("已完结任务不可操作 AGENTS.md 提案")),
            AgentsMdDecisionOutcome::Applied { envelopes, .. } => {
                let event_seq = envelopes.last().map(|e| e.event_seq).unwrap_or(0);
                for mut env in envelopes {
                    redact_stream_event(&mut env.event, &self.redactor);
                    let _ = self.broadcast_tx.send(env);
                }
                if approved {
                    // Refresh `LineageBridge` rule anchor `"AGENTS.md"` on all task sessions (`S-25` §一 #3).
                    if let Ok(sessions) = self.store.list_task_sessions(&clean_task_id).await {
                        for sess in sessions {
                            let mut lineage =
                                SessionLineageEnvelope::from_json_str(&sess.lineage_bridge_json);
                            if !lineage.rule_anchors.iter().any(|a| a == "AGENTS.md") {
                                lineage.rule_anchors.push("AGENTS.md".to_owned());
                                lineage.rule_anchors.sort();
                            }
                            if let Ok(json_str) = lineage.to_json_string() {
                                let _ = self
                                    .store
                                    .update_session_lineage_bridge(
                                        &sess.session_id,
                                        &json_str,
                                        now_ms,
                                    )
                                    .await;
                            }
                        }
                    }
                }
                Ok(StreamCommandOutcome::AgentsMdSyncDecided {
                    task_id: clean_task_id,
                    proposal_id: clean_proposal_id,
                    approved,
                    event_seq,
                })
            }
        }
    }

    async fn build_updated_roles_snapshot(
        &self,
        task_id: &str,
        role: &RoleSlot,
        resolved_triple: ExecutorTriple,
        permission_level: PermissionLevel,
        context_usage_pct: Option<f32>,
        now_ms: i64,
    ) -> Vec<RoleSessionRuntimeSummary> {
        let mut roles = self
            .store
            .get_task_orchestration_state(task_id)
            .await
            .ok()
            .flatten()
            .map(|o| o.roles)
            .unwrap_or_default();
        let role_key = format_role_slot_str(role);
        let (active_process, waiting_write_lease) = {
            let guard = self.team_runtime.lock().await;
            let rt = guard.get(task_id);
            let active = rt
                .and_then(|r| r.active_role_counts.get(&role_key))
                .copied()
                .unwrap_or(0)
                > 0;
            let waiting = rt
                .and_then(|r| r.waiting_write_role_counts.get(&role_key))
                .copied()
                .unwrap_or(0)
                > 0;
            (active, waiting)
        };
        let eff_perm = if is_forced_readonly_role(role) {
            PermissionLevel::ReadOnly
        } else {
            permission_level
        };
        if let Some(existing) = roles.iter_mut().find(|r| &r.role == role) {
            existing.resolved_triple = resolved_triple;
            existing.permission_level = eff_perm;
            existing.active_process = active_process;
            existing.waiting_write_lease = waiting_write_lease;
            if let Some(pct) = context_usage_pct {
                existing.context_usage_pct = pct;
            }
            existing.updated_at_ms = now_ms;
        } else {
            roles.push(RoleSessionRuntimeSummary {
                role: role.clone(),
                resolved_triple,
                permission_level: eff_perm,
                active_process,
                waiting_write_lease,
                context_usage_pct: context_usage_pct.unwrap_or(0.0),
                updated_at_ms: now_ms,
            });
        }
        roles
    }

    #[allow(clippy::too_many_arguments)]
    async fn publish_role_runtime_snapshot(
        &self,
        task_id: &str,
        session_id: Option<String>,
        role: &RoleSlot,
        resolved_triple: ExecutorTriple,
        permission_level: PermissionLevel,
        context_usage_pct: Option<f32>,
        now_ms: i64,
    ) {
        let roles = self
            .build_updated_roles_snapshot(
                task_id,
                role,
                resolved_triple,
                permission_level,
                context_usage_pct,
                now_ms,
            )
            .await;
        if let Ok((_, envelopes)) = self
            .store
            .commit_team_topology_update(TeamTopologyCommit {
                task_id: task_id.to_owned(),
                session_id,
                template_fallback: None,
                roles: Some(roles),
                upsert_subtasks: Vec::new(),
                step_status_updates: Vec::new(),
                next_task_status: None,
                supervisor: None,
                updated_at_ms: now_ms,
            })
            .await
        {
            for mut env in envelopes {
                redact_stream_event(&mut env.event, &self.redactor);
                let _ = self.broadcast_tx.send(env);
            }
        }
    }

    async fn handle_trigger_supervisor_now(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: String,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        if let Some(result_seq) = self
            .store
            .find_dedup_seq(cmd_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            return Ok(StreamCommandOutcome::DuplicateIgnored { result_seq });
        }

        let clean_task_id = task_id.trim().to_owned();
        let Some(task) = self
            .store
            .get_task(&clean_task_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        else {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("目标任务不存在，无法唤醒监督巡检"));
        };
        if matches!(task.status, TaskStatus::Completed | TaskStatus::Cancelled) {
            return Err(AppError::from_code(
                ErrorCode::TaskAlreadyIdle,
                Some(self.host_id.clone()),
                Some(task.default_triple.harness),
            )
            .with_summary("当前任务已结束，无需唤醒监督巡检"));
        }
        let has_team = self
            .store
            .get_task_orchestration_state(&clean_task_id)
            .await
            .ok()
            .flatten()
            .and_then(|o| o.template)
            .is_some();
        if !has_team {
            return Err(AppError::from_code(
                ErrorCode::InvalidTeamTemplate,
                Some(self.host_id.clone()),
                Some(task.default_triple.harness),
            )
            .with_summary("当前任务未绑定团队模板，无法唤醒独立只读监督者"));
        }

        let ts_ms = self.supervisor_clock.now_ms().max(now_ms);
        let coalesced = self
            .enqueue_supervisor_wakeup(
                &clean_task_id,
                SupervisorTrigger::Event,
                "用户主动请求立即唤醒只读监督巡检".to_owned(),
                ts_ms,
            )
            .await;

        let event_seq = self
            .store
            .record_converged_dedup(cmd_id, client_pubkey, &clean_task_id, ts_ms)
            .await
            .unwrap_or(0);

        Ok(StreamCommandOutcome::SupervisorTriggered {
            task_id: clean_task_id,
            coalesced,
            event_seq,
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn handle_resolve_supervisor_escalation(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: String,
        escalation_id: String,
        steer_prompt: Option<String>,
        pause_task: bool,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        let clean_task_id = task_id.trim().to_owned();
        let clean_esc_id = escalation_id.trim().to_owned();
        if clean_task_id.is_empty() || clean_esc_id.is_empty() {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("升级告警参数不完整，无法处置告警"));
        }

        let outcome = self
            .store
            .commit_resolve_supervisor_escalation_idempotent(
                cmd_id,
                client_pubkey,
                ResolveSupervisorEscalationCommit {
                    task_id: clean_task_id.clone(),
                    escalation_id: clean_esc_id.clone(),
                    pause_task,
                    resolved_at_ms: now_ms,
                },
            )
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;

        match outcome {
            ResolveSupervisorEscalationOutcome::Duplicate { result_seq } => {
                Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
            }
            ResolveSupervisorEscalationOutcome::NotFound => Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("未找到对应的监督升级告警记录")),
            ResolveSupervisorEscalationOutcome::TaskTerminal => Err(AppError::from_code(
                ErrorCode::TaskAlreadyIdle,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("当前任务已终结，无需再处置历史升级告警")),
            ResolveSupervisorEscalationOutcome::AlreadyResolved { topology, .. } => {
                // Dual-device calm idempotent convergence (`S-26` §4.2 Row 2):
                // another terminal already handled this escalation; converge cleanly with zero error.
                let dedup_seq = self
                    .store
                    .record_converged_dedup(cmd_id, client_pubkey, &clean_task_id, now_ms)
                    .await
                    .unwrap_or(0);
                if let Some(mut topo) = topology {
                    redact_team_topology(&mut topo, &self.redactor);
                    if let Ok(envs) = self
                        .store
                        .append_system_events(vec![NewHostEvent {
                            project_id: self
                                .store
                                .get_task(&clean_task_id)
                                .await
                                .ok()
                                .flatten()
                                .map(|t| t.project_id),
                            task_id: Some(clean_task_id.clone()),
                            session_id: None,
                            ts_ms: now_ms,
                            causality_cmd_id: Some(cmd_id),
                            event: DomainEvent::TeamTopologyUpdated { topology: topo },
                        }])
                        .await
                    {
                        for env in envs {
                            let _ = self.broadcast_tx.send(env);
                        }
                    }
                }
                Ok(StreamCommandOutcome::SupervisorEscalationResolved {
                    task_id: clean_task_id,
                    escalation_id: clean_esc_id,
                    paused_task: false,
                    steered: false,
                    already_resolved: true,
                    event_seq: dedup_seq,
                })
            }
            ResolveSupervisorEscalationOutcome::Applied { envelopes, .. } => {
                let event_seq = envelopes.last().map(|e| e.event_seq).unwrap_or(0);
                for mut env in envelopes {
                    redact_stream_event(&mut env.event, &self.redactor);
                    let _ = self.broadcast_tx.send(env);
                }

                if pause_task {
                    // Safely pause any running turn without deleting dirty files (`S-26` §4.1).
                    let _ = self.handle_interrupt_task(&clean_task_id).await;
                    return Ok(StreamCommandOutcome::SupervisorEscalationResolved {
                        task_id: clean_task_id,
                        escalation_id: clean_esc_id,
                        paused_task: true,
                        steered: false,
                        already_resolved: false,
                        event_seq,
                    });
                }

                let mut steered = false;
                if let Some(raw_prompt) = steer_prompt {
                    let clean_prompt = self.redactor.redact_cow(raw_prompt.trim()).into_owned();
                    if !clean_prompt.is_empty() {
                        if self.is_task_running(&clean_task_id).await {
                            if self
                                .handle_steer_turn(&clean_task_id, clean_prompt, false)
                                .await
                                .is_ok()
                            {
                                steered = true;
                            }
                        } else {
                            let follow_cmd_id = Uuid::now_v7();
                            if self
                                .handle_send_turn(
                                    follow_cmd_id,
                                    client_pubkey,
                                    clean_task_id.clone(),
                                    clean_prompt,
                                    Vec::new(),
                                    Vec::new(),
                                    None,
                                    now_ms + 1,
                                )
                                .await
                                .is_ok()
                            {
                                steered = true;
                            }
                        }
                    }
                }

                Ok(StreamCommandOutcome::SupervisorEscalationResolved {
                    task_id: clean_task_id,
                    escalation_id: clean_esc_id,
                    paused_task: false,
                    steered,
                    already_resolved: false,
                    event_seq,
                })
            }
        }
    }

    /// Enqueues a `(trigger, digest)` onto the `(task_id, RoleSlot::Supervisor)` Single-Flight lock (`S-26` §一 #2).
    /// Returns `true` if coalesced into an already-running supervisor flight without spawning a 2nd process.
    pub async fn enqueue_supervisor_wakeup(
        &self,
        task_id: &str,
        trigger: SupervisorTrigger,
        digest: String,
        now_ms: i64,
    ) -> bool {
        let clean_digest = self.redactor.redact_cow(digest.trim()).into_owned();
        let (should_spawn, pending_len) = {
            let mut rt_map = self.team_runtime.lock().await;
            let rt = rt_map.entry(task_id.to_owned()).or_default();
            rt.supervisor_pending_digest.push((trigger, clean_digest));
            let len = rt.supervisor_pending_digest.len() as u32;
            if rt.supervisor_in_flight {
                (false, len)
            } else {
                rt.supervisor_in_flight = true;
                (true, len)
            }
        };

        if !should_spawn {
            // Update `coalesced_pending_triggers` immediately so UI displays the Single-Flight coalescing indicator.
            if let Ok(Some(orch)) = self.store.get_task_orchestration_state(task_id).await
                && let Some(mut sup) = orch.supervisor
            {
                sup.active_flight = true;
                sup.zero_resident_process = false;
                sup.coalesced_pending_triggers = pending_len;
                if let Ok((_, _, envs)) = self
                    .store
                    .commit_supervisor_patrol_event(SupervisorPatrolCommit {
                        task_id: task_id.to_owned(),
                        session_id: None,
                        template_fallback: None,
                        supervisor: sup,
                        role_update: None,
                        emit_note: None,
                        updated_at_ms: now_ms,
                    })
                    .await
                {
                    for mut env in envs {
                        redact_stream_event(&mut env.event, &self.redactor);
                        let _ = self.broadcast_tx.send(env);
                    }
                }
            }
            return true;
        }

        self.spawn_supervisor_single_flight_loop(task_id.to_owned(), now_ms);
        false
    }

    fn spawn_supervisor_single_flight_loop(&self, task_id: String, start_ms: i64) {
        let pump = self.clone();
        tokio::spawn(async move {
            let mut ts = start_ms;
            loop {
                let batch = {
                    let mut rt_map = pump.team_runtime.lock().await;
                    let rt = rt_map.entry(task_id.clone()).or_default();
                    if rt.supervisor_pending_digest.is_empty() {
                        rt.supervisor_in_flight = false;
                        return;
                    }
                    rt.supervisor_wakeup_count = rt.supervisor_wakeup_count.saturating_add(1);
                    rt.supervisor_recorded_note_in_flight = false;
                    std::mem::take(&mut rt.supervisor_pending_digest)
                };

                let Some(task) = pump.store.get_task(&task_id).await.ok().flatten() else {
                    let mut rt_map = pump.team_runtime.lock().await;
                    if let Some(rt) = rt_map.get_mut(&task_id) {
                        rt.supervisor_in_flight = false;
                    }
                    return;
                };
                if matches!(task.status, TaskStatus::Completed | TaskStatus::Cancelled) {
                    let mut rt_map = pump.team_runtime.lock().await;
                    if let Some(rt) = rt_map.get_mut(&task_id) {
                        rt.supervisor_in_flight = false;
                    }
                    return;
                }

                let orch_state = pump
                    .store
                    .get_task_orchestration_state(&task_id)
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                let template = orch_state.template.clone().unwrap_or_else(|| {
                    builtin_team_templates()
                        .into_iter()
                        .next()
                        .unwrap_or(TeamTemplateDto {
                            template_id: cc_protocol::BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID.to_owned(),
                            name: "旗舰 5 角色团队".to_owned(),
                            bindings: Vec::new(),
                            is_builtin: true,
                            updated_at_ms: 0,
                        })
                });
                let settings = pump
                    .store
                    .get_effective_settings()
                    .await
                    .unwrap_or_else(|_| fallback_effective_settings(&pump.host_id));
                let quotas: Vec<QuotaSnapshotDto> = pump
                    .store
                    .list_quota_snapshots()
                    .await
                    .unwrap_or_default()
                    .into_iter()
                    .map(QuotaSnapshotDto::from)
                    .collect();
                let doctor = pump.store.get_host_doctor_report().await.ok().flatten();
                let now_clock = pump.supervisor_clock.now_ms().max(ts);
                ts = now_clock;

                let policy = compute_supervisor_schedule_policy(
                    &task,
                    &template,
                    &quotas,
                    &settings,
                    doctor.as_ref(),
                    ts,
                );
                let resolved = policy.resolved_target.clone();
                // Priority pick across coalesced batch: Stall20m > Event > Periodic15m.
                let primary_trigger = if batch.iter().any(|(t, _)| *t == SupervisorTrigger::Stall20m)
                {
                    SupervisorTrigger::Stall20m
                } else if batch.iter().any(|(t, _)| *t == SupervisorTrigger::Event) {
                    SupervisorTrigger::Event
                } else {
                    SupervisorTrigger::Periodic15m
                };

                let worktree = pump.resolve_task_worktree(&task).await;
                let existing_sess = pump
                    .store
                    .get_active_session(&task_id, RoleSlot::Supervisor)
                    .await
                    .ok()
                    .flatten();
                let session_id = existing_sess
                    .as_ref()
                    .map(|s| s.session_id.clone())
                    .unwrap_or_else(|| format!("sess-{task_id}-supervisor"));
                let prev_ext_thread = existing_sess
                    .as_ref()
                    .and_then(|s| s.external_thread_id.clone());
                let prev_lineage = existing_sess
                    .as_ref()
                    .map(|s| s.lineage_bridge_json.clone())
                    .unwrap_or_else(|| "{}".to_owned());

                // Supervisor strictly acquires `SharedReader` lease (NEVER blocks `ExclusiveWriter` indefinitely and NEVER writes source code).
                let read_lease = pump.leases.acquire_shared_reader(&task_id).await;
                let next_turn_seq = {
                    let mut guard = pump.tasks.lock().await;
                    let entry = guard.entry(task_id.clone()).or_default();
                    entry.last_turn_seq = entry.last_turn_seq.max(task.last_turn_seq) + 1;
                    entry.last_turn_seq
                };

                {
                    let mut rt_map = pump.team_runtime.lock().await;
                    let rt = rt_map.entry(task_id.clone()).or_default();
                    let active_now = {
                        let cnt = rt.active_role_counts.entry("supervisor".to_owned()).or_insert(0);
                        *cnt += 1;
                        *cnt
                    };
                    if active_now > rt.supervisor_peak_active_procs {
                        rt.supervisor_peak_active_procs = active_now;
                    }
                    rt.supervisor_last_effective_effort = Some(resolved.triple.effort);
                    rt.supervisor_last_periodic_anchor_ms = Some(ts);
                }

                let (_, pre_prog_seq, pre_prog_ts_opt) = pump
                    .store
                    .get_task_progress_watermark(&task_id)
                    .await
                    .unwrap_or((0, 0, None));
                let pre_stall_deadline =
                    matches!(task.status, TaskStatus::Running | TaskStatus::Planning).then(|| {
                        pre_prog_ts_opt
                            .unwrap_or(task.created_at_ms)
                            .saturating_add(SUPERVISOR_STALL_WATCHDOG_MS)
                    });
                let mut active_sup_snap = orch_state.supervisor.clone().unwrap_or(
                    SupervisorStatusSnapshot {
                        active_flight: true,
                        zero_resident_process: false,
                        last_inspected_event_seq: pre_prog_seq,
                        last_wakeup_at_ms: Some(ts),
                        next_periodic_check_at_ms: Some(ts.saturating_add(policy.periodic_interval_ms)),
                        stall_deadline_at_ms: pre_stall_deadline,
                        shared_quota_throttled: policy.shared_quota_throttled,
                        coalesced_pending_triggers: 0,
                        active_escalation: None,
                        recent_notes: Vec::new(),
                    },
                );
                active_sup_snap.active_flight = true;
                active_sup_snap.zero_resident_process = false;
                active_sup_snap.last_wakeup_at_ms = Some(ts);
                active_sup_snap.shared_quota_throttled = policy.shared_quota_throttled;
                active_sup_snap.coalesced_pending_triggers = 0;
                active_sup_snap.next_periodic_check_at_ms =
                    Some(ts.saturating_add(policy.periodic_interval_ms));
                active_sup_snap.stall_deadline_at_ms = pre_stall_deadline.map(|from_prog| {
                    active_sup_snap
                        .stall_deadline_at_ms
                        .map_or(from_prog, |prev| prev.max(from_prog))
                });
                let active_role_row = RoleSessionRuntimeSummary {
                    role: RoleSlot::Supervisor,
                    resolved_triple: resolved.triple.clone(),
                    permission_level: PermissionLevel::ReadOnly,
                    active_process: true,
                    waiting_write_lease: false,
                    context_usage_pct: existing_sess
                        .as_ref()
                        .map(|s| s.context_usage_pct)
                        .unwrap_or(0.0),
                    updated_at_ms: ts,
                };
                if let Ok((_, _, envs)) = pump
                    .store
                    .commit_supervisor_patrol_event(SupervisorPatrolCommit {
                        task_id: task_id.clone(),
                        session_id: Some(session_id.clone()),
                        template_fallback: Some(template.clone()),
                        supervisor: active_sup_snap,
                        role_update: Some(active_role_row),
                        emit_note: None,
                        updated_at_ms: ts,
                    })
                    .await
                {
                    for mut env in envs {
                        redact_stream_event(&mut env.event, &pump.redactor);
                        let _ = pump.broadcast_tx.send(env);
                    }
                }

                let wakeup_prompt = pump
                    .redactor
                    .redact_cow(&format!(
                        "[Supervisor Stateless ReadOnly Wakeup · trigger={:?}]\n{}",
                        primary_trigger,
                        batch
                            .iter()
                            .map(|(trig, line)| format!("- [{trig:?}] {line}"))
                            .collect::<Vec<_>>()
                            .join("\n")
                    ))
                    .into_owned();
                let _ = pump
                    .store
                    .upsert_session(StoredSessionRecord {
                        session_id: session_id.clone(),
                        task_id: task_id.clone(),
                        role_slot: RoleSlot::Supervisor,
                        session_kind: "managed".to_owned(),
                        triple: resolved.triple.clone(),
                        channel_id: resolved.channel_id.clone(),
                        permission_level: PermissionLevel::ReadOnly,
                        external_thread_id: prev_ext_thread.clone(),
                        context_usage_pct: existing_sess
                            .as_ref()
                            .map(|s| s.context_usage_pct)
                            .unwrap_or(0.0),
                        lineage_bridge_json: prev_lineage.clone(),
                        switched_from_id: None,
                        switched_to_id: None,
                        status: "active".to_owned(),
                        updated_at_ms: ts,
                    })
                    .await;

                let mcp_stdio = pump
                    .ensure_task_mcp_stdio_config(
                        &task_id,
                        RoleSlot::Supervisor,
                        worktree.clone(),
                        Some(session_id.clone()),
                    )
                    .await;
                let readonly_handler: Arc<dyn TurnApprovalHandler> = Arc::new(
                    ReadOnlyEnforcingApprovalHandler::new(
                        RoleSlot::Supervisor,
                        Some(Arc::clone(&pump.approvals) as Arc<dyn TurnApprovalHandler>),
                    ),
                );
                let spec = TurnSpec {
                    host_id: pump.host_id.clone(),
                    task_id: task_id.clone(),
                    session_id: session_id.clone(),
                    turn_seq: next_turn_seq,
                    role: RoleSlot::Supervisor,
                    triple: resolved.triple.clone(),
                    channel_id: resolved.channel_id.clone(),
                    permission_level: PermissionLevel::ReadOnly,
                    worktree_path: worktree.clone(),
                    prompt: wakeup_prompt,
                    mentions: Vec::new(),
                    asset_hashes: Vec::new(),
                    expanded_context: None,
                    image_attachments: Vec::new(),
                    external_thread_id: prev_ext_thread.clone(),
                    project_safe_commands: Vec::new(),
                    session_trust_rules: Vec::new(),
                    approval_handler: Some(readonly_handler),
                    mcp_stdio,
                };

                let (event_tx, mut event_rx) = mpsc::channel::<DomainEvent>(64);
                let (_steer_tx, steer_rx) = mpsc::channel::<MidTurnSteerSignal>(8);
                let cancel = AdapterCancelToken::new();
                let fwd_handle = tokio::spawn(async move {
                    let mut final_msg = None::<String>;
                    while let Some(ev) = event_rx.recv().await {
                        if let DomainEvent::MessageCompleted { full_text, .. } = ev {
                            final_msg = Some(full_text);
                        }
                    }
                    final_msg
                });

                let outcome = pump.adapter.run_turn(spec, event_tx, steer_rx, cancel).await;
                let final_msg = fwd_handle.await.ok().flatten();
                let finish_ts = pump.supervisor_clock.now_ms().max(ts + 1);
                ts = finish_ts;

                let (next_ext, ctx_pct) = match outcome {
                    Ok(TurnOutcome::Completed {
                        context_usage_pct,
                        external_thread_id,
                        ..
                    }) => (external_thread_id.or(prev_ext_thread), context_usage_pct),
                    Ok(TurnOutcome::Failed {
                        external_thread_id, ..
                    })
                    | Ok(TurnOutcome::Hibernated {
                        external_thread_id, ..
                    }) => (external_thread_id.or(prev_ext_thread), 0.0),
                    _ => (prev_ext_thread, 0.0),
                };

                // Immediately mark supervisor session idle & drop SharedReader lease (`zero_resident_process = true`).
                let _ = pump
                    .store
                    .upsert_session(StoredSessionRecord {
                        session_id: session_id.clone(),
                        task_id: task_id.clone(),
                        role_slot: RoleSlot::Supervisor,
                        session_kind: "managed".to_owned(),
                        triple: resolved.triple.clone(),
                        channel_id: resolved.channel_id.clone(),
                        permission_level: PermissionLevel::ReadOnly,
                        external_thread_id: next_ext,
                        context_usage_pct: ctx_pct,
                        lineage_bridge_json: prev_lineage,
                        switched_from_id: None,
                        switched_to_id: None,
                        status: "idle".to_owned(),
                        updated_at_ms: ts,
                    })
                    .await;
                drop(read_lease);

                let (recorded_explicit_note, pending_after) = {
                    let mut rt_map = pump.team_runtime.lock().await;
                    if let Some(rt) = rt_map.get_mut(&task_id) {
                        if let Some(cnt) = rt.active_role_counts.get_mut("supervisor") {
                            *cnt = cnt.saturating_sub(1);
                        }
                        (
                            rt.supervisor_recorded_note_in_flight,
                            rt.supervisor_pending_digest.len() as u32,
                        )
                    } else {
                        (false, 0)
                    }
                };

                // Refresh latest orchestration state, task status, & progress watermark AFTER turn completion.
                let latest_orch = pump
                    .store
                    .get_task_orchestration_state(&task_id)
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                let latest_task_status = pump
                    .store
                    .get_task(&task_id)
                    .await
                    .ok()
                    .flatten()
                    .map(|t| t.status)
                    .unwrap_or(task.status);
                let (_, post_prog_seq, post_prog_ts_opt) = pump
                    .store
                    .get_task_progress_watermark(&task_id)
                    .await
                    .unwrap_or((0, pre_prog_seq, pre_prog_ts_opt));
                let post_stall_deadline =
                    matches!(latest_task_status, TaskStatus::Running | TaskStatus::Planning).then(
                        || {
                            post_prog_ts_opt
                                .unwrap_or(task.created_at_ms)
                                .saturating_add(SUPERVISOR_STALL_WATCHDOG_MS)
                        },
                    );

                let mut idle_sup_snap = latest_orch.supervisor.unwrap_or(SupervisorStatusSnapshot {
                    active_flight: false,
                    zero_resident_process: true,
                    last_inspected_event_seq: post_prog_seq,
                    last_wakeup_at_ms: Some(ts),
                    next_periodic_check_at_ms: Some(ts.saturating_add(policy.periodic_interval_ms)),
                    stall_deadline_at_ms: post_stall_deadline,
                    shared_quota_throttled: policy.shared_quota_throttled,
                    coalesced_pending_triggers: pending_after,
                    active_escalation: None,
                    recent_notes: Vec::new(),
                });
                idle_sup_snap.active_flight = pending_after > 0;
                idle_sup_snap.zero_resident_process = pending_after == 0;
                idle_sup_snap.last_inspected_event_seq =
                    idle_sup_snap.last_inspected_event_seq.max(post_prog_seq);
                idle_sup_snap.last_wakeup_at_ms = Some(ts);
                idle_sup_snap.next_periodic_check_at_ms =
                    Some(ts.saturating_add(policy.periodic_interval_ms));
                idle_sup_snap.stall_deadline_at_ms = post_stall_deadline.map(|from_prog| {
                    idle_sup_snap
                        .stall_deadline_at_ms
                        .map_or(from_prog, |prev| prev.max(from_prog))
                });
                idle_sup_snap.shared_quota_throttled = policy.shared_quota_throttled;
                idle_sup_snap.coalesced_pending_triggers = pending_after;

                let mut auto_emit_note = None;
                if !recorded_explicit_note {
                    let raw_summary = final_msg.unwrap_or_else(|| {
                        batch
                            .iter()
                            .map(|(_, s)| s.as_str())
                            .collect::<Vec<_>>()
                            .join("；")
                    });
                    let clean_summary: String = pump
                        .redactor
                        .redact_cow(raw_summary.trim())
                        .chars()
                        .take(SUPERVISOR_MAX_SUMMARY_CHARS)
                        .collect();
                    let note_summary = if clean_summary.is_empty() {
                        "无状态只读巡检完成，未发现阻塞异常，已释放监督进程。".to_owned()
                    } else {
                        clean_summary
                    };
                    let _ = append_supervisor_markdown_entry(
                        &worktree,
                        primary_trigger,
                        &RoleSlot::Supervisor,
                        false,
                        &note_summary,
                        None,
                        ts,
                        &pump.redactor,
                    );
                    let note_entry = SupervisorNoteEntry {
                        note_id: format!("sn-{}", Uuid::now_v7().simple()),
                        trigger: primary_trigger,
                        summary: note_summary.clone(),
                        escalated: false,
                        created_at_ms: ts,
                    };
                    idle_sup_snap.recent_notes.push(note_entry);
                    if idle_sup_snap.recent_notes.len() > SUPERVISOR_MAX_RECENT_NOTES {
                        let excess = idle_sup_snap.recent_notes.len() - SUPERVISOR_MAX_RECENT_NOTES;
                        idle_sup_snap.recent_notes.drain(0..excess);
                    }
                    auto_emit_note = Some((primary_trigger, note_summary, false, None));
                }

                let idle_role_row = RoleSessionRuntimeSummary {
                    role: RoleSlot::Supervisor,
                    resolved_triple: resolved.triple,
                    permission_level: PermissionLevel::ReadOnly,
                    active_process: false,
                    waiting_write_lease: false,
                    context_usage_pct: ctx_pct,
                    updated_at_ms: ts,
                };
                if let Ok((_, _, envs)) = pump
                    .store
                    .commit_supervisor_patrol_event(SupervisorPatrolCommit {
                        task_id: task_id.clone(),
                        session_id: Some(session_id),
                        template_fallback: None,
                        supervisor: idle_sup_snap,
                        role_update: Some(idle_role_row),
                        emit_note: auto_emit_note,
                        updated_at_ms: ts,
                    })
                    .await
                {
                    for mut env in envs {
                        redact_stream_event(&mut env.event, &pump.redactor);
                        let _ = pump.broadcast_tx.send(env);
                    }
                }
                ts += 1;
            }
        });
    }

    async fn enqueue_orchestrator_wakeup(&self, task_id: &str, notification: String, now_ms: i64) {
        let clean_note = self.redactor.redact_cow(&notification).into_owned();
        let should_spawn = {
            let mut rt_map = self.team_runtime.lock().await;
            let rt = rt_map.entry(task_id.to_owned()).or_default();
            rt.pending_orchestrator_notifications.push(clean_note);
            if rt.orchestrator_running {
                false
            } else {
                rt.orchestrator_running = true;
                true
            }
        };
        if should_spawn {
            self.spawn_orchestrator_wakeup_loop(task_id.to_owned(), now_ms);
        }
    }

    fn spawn_orchestrator_wakeup_loop(&self, task_id: String, start_ms: i64) {
        let pump = self.clone();
        tokio::spawn(async move {
            let mut ts = start_ms;
            loop {
                let batch = {
                    let mut rt_map = pump.team_runtime.lock().await;
                    let rt = rt_map.entry(task_id.clone()).or_default();
                    if rt.pending_orchestrator_notifications.is_empty() {
                        rt.orchestrator_running = false;
                        return;
                    }
                    rt.orchestrator_wakeup_count = rt.orchestrator_wakeup_count.saturating_add(1);
                    std::mem::take(&mut rt.pending_orchestrator_notifications)
                };

                let Some(task) = pump.store.get_task(&task_id).await.ok().flatten() else {
                    let mut rt_map = pump.team_runtime.lock().await;
                    if let Some(rt) = rt_map.get_mut(&task_id) {
                        rt.orchestrator_running = false;
                    }
                    return;
                };
                if matches!(task.status, TaskStatus::Completed | TaskStatus::Cancelled) {
                    let mut rt_map = pump.team_runtime.lock().await;
                    if let Some(rt) = rt_map.get_mut(&task_id) {
                        rt.orchestrator_running = false;
                    }
                    return;
                }

                let orch_state = pump
                    .store
                    .get_task_orchestration_state(&task_id)
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                let template = orch_state.template.clone().unwrap_or_else(|| {
                    builtin_team_templates()
                        .into_iter()
                        .next()
                        .unwrap_or(TeamTemplateDto {
                            template_id: cc_protocol::BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID.to_owned(),
                            name: "旗舰 5 角色团队".to_owned(),
                            bindings: Vec::new(),
                            is_builtin: true,
                            updated_at_ms: 0,
                        })
                });
                let settings = pump
                    .store
                    .get_effective_settings()
                    .await
                    .unwrap_or_else(|_| fallback_effective_settings(&pump.host_id));
                let quotas: Vec<QuotaSnapshotDto> = pump
                    .store
                    .list_quota_snapshots()
                    .await
                    .unwrap_or_default()
                    .into_iter()
                    .map(|q| QuotaSnapshotDto {
                        harness: q.harness,
                        channel_id: q.channel_id,
                        usage_pct: q.usage_pct,
                        health: q.health,
                        resets_at_ms: q.resets_at_ms,
                        updated_at_ms: q.updated_at_ms,
                    })
                    .collect();
                let doctor = pump.store.get_host_doctor_report().await.ok().flatten();
                let resolved = resolve_role_execution_target(
                    &RoleSlot::Orchestrator,
                    &template,
                    task.permission_level,
                    &quotas,
                    &settings,
                    doctor.as_ref(),
                    ts,
                );

                let worktree = pump.resolve_task_worktree(&task).await;
                let existing_sess = pump
                    .store
                    .get_active_session(&task_id, RoleSlot::Orchestrator)
                    .await
                    .ok()
                    .flatten();
                let session_id = existing_sess
                    .as_ref()
                    .map(|s| s.session_id.clone())
                    .unwrap_or_else(|| format!("sess-{task_id}-orchestrator"));
                let prev_ext_thread = existing_sess
                    .as_ref()
                    .and_then(|s| s.external_thread_id.clone());
                let prev_lineage = existing_sess
                    .as_ref()
                    .map(|s| s.lineage_bridge_json.clone())
                    .unwrap_or_else(|| "{}".to_owned());

                let read_lease = pump.leases.acquire_shared_reader(&task_id).await;
                let next_turn_seq = {
                    let mut guard = pump.tasks.lock().await;
                    let entry = guard.entry(task_id.clone()).or_default();
                    entry.last_turn_seq = entry.last_turn_seq.max(task.last_turn_seq) + 1;
                    entry.last_turn_seq
                };

                {
                    let mut rt_map = pump.team_runtime.lock().await;
                    let rt = rt_map.entry(task_id.clone()).or_default();
                    *rt.active_role_counts
                        .entry("orchestrator".to_owned())
                        .or_insert(0) += 1;
                }
                pump.publish_role_runtime_snapshot(
                    &task_id,
                    Some(session_id.clone()),
                    &RoleSlot::Orchestrator,
                    resolved.triple.clone(),
                    resolved.permission_level,
                    None,
                    ts,
                )
                .await;

                let wakeup_prompt = pump
                    .redactor
                    .redact_cow(&format!(
                        "[Orchestrator Stateless Wakeup]\n{}",
                        batch
                            .iter()
                            .map(|line| format!("- {line}"))
                            .collect::<Vec<_>>()
                            .join("\n")
                    ))
                    .into_owned();
                let _ = pump
                    .store
                    .upsert_session(StoredSessionRecord {
                        session_id: session_id.clone(),
                        task_id: task_id.clone(),
                        role_slot: RoleSlot::Orchestrator,
                        session_kind: "managed".to_owned(),
                        triple: resolved.triple.clone(),
                        channel_id: resolved.channel_id.clone(),
                        permission_level: resolved.permission_level,
                        external_thread_id: prev_ext_thread.clone(),
                        context_usage_pct: existing_sess
                            .as_ref()
                            .map(|s| s.context_usage_pct)
                            .unwrap_or(0.0),
                        lineage_bridge_json: prev_lineage.clone(),
                        switched_from_id: None,
                        switched_to_id: None,
                        status: "active".to_owned(),
                        updated_at_ms: ts,
                    })
                    .await;

                if let Ok(committed) = pump
                    .store
                    .append_system_events(vec![NewHostEvent {
                        project_id: Some(task.project_id.clone()),
                        task_id: Some(task_id.clone()),
                        session_id: Some(session_id.clone()),
                        ts_ms: ts,
                        causality_cmd_id: None,
                        event: DomainEvent::TurnStarted {
                            turn_seq: next_turn_seq,
                            role: RoleSlot::Orchestrator,
                            triple: resolved.triple.clone(),
                            prompt: wakeup_prompt.clone(),
                            mentions: Vec::new(),
                            asset_hashes: Vec::new(),
                            missing_mentions: Vec::new(),
                        },
                    }])
                    .await
                {
                    for env in committed {
                        let _ = pump.broadcast_tx.send(env);
                    }
                }

                let mcp_stdio = pump
                    .ensure_task_mcp_stdio_config(
                        &task_id,
                        RoleSlot::Orchestrator,
                        worktree.clone(),
                        Some(session_id.clone()),
                    )
                    .await;
                let spec = TurnSpec {
                    host_id: pump.host_id.clone(),
                    task_id: task_id.clone(),
                    session_id: session_id.clone(),
                    turn_seq: next_turn_seq,
                    role: RoleSlot::Orchestrator,
                    triple: resolved.triple.clone(),
                    channel_id: resolved.channel_id.clone(),
                    permission_level: resolved.permission_level,
                    worktree_path: worktree,
                    prompt: wakeup_prompt,
                    mentions: Vec::new(),
                    asset_hashes: Vec::new(),
                    expanded_context: None,
                    image_attachments: Vec::new(),
                    external_thread_id: prev_ext_thread.clone(),
                    project_safe_commands: Vec::new(),
                    session_trust_rules: task.session_trust_rules.clone(),
                    approval_handler: Some(
                        Arc::clone(&pump.approvals) as Arc<dyn TurnApprovalHandler>,
                    ),
                    mcp_stdio,
                };

                let (event_tx, mut event_rx) = mpsc::channel::<DomainEvent>(64);
                let (_steer_tx, steer_rx) = mpsc::channel::<MidTurnSteerSignal>(8);
                let cancel = AdapterCancelToken::new();
                let store_fwd = Arc::clone(&pump.store);
                let redactor_fwd = Arc::clone(&pump.redactor);
                let bcast_fwd = pump.broadcast_tx.clone();
                let pid_fwd = Some(task.project_id.clone());
                let tid_fwd = task_id.clone();
                let sid_fwd = session_id.clone();
                let fwd_handle = tokio::spawn(async move {
                    let mut fwd_ts = ts + 1;
                    while let Some(mut ev) = event_rx.recv().await {
                        redact_stream_event(&mut ev, &redactor_fwd);
                        if let Ok(committed) = store_fwd
                            .append_system_events(vec![NewHostEvent {
                                project_id: pid_fwd.clone(),
                                task_id: Some(tid_fwd.clone()),
                                session_id: Some(sid_fwd.clone()),
                                ts_ms: fwd_ts,
                                causality_cmd_id: None,
                                event: ev,
                            }])
                            .await
                        {
                            for env in committed {
                                let _ = bcast_fwd.send(env);
                            }
                        }
                        fwd_ts += 1;
                    }
                    fwd_ts
                });

                let outcome = pump.adapter.run_turn(spec, event_tx, steer_rx, cancel).await;
                let after_ts = fwd_handle.await.unwrap_or(ts + 2);
                ts = after_ts + 1;

                let (next_ext, ctx_pct, terminal_ev) = match outcome {
                    Ok(TurnOutcome::Completed {
                        token_in,
                        token_out,
                        context_usage_pct,
                        duration_ms,
                        external_thread_id,
                    }) => (
                        external_thread_id.or(prev_ext_thread),
                        context_usage_pct,
                        DomainEvent::TurnCompleted {
                            turn_seq: next_turn_seq,
                            token_in,
                            token_out,
                            context_usage_pct,
                            duration_ms,
                        },
                    ),
                    Ok(TurnOutcome::Failed {
                        category,
                        error,
                        retryable,
                        external_thread_id,
                    }) => (
                        external_thread_id.or(prev_ext_thread),
                        0.0,
                        DomainEvent::TurnFailed {
                            turn_seq: next_turn_seq,
                            category,
                            error,
                            retryable,
                        },
                    ),
                    Ok(TurnOutcome::Interrupted { duration_ms }) => (
                        prev_ext_thread,
                        0.0,
                        DomainEvent::TurnCompleted {
                            turn_seq: next_turn_seq,
                            token_in: 0,
                            token_out: 0,
                            context_usage_pct: 0.0,
                            duration_ms,
                        },
                    ),
                    Ok(TurnOutcome::Hibernated {
                        external_thread_id, ..
                    }) => (
                        external_thread_id.or(prev_ext_thread),
                        0.0,
                        DomainEvent::TurnCompleted {
                            turn_seq: next_turn_seq,
                            token_in: 0,
                            token_out: 0,
                            context_usage_pct: 0.0,
                            duration_ms: 0,
                        },
                    ),
                    Err(_) => (
                        prev_ext_thread,
                        0.0,
                        DomainEvent::TurnFailed {
                            turn_seq: next_turn_seq,
                            category: cc_protocol::TurnErrorCategory::ProcessCrashed,
                            error: AppError::from_code(
                                ErrorCode::TurnExecutionFailed,
                                Some(pump.host_id.clone()),
                                Some(resolved.triple.harness),
                            ),
                            retryable: true,
                        },
                    ),
                };

                let _ = pump
                    .store
                    .upsert_session(StoredSessionRecord {
                        session_id: session_id.clone(),
                        task_id: task_id.clone(),
                        role_slot: RoleSlot::Orchestrator,
                        session_kind: "managed".to_owned(),
                        triple: resolved.triple.clone(),
                        channel_id: resolved.channel_id.clone(),
                        permission_level: resolved.permission_level,
                        external_thread_id: next_ext,
                        context_usage_pct: ctx_pct,
                        lineage_bridge_json: prev_lineage,
                        switched_from_id: None,
                        switched_to_id: None,
                        status: "idle".to_owned(),
                        updated_at_ms: ts,
                    })
                    .await;

                let mut clean_term = terminal_ev;
                redact_stream_event(&mut clean_term, &pump.redactor);
                if let Ok(committed) = pump
                    .store
                    .append_system_events(vec![NewHostEvent {
                        project_id: Some(task.project_id.clone()),
                        task_id: Some(task_id.clone()),
                        session_id: Some(session_id.clone()),
                        ts_ms: ts,
                        causality_cmd_id: None,
                        event: clean_term,
                    }])
                    .await
                {
                    for env in committed {
                        let _ = pump.broadcast_tx.send(env);
                    }
                }

                drop(read_lease);

                {
                    let mut rt_map = pump.team_runtime.lock().await;
                    if let Some(rt) = rt_map.get_mut(&task_id)
                        && let Some(cnt) = rt.active_role_counts.get_mut("orchestrator")
                    {
                        *cnt = cnt.saturating_sub(1);
                    }
                }
                pump.publish_role_runtime_snapshot(
                    &task_id,
                    Some(session_id),
                    &RoleSlot::Orchestrator,
                    resolved.triple,
                    resolved.permission_level,
                    Some(ctx_pct),
                    ts + 1,
                )
                .await;
                ts += 2;
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    async fn schedule_dispatched_subtask(
        &self,
        task_id: String,
        mut role: RoleSlot,
        instruction: String,
        step_no: Option<u32>,
        rework_count: u32,
        existing_subtask_id: Option<String>,
        caller_session_id: Option<String>,
    ) -> Result<McpDispatchReply, String> {
        if let RoleSlot::Custom(ref mut custom_name) = role {
            *custom_name = self.redactor.redact_cow(custom_name).into_owned();
        }
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let Some(task) = self
            .store
            .get_task(&task_id)
            .await
            .map_err(|e| format!("DB_ERROR: {e}"))?
        else {
            return Err(format!("TASK_NOT_FOUND: `{task_id}`"));
        };
        if matches!(task.status, TaskStatus::Completed | TaskStatus::Cancelled) {
            return Err(format!("TASK_TERMINAL: cannot dispatch on `{task_id}`"));
        }

        let orch = self
            .store
            .get_task_orchestration_state(&task_id)
            .await
            .map_err(|e| format!("DB_ERROR: {e}"))?
            .unwrap_or_default();
        let template = orch.template.clone().unwrap_or_else(|| {
            builtin_team_templates()
                .into_iter()
                .next()
                .unwrap_or(TeamTemplateDto {
                    template_id: cc_protocol::BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID.to_owned(),
                    name: "旗舰 5 角色团队".to_owned(),
                    bindings: Vec::new(),
                    is_builtin: true,
                    updated_at_ms: 0,
                })
        });
        let settings = self
            .store
            .get_effective_settings()
            .await
            .unwrap_or_else(|_| fallback_effective_settings(&self.host_id));
        let quotas: Vec<QuotaSnapshotDto> = self
            .store
            .list_quota_snapshots()
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|q| QuotaSnapshotDto {
                harness: q.harness,
                channel_id: q.channel_id,
                usage_pct: q.usage_pct,
                health: q.health,
                resets_at_ms: q.resets_at_ms,
                updated_at_ms: q.updated_at_ms,
            })
            .collect();
        let doctor = self.store.get_host_doctor_report().await.ok().flatten();
        let resolved = resolve_role_execution_target(
            &role,
            &template,
            task.permission_level,
            &quotas,
            &settings,
            doctor.as_ref(),
            now_ms,
        );

        let clean_instruction = self.redactor.redact_cow(instruction.trim()).into_owned();
        if clean_instruction.is_empty() {
            return Err("INVALID_DISPATCH: instruction must not be empty".to_owned());
        }
        let summary_excerpt: String = clean_instruction.chars().take(180).collect();

        let subtask_id = existing_subtask_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("sub-{}", Uuid::now_v7().simple()));
        let requires_writer = role_requires_exclusive_writer_lease(&role);
        let lease_kind = lease_kind_for_role(&role).to_owned();
        let role_key = format_role_slot_str(&role);

        // Non-blocking lease acquisition with synchronous FIFO ticket reservation (`FD-5` / `S-25` §一 #2):
        // - ExclusiveWriter checks existing FIFO backlog under `team_runtime` lock BEFORE `tokio::spawn`
        //   so 3+ concurrent dispatched writers acquire `writer_mutex` in strict dispatch order.
        // - SharedReader acquires immediately and runs truly in parallel.
        let (pre_lease, waiting_write_lease, initial_step_status, fifo_ticket) = {
            let mut rt_map = self.team_runtime.lock().await;
            let rt = rt_map.entry(task_id.clone()).or_default();
            if requires_writer {
                let has_queued_writers =
                    rt.waiting_write_role_counts.values().copied().sum::<usize>() > 0;
                let immediate = if !has_queued_writers {
                    self.leases.try_acquire_exclusive_writer(&task_id).await
                } else {
                    None
                };
                match immediate {
                    Some(guard) => {
                        *rt.active_role_counts.entry(role_key.clone()).or_insert(0) += 1;
                        (
                            Some(HeldWorktreeLease::Exclusive(guard)),
                            false,
                            PlanStepStatus::Running,
                            None,
                        )
                    }
                    None => {
                        let (next_tx, next_rx) = tokio::sync::oneshot::channel();
                        let prev_rx = rt.writer_fifo_tail.replace(next_rx);
                        *rt.waiting_write_role_counts
                            .entry(role_key.clone())
                            .or_insert(0) += 1;
                        (
                            None,
                            true,
                            PlanStepStatus::Dispatched,
                            Some((prev_rx, FifoTicketNotify(Some(next_tx)))),
                        )
                    }
                }
            } else {
                let guard = self.leases.acquire_shared_reader(&task_id).await;
                *rt.active_role_counts.entry(role_key.clone()).or_insert(0) += 1;
                (
                    Some(HeldWorktreeLease::Shared(guard)),
                    false,
                    PlanStepStatus::Running,
                    None,
                )
            }
        };

        let roles = self
            .build_updated_roles_snapshot(
                &task_id,
                &role,
                resolved.triple.clone(),
                resolved.permission_level,
                None,
                now_ms,
            )
            .await;
        let subtask_summary = SubtaskDispatchSummary {
            subtask_id: subtask_id.clone(),
            step_no,
            role: role.clone(),
            resolved_triple: resolved.triple.clone(),
            lease_kind: lease_kind.clone(),
            status: initial_step_status,
            rework_count,
            summary: Some(summary_excerpt.clone()),
            updated_at_ms: now_ms,
        };
        let step_updates = step_no.map(|no| vec![(no, initial_step_status)]).unwrap_or_default();
        let next_task_status = if task.status == TaskStatus::Planning || task.status == TaskStatus::Queued {
            Some((
                TaskStatus::Running,
                format!("已派发 {} 子任务进入多角色协同执行", role_key),
            ))
        } else {
            None
        };
        let (_, envelopes) = self
            .store
            .commit_team_topology_update(TeamTopologyCommit {
                task_id: task_id.clone(),
                session_id: caller_session_id,
                template_fallback: Some(template),
                roles: Some(roles),
                upsert_subtasks: vec![subtask_summary],
                step_status_updates: step_updates,
                next_task_status,
                supervisor: None,
                updated_at_ms: now_ms,
            })
            .await
            .map_err(|e| format!("DB_ERROR: {e}"))?;
        for mut env in envelopes {
            redact_stream_event(&mut env.event, &self.redactor);
            let _ = self.broadcast_tx.send(env);
        }

        let worktree = self.resolve_task_worktree(&task).await;
        let reply = McpDispatchReply {
            subtask_id: subtask_id.clone(),
            task_id: task_id.clone(),
            role: role_key.clone(),
            resolved_triple: resolved.triple.clone(),
            channel_id: resolved.channel_id.clone(),
            lease_kind: lease_kind.clone(),
            status: if waiting_write_lease {
                "waiting_write_lease".to_owned()
            } else {
                "running".to_owned()
            },
            waiting_write_lease,
        };

        let pump = self.clone();
        tokio::spawn(async move {
            let mut ts = now_ms + 1;
            let lease_guard = match pre_lease {
                Some(guard) => guard,
                None => {
                    // Wait strictly in synchronous FIFO ticket order before entering `acquire_exclusive_writer` (`FD-5`)
                    let mut next_notify = if let Some((prev_rx, notify)) = fifo_ticket {
                        if let Some(rx) = prev_rx {
                            let _ = rx.await;
                        }
                        Some(notify)
                    } else {
                        None
                    };
                    let guard = pump.leases.acquire_exclusive_writer(&task_id).await;
                    if let Some(ref mut notify) = next_notify {
                        notify.notify();
                    }
                    drop(next_notify);
                    {
                        let mut rt_map = pump.team_runtime.lock().await;
                        let rt = rt_map.entry(task_id.clone()).or_default();
                        if let Some(w) = rt.waiting_write_role_counts.get_mut(&role_key) {
                            *w = w.saturating_sub(1);
                        }
                        *rt.active_role_counts.entry(role_key.clone()).or_insert(0) += 1;
                    }
                    let roles_now = pump
                        .build_updated_roles_snapshot(
                            &task_id,
                            &role,
                            resolved.triple.clone(),
                            resolved.permission_level,
                            None,
                            ts,
                        )
                        .await;
                    let running_sub = SubtaskDispatchSummary {
                        subtask_id: subtask_id.clone(),
                        step_no,
                        role: role.clone(),
                        resolved_triple: resolved.triple.clone(),
                        lease_kind: lease_kind.clone(),
                        status: PlanStepStatus::Running,
                        rework_count,
                        summary: Some(summary_excerpt.clone()),
                        updated_at_ms: ts,
                    };
                    if let Ok((_, envs)) = pump
                        .store
                        .commit_team_topology_update(TeamTopologyCommit {
                            task_id: task_id.clone(),
                            session_id: None,
                            template_fallback: None,
                            roles: Some(roles_now),
                            upsert_subtasks: vec![running_sub],
                            step_status_updates: step_no
                                .map(|no| vec![(no, PlanStepStatus::Running)])
                                .unwrap_or_default(),
                            next_task_status: None,
                            supervisor: None,
                            updated_at_ms: ts,
                        })
                        .await
                    {
                        for mut env in envs {
                            redact_stream_event(&mut env.event, &pump.redactor);
                            let _ = pump.broadcast_tx.send(env);
                        }
                    }
                    ts += 1;
                    HeldWorktreeLease::Exclusive(guard)
                }
            };

            let next_turn_seq = {
                let mut guard = pump.tasks.lock().await;
                let entry = guard.entry(task_id.clone()).or_default();
                entry.last_turn_seq = entry.last_turn_seq.max(task.last_turn_seq) + 1;
                entry.last_turn_seq
            };
            let existing_sess = pump
                .store
                .get_active_session(&task_id, role.clone())
                .await
                .ok()
                .flatten();
            let session_id = existing_sess
                .as_ref()
                .map(|s| s.session_id.clone())
                .unwrap_or_else(|| format!("sess-{task_id}-{role_key}"));
            let prev_ext_thread = existing_sess
                .as_ref()
                .and_then(|s| s.external_thread_id.clone());
            let prev_lineage = existing_sess
                .as_ref()
                .map(|s| s.lineage_bridge_json.clone())
                .unwrap_or_else(|| "{}".to_owned());

            let _ = pump
                .store
                .upsert_session(StoredSessionRecord {
                    session_id: session_id.clone(),
                    task_id: task_id.clone(),
                    role_slot: role.clone(),
                    session_kind: "managed".to_owned(),
                    triple: resolved.triple.clone(),
                    channel_id: resolved.channel_id.clone(),
                    permission_level: resolved.permission_level,
                    external_thread_id: prev_ext_thread.clone(),
                    context_usage_pct: existing_sess
                        .as_ref()
                        .map(|s| s.context_usage_pct)
                        .unwrap_or(0.0),
                    lineage_bridge_json: prev_lineage.clone(),
                    switched_from_id: None,
                    switched_to_id: None,
                    status: "active".to_owned(),
                    updated_at_ms: ts,
                })
                .await;

            if let Ok(committed) = pump
                .store
                .append_system_events(vec![NewHostEvent {
                    project_id: Some(task.project_id.clone()),
                    task_id: Some(task_id.clone()),
                    session_id: Some(session_id.clone()),
                    ts_ms: ts,
                    causality_cmd_id: None,
                    event: DomainEvent::TurnStarted {
                        turn_seq: next_turn_seq,
                        role: role.clone(),
                        triple: resolved.triple.clone(),
                        prompt: clean_instruction.clone(),
                        mentions: Vec::new(),
                        asset_hashes: Vec::new(),
                        missing_mentions: Vec::new(),
                    },
                }])
                .await
            {
                for env in committed {
                    let _ = pump.broadcast_tx.send(env);
                }
            }

            let mcp_stdio = pump
                .ensure_task_mcp_stdio_config(
                    &task_id,
                    role.clone(),
                    worktree.clone(),
                    Some(session_id.clone()),
                )
                .await;
            let approval_handler: Option<Arc<dyn TurnApprovalHandler>> =
                if is_forced_readonly_role(&role) {
                    Some(Arc::new(ReadOnlyEnforcingApprovalHandler::new(
                        role.clone(),
                        Some(Arc::clone(&pump.approvals) as Arc<dyn TurnApprovalHandler>),
                    )))
                } else {
                    Some(Arc::clone(&pump.approvals) as Arc<dyn TurnApprovalHandler>)
                };

            let (subtask_images, subtask_asset_hashes, subtask_design_ctx) =
                if matches!(role, RoleSlot::Implementer | RoleSlot::Reviewer) {
                    load_adopted_design_attachments(
                        pump.store.as_ref(),
                        &task_id,
                        &worktree,
                        Some(&pump.host_id),
                    )
                    .await
                } else {
                    (Vec::new(), Vec::new(), String::new())
                };

            let spec = TurnSpec {
                host_id: pump.host_id.clone(),
                task_id: task_id.clone(),
                session_id: session_id.clone(),
                turn_seq: next_turn_seq,
                role: role.clone(),
                triple: resolved.triple.clone(),
                channel_id: resolved.channel_id.clone(),
                permission_level: resolved.permission_level,
                worktree_path: worktree,
                prompt: clean_instruction.clone(),
                mentions: Vec::new(),
                asset_hashes: subtask_asset_hashes,
                expanded_context: (!subtask_design_ctx.is_empty()).then_some(subtask_design_ctx),
                image_attachments: subtask_images,
                external_thread_id: prev_ext_thread.clone(),
                project_safe_commands: Vec::new(),
                session_trust_rules: task.session_trust_rules.clone(),
                approval_handler,
                mcp_stdio,
            };

            let (event_tx, mut event_rx) = mpsc::channel::<DomainEvent>(64);
            let (_steer_tx, steer_rx) = mpsc::channel::<MidTurnSteerSignal>(8);
            let cancel = AdapterCancelToken::new();
            let store_fwd = Arc::clone(&pump.store);
            let redactor_fwd = Arc::clone(&pump.redactor);
            let bcast_fwd = pump.broadcast_tx.clone();
            let pid_fwd = Some(task.project_id.clone());
            let tid_fwd = task_id.clone();
            let sid_fwd = session_id.clone();
            let fwd_handle = tokio::spawn(async move {
                let mut fwd_ts = ts + 1;
                let mut final_msg = None::<String>;
                while let Some(mut ev) = event_rx.recv().await {
                    redact_stream_event(&mut ev, &redactor_fwd);
                    if let DomainEvent::MessageCompleted { ref full_text, .. } = ev {
                        final_msg = Some(full_text.chars().take(180).collect());
                    }
                    if let Ok(committed) = store_fwd
                        .append_system_events(vec![NewHostEvent {
                            project_id: pid_fwd.clone(),
                            task_id: Some(tid_fwd.clone()),
                            session_id: Some(sid_fwd.clone()),
                            ts_ms: fwd_ts,
                            causality_cmd_id: None,
                            event: ev,
                        }])
                        .await
                    {
                        for env in committed {
                            let _ = bcast_fwd.send(env);
                        }
                    }
                    fwd_ts += 1;
                }
                (fwd_ts, final_msg)
            });

            let outcome = pump.adapter.run_turn(spec, event_tx, steer_rx, cancel).await;
            let (after_ts, final_msg) = fwd_handle.await.unwrap_or((ts + 2, None));
            ts = after_ts + 1;

            let (final_step_status, next_ext, ctx_pct, terminal_ev) = match outcome {
                Ok(TurnOutcome::Completed {
                    token_in,
                    token_out,
                    context_usage_pct,
                    duration_ms,
                    external_thread_id,
                }) => (
                    PlanStepStatus::Completed,
                    external_thread_id.or(prev_ext_thread),
                    context_usage_pct,
                    DomainEvent::TurnCompleted {
                        turn_seq: next_turn_seq,
                        token_in,
                        token_out,
                        context_usage_pct,
                        duration_ms,
                    },
                ),
                Ok(TurnOutcome::Failed {
                    category,
                    error,
                    retryable,
                    external_thread_id,
                }) => (
                    PlanStepStatus::Failed,
                    external_thread_id.or(prev_ext_thread),
                    0.0,
                    DomainEvent::TurnFailed {
                        turn_seq: next_turn_seq,
                        category,
                        error,
                        retryable,
                    },
                ),
                Ok(TurnOutcome::Interrupted { duration_ms }) => (
                    PlanStepStatus::Failed,
                    prev_ext_thread,
                    0.0,
                    DomainEvent::TurnCompleted {
                        turn_seq: next_turn_seq,
                        token_in: 0,
                        token_out: 0,
                        context_usage_pct: 0.0,
                        duration_ms,
                    },
                ),
                Ok(TurnOutcome::Hibernated {
                    external_thread_id, ..
                }) => (
                    PlanStepStatus::Dispatched,
                    external_thread_id.or(prev_ext_thread),
                    0.0,
                    DomainEvent::TurnCompleted {
                        turn_seq: next_turn_seq,
                        token_in: 0,
                        token_out: 0,
                        context_usage_pct: 0.0,
                        duration_ms: 0,
                    },
                ),
                Err(_) => (
                    PlanStepStatus::Failed,
                    prev_ext_thread,
                    0.0,
                    DomainEvent::TurnFailed {
                        turn_seq: next_turn_seq,
                        category: cc_protocol::TurnErrorCategory::ProcessCrashed,
                        error: AppError::from_code(
                            ErrorCode::TurnExecutionFailed,
                            Some(pump.host_id.clone()),
                            Some(resolved.triple.harness),
                        ),
                        retryable: true,
                    },
                ),
            };

            let _ = pump
                .store
                .upsert_session(StoredSessionRecord {
                    session_id: session_id.clone(),
                    task_id: task_id.clone(),
                    role_slot: role.clone(),
                    session_kind: "managed".to_owned(),
                    triple: resolved.triple.clone(),
                    channel_id: resolved.channel_id.clone(),
                    permission_level: resolved.permission_level,
                    external_thread_id: next_ext,
                    context_usage_pct: ctx_pct,
                    lineage_bridge_json: prev_lineage,
                    switched_from_id: None,
                    switched_to_id: None,
                    status: "idle".to_owned(),
                    updated_at_ms: ts,
                })
                .await;

            let mut clean_term = terminal_ev;
            redact_stream_event(&mut clean_term, &pump.redactor);
            if let Ok(committed) = pump
                .store
                .append_system_events(vec![NewHostEvent {
                    project_id: Some(task.project_id.clone()),
                    task_id: Some(task_id.clone()),
                    session_id: Some(session_id.clone()),
                    ts_ms: ts,
                    causality_cmd_id: None,
                    event: clean_term,
                }])
                .await
            {
                for env in committed {
                    let _ = pump.broadcast_tx.send(env);
                }
            }

            // Release worktree lease BEFORE updating idle counts & waking Orchestrator so
            // queued FIFO writers start immediately with zero stall.
            drop(lease_guard);

            {
                let mut rt_map = pump.team_runtime.lock().await;
                if let Some(rt) = rt_map.get_mut(&task_id)
                    && let Some(cnt) = rt.active_role_counts.get_mut(&role_key)
                {
                    *cnt = cnt.saturating_sub(1);
                }
            }

            let latest_rework = pump
                .store
                .get_task_orchestration_state(&task_id)
                .await
                .ok()
                .flatten()
                .and_then(|o| {
                    o.subtasks
                        .into_iter()
                        .find(|s| s.subtask_id == subtask_id)
                        .map(|s| s.rework_count)
                })
                .unwrap_or(rework_count)
                .max(rework_count);
            let done_roles = pump
                .build_updated_roles_snapshot(
                    &task_id,
                    &role,
                    resolved.triple.clone(),
                    resolved.permission_level,
                    Some(ctx_pct),
                    ts + 1,
                )
                .await;
            let done_subtask = SubtaskDispatchSummary {
                subtask_id: subtask_id.clone(),
                step_no,
                role: role.clone(),
                resolved_triple: resolved.triple.clone(),
                lease_kind: lease_kind.clone(),
                status: final_step_status,
                rework_count: latest_rework,
                summary: final_msg.clone().or(Some(summary_excerpt.clone())),
                updated_at_ms: ts + 1,
            };
            if let Ok((_, envs)) = pump
                .store
                .commit_team_topology_update(TeamTopologyCommit {
                    task_id: task_id.clone(),
                    session_id: Some(session_id),
                    template_fallback: None,
                    roles: Some(done_roles),
                    upsert_subtasks: vec![done_subtask],
                    step_status_updates: step_no
                        .map(|no| vec![(no, final_step_status)])
                        .unwrap_or_default(),
                    next_task_status: None,
                    supervisor: None,
                    updated_at_ms: ts + 1,
                })
                .await
            {
                for mut env in envs {
                    redact_stream_event(&mut env.event, &pump.redactor);
                    let _ = pump.broadcast_tx.send(env);
                }
            }

            let note = format!(
                "子任务 {}（角色 {}，状态 {:?}）：{}",
                subtask_id,
                role_key,
                final_step_status,
                final_msg.as_deref().unwrap_or(&summary_excerpt)
            );
            pump.enqueue_orchestrator_wakeup(&task_id, note.clone(), ts + 2)
                .await;
            pump.enqueue_supervisor_wakeup(
                &task_id,
                SupervisorTrigger::Event,
                note,
                ts + 2,
            )
            .await;
        });

        Ok(reply)
    }
}

impl<S: HostStore, A: HarnessAdapter> TeamMcpRuntimeBridge for MinimalTaskStreamPump<S, A> {
    fn dispatch_subtask<'a>(
        &'a self,
        req: McpDispatchRequest,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<McpDispatchReply, String>> + Send + 'a>,
    > {
        Box::pin(async move {
            self.schedule_dispatched_subtask(
                req.task_id,
                req.role,
                req.instruction,
                req.step_no,
                0,
                None,
                req.caller_session_id,
            )
            .await
        })
    }

    fn request_subtask_changes<'a>(
        &'a self,
        req: McpRequestChangesRequest,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<McpRequestChangesReply, String>> + Send + 'a>,
    > {
        Box::pin(async move {
            if !matches!(req.caller_role, RoleSlot::Reviewer | RoleSlot::Supervisor) {
                return Err(format!(
                    "ROLE_DENIED: `{}` may not call request_changes (only reviewer/supervisor allowed)",
                    format_role_slot_str(&req.caller_role)
                ));
            }
            let Some(task) = self
                .store
                .get_task(&req.task_id)
                .await
                .map_err(|e| format!("DB_ERROR: {e}"))?
            else {
                return Err(format!("TASK_NOT_FOUND: `{}`", req.task_id));
            };
            if matches!(task.status, TaskStatus::Completed | TaskStatus::Cancelled) {
                return Err(format!("TASK_TERMINAL: `{}`", req.task_id));
            }
            let clean_summary = self.redactor.redact_cow(req.summary.trim()).into_owned();
            if clean_summary.is_empty() {
                return Err("INVALID_REQUEST_CHANGES: summary must not be empty".to_owned());
            }
            let clean_issues: Vec<String> = req
                .issues
                .iter()
                .map(|item| self.redactor.redact_cow(item.trim()).into_owned())
                .filter(|s| !s.is_empty())
                .collect();

            let worktree = self.resolve_task_worktree(&task).await;
            let mut review_md = format!(
                "# Review Findings ({})\n\n## Summary\n\n{}\n",
                format_role_slot_str(&req.caller_role),
                clean_summary
            );
            if !clean_issues.is_empty() {
                review_md.push_str("\n## Required Changes\n\n");
                for (idx, issue) in clean_issues.iter().enumerate() {
                    review_md.push_str(&format!("{}. {}\n", idx + 1, issue));
                }
            }
            // Both Reviewer and Supervisor are validated above to publish the redacted `.agents/task/review.md`
            // conclusion via `request_changes`, while raw `write_artifact` remains strictly role-isolated.
            write_scoped_task_artifact(
                &worktree,
                &RoleSlot::Reviewer,
                "review.md",
                &review_md,
                &self.redactor,
            )?;

            let orch = self
                .store
                .get_task_orchestration_state(&req.task_id)
                .await
                .map_err(|e| format!("DB_ERROR: {e}"))?
                .unwrap_or_default();
            let prev_target = req
                .target_subtask_id
                .as_deref()
                .and_then(|id| orch.subtasks.iter().find(|s| s.subtask_id == id))
                .or_else(|| {
                    req.step_no
                        .and_then(|no| orch.subtasks.iter().find(|s| s.step_no == Some(no) && s.role == RoleSlot::Implementer))
                })
                .or_else(|| {
                    orch.subtasks
                        .iter()
                        .rev()
                        .find(|s| s.role == RoleSlot::Implementer)
                });
            let next_rework_count = prev_target.map(|s| s.rework_count + 1).unwrap_or(1);
            let target_step_no = req.step_no.or_else(|| prev_target.and_then(|s| s.step_no));
            let target_subtask_id = prev_target
                .map(|s| s.subtask_id.clone())
                .unwrap_or_else(|| format!("sub-{}", Uuid::now_v7().simple()));
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);

            // Emit and persist explicit `PlanStepStatus::ChangesRequested` transition before scheduling rework.
            let changes_subtask = SubtaskDispatchSummary {
                subtask_id: target_subtask_id.clone(),
                step_no: target_step_no,
                role: RoleSlot::Implementer,
                resolved_triple: prev_target
                    .map(|s| s.resolved_triple.clone())
                    .unwrap_or_else(|| task.default_triple.clone()),
                lease_kind: lease_kind_for_role(&RoleSlot::Implementer).to_owned(),
                status: PlanStepStatus::ChangesRequested,
                rework_count: next_rework_count,
                summary: Some(clean_summary.chars().take(180).collect()),
                updated_at_ms: now_ms,
            };
            let (_, cr_envelopes) = self
                .store
                .commit_team_topology_update(TeamTopologyCommit {
                    task_id: req.task_id.clone(),
                    session_id: req.caller_session_id.clone(),
                    template_fallback: None,
                    roles: None,
                    upsert_subtasks: vec![changes_subtask],
                    step_status_updates: target_step_no
                        .map(|no| vec![(no, PlanStepStatus::ChangesRequested)])
                        .unwrap_or_default(),
                    next_task_status: None,
                    supervisor: None,
                    updated_at_ms: now_ms,
                })
                .await
                .map_err(|e| format!("DB_ERROR: {e}"))?;
            for mut env in cr_envelopes {
                redact_stream_event(&mut env.event, &self.redactor);
                let _ = self.broadcast_tx.send(env);
            }

            let rework_prompt = if clean_issues.is_empty() {
                format!("[Reviewer Request Changes · 第 {next_rework_count} 次返工] {clean_summary}")
            } else {
                format!(
                    "[Reviewer Request Changes · 第 {next_rework_count} 次返工] {clean_summary}\n待修复项：\n{}",
                    clean_issues
                        .iter()
                        .enumerate()
                        .map(|(i, s)| format!("{}. {s}", i + 1))
                        .collect::<Vec<_>>()
                        .join("\n")
                )
            };

            let dispatched = self
                .schedule_dispatched_subtask(
                    req.task_id,
                    RoleSlot::Implementer,
                    rework_prompt,
                    target_step_no,
                    next_rework_count,
                    Some(target_subtask_id),
                    req.caller_session_id,
                )
                .await?;

            Ok(McpRequestChangesReply {
                rework_subtask_id: dispatched.subtask_id,
                target_role: "implementer".to_owned(),
                rework_count: next_rework_count,
                review_artifact_path: ".agents/task/review.md".to_owned(),
            })
        })
    }

    fn propose_agents_md_sync<'a>(
        &'a self,
        req: McpAgentsMdProposalRequest,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<Output = Result<McpAgentsMdProposalReply, String>> + Send + 'a,
        >,
    > {
        Box::pin(async move {
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            let Some(task) = self
                .store
                .get_task(&req.task_id)
                .await
                .map_err(|e| format!("DB_ERROR: {e}"))?
            else {
                return Err(format!("TASK_NOT_FOUND: `{}`", req.task_id));
            };
            if matches!(task.status, TaskStatus::Completed | TaskStatus::Cancelled) {
                return Err(format!("TASK_TERMINAL: `{}`", req.task_id));
            }
            let worktree = self.resolve_task_worktree(&task).await;
            let proposal = prepare_agents_md_proposal(
                &req.task_id,
                &worktree,
                req.caller_role,
                &req.rationale,
                &req.proposed_content,
                now_ms,
                &self.redactor,
                Some(&self.host_id),
            )
            .map_err(|e| format!("INVALID_PROPOSAL: {}", e.summary))?;

            let reply = McpAgentsMdProposalReply {
                proposal_id: proposal.proposal_id.clone(),
                baseline_blake3: proposal.baseline_blake3.clone(),
                status: "pending_approval".to_owned(),
            };
            let envelopes = self
                .store
                .commit_agents_md_proposal(req.task_id, req.caller_session_id, proposal, now_ms)
                .await
                .map_err(|e| format!("DB_ERROR: {e}"))?;
            for mut env in envelopes {
                redact_stream_event(&mut env.event, &self.redactor);
                let _ = self.broadcast_tx.send(env);
            }
            Ok(reply)
        })
    }

    fn record_supervisor_note<'a>(
        &'a self,
        req: McpRecordSupervisorNoteRequest,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<Output = Result<McpRecordSupervisorNoteReply, String>>
                + Send
                + 'a,
        >,
    > {
        Box::pin(async move {
            if req.caller_role != RoleSlot::Supervisor {
                return Err(format!(
                    "ROLE_DENIED: `record_supervisor_note` requires role `supervisor`, got `{}`",
                    format_role_slot_str(&req.caller_role)
                ));
            }
            let Some(task) = self
                .store
                .get_task(&req.task_id)
                .await
                .map_err(|e| format!("DB_ERROR: {e}"))?
            else {
                return Err(format!("TASK_NOT_FOUND: `{}`", req.task_id));
            };
            if matches!(task.status, TaskStatus::Completed | TaskStatus::Cancelled) {
                return Err(format!("TASK_TERMINAL: `{}`", req.task_id));
            }
            let clean_summary: String = self
                .redactor
                .redact_cow(req.summary.trim())
                .chars()
                .take(SUPERVISOR_MAX_SUMMARY_CHARS)
                .collect();
            if clean_summary.is_empty() {
                return Err("INVALID_SUPERVISOR_NOTE: summary must not be empty".to_owned());
            }

            let now_ms = self.supervisor_clock.now_ms();
            let worktree = self.resolve_task_worktree(&task).await;
            append_supervisor_markdown_entry(
                &worktree,
                req.trigger,
                &req.caller_role,
                false,
                &clean_summary,
                req.details.as_deref(),
                now_ms,
                &self.redactor,
            )?;

            let orch = self
                .store
                .get_task_orchestration_state(&req.task_id)
                .await
                .map_err(|e| format!("DB_ERROR: {e}"))?
                .unwrap_or_default();
            let (_, current_prog_seq, _) = self
                .store
                .get_task_progress_watermark(&req.task_id)
                .await
                .unwrap_or((0, 0, None));
            let active_flight = {
                let mut rt_map = self.team_runtime.lock().await;
                let rt = rt_map.entry(req.task_id.clone()).or_default();
                rt.supervisor_recorded_note_in_flight = true;
                rt.supervisor_in_flight
            };
            let note_id = format!("sn-{}", Uuid::now_v7().simple());
            let mut sup = orch.supervisor.unwrap_or(SupervisorStatusSnapshot {
                active_flight,
                zero_resident_process: !active_flight,
                last_inspected_event_seq: current_prog_seq,
                last_wakeup_at_ms: Some(now_ms),
                next_periodic_check_at_ms: None,
                stall_deadline_at_ms: None,
                shared_quota_throttled: false,
                coalesced_pending_triggers: 0,
                active_escalation: None,
                recent_notes: Vec::new(),
            });
            sup.last_inspected_event_seq = sup.last_inspected_event_seq.max(current_prog_seq);
            sup.last_wakeup_at_ms = Some(now_ms);
            sup.recent_notes.push(SupervisorNoteEntry {
                note_id: note_id.clone(),
                trigger: req.trigger,
                summary: clean_summary.clone(),
                escalated: false,
                created_at_ms: now_ms,
            });
            if sup.recent_notes.len() > SUPERVISOR_MAX_RECENT_NOTES {
                let excess = sup.recent_notes.len() - SUPERVISOR_MAX_RECENT_NOTES;
                sup.recent_notes.drain(0..excess);
            }
            redact_supervisor_status(&mut sup, &self.redactor);
            let watermark = sup.last_inspected_event_seq;

            let (_, _, envelopes) = self
                .store
                .commit_supervisor_patrol_event(SupervisorPatrolCommit {
                    task_id: req.task_id.clone(),
                    session_id: req.caller_session_id,
                    template_fallback: None,
                    supervisor: sup,
                    role_update: None,
                    emit_note: Some((req.trigger, clean_summary, false, None)),
                    updated_at_ms: now_ms,
                })
                .await
                .map_err(|e| format!("DB_ERROR: {e}"))?;
            for mut env in envelopes {
                redact_stream_event(&mut env.event, &self.redactor);
                let _ = self.broadcast_tx.send(env);
            }

            Ok(McpRecordSupervisorNoteReply {
                note_id,
                task_id: req.task_id,
                artifact_path: ".agents/task/supervisor.md".to_owned(),
                last_inspected_event_seq: watermark,
            })
        })
    }

    fn escalate_to_user<'a>(
        &'a self,
        req: McpEscalateToUserRequest,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<Output = Result<McpEscalateToUserReply, String>> + Send + 'a,
        >,
    > {
        Box::pin(async move {
            if !matches!(
                req.caller_role,
                RoleSlot::Supervisor | RoleSlot::Orchestrator
            ) {
                return Err(format!(
                    "ROLE_DENIED: `escalate_to_user` requires role `supervisor` or `orchestrator`, got `{}`",
                    format_role_slot_str(&req.caller_role)
                ));
            }
            let Some(task) = self
                .store
                .get_task(&req.task_id)
                .await
                .map_err(|e| format!("DB_ERROR: {e}"))?
            else {
                return Err(format!("TASK_NOT_FOUND: `{}`", req.task_id));
            };
            if matches!(task.status, TaskStatus::Completed | TaskStatus::Cancelled) {
                return Err(format!("TASK_TERMINAL: `{}`", req.task_id));
            }
            let clean_summary: String = self
                .redactor
                .redact_cow(req.summary.trim())
                .chars()
                .take(SUPERVISOR_MAX_SUMMARY_CHARS)
                .collect();
            if clean_summary.is_empty() {
                return Err("INVALID_ESCALATION: summary must not be empty".to_owned());
            }
            let clean_suggested = req
                .suggested_action
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| {
                    self.redactor
                        .redact_cow(s)
                        .chars()
                        .take(SUPERVISOR_MAX_SUMMARY_CHARS)
                        .collect::<String>()
                });

            let now_ms = self.supervisor_clock.now_ms();
            let worktree = self.resolve_task_worktree(&task).await;
            append_supervisor_markdown_entry(
                &worktree,
                req.trigger,
                &req.caller_role,
                true,
                &clean_summary,
                clean_suggested.as_deref(),
                now_ms,
                &self.redactor,
            )?;

            let orch = self
                .store
                .get_task_orchestration_state(&req.task_id)
                .await
                .map_err(|e| format!("DB_ERROR: {e}"))?
                .unwrap_or_default();
            let (_, current_prog_seq, _) = self
                .store
                .get_task_progress_watermark(&req.task_id)
                .await
                .unwrap_or((0, 0, None));
            let active_flight = {
                let mut rt_map = self.team_runtime.lock().await;
                let rt = rt_map.entry(req.task_id.clone()).or_default();
                if req.caller_role == RoleSlot::Supervisor {
                    rt.supervisor_recorded_note_in_flight = true;
                }
                rt.supervisor_in_flight
            };

            let escalation_id = format!("esc-{}", Uuid::now_v7().simple());
            let mut escalation = SupervisorEscalationDto {
                escalation_id: escalation_id.clone(),
                task_id: req.task_id.clone(),
                raised_by: Some(req.caller_role),
                trigger: req.trigger,
                severity: req.severity,
                summary: clean_summary.clone(),
                suggested_action: clean_suggested,
                acknowledged: false,
                created_at_ms: now_ms,
            };
            redact_supervisor_escalation(&mut escalation, &self.redactor);

            let mut sup = orch.supervisor.unwrap_or(SupervisorStatusSnapshot {
                active_flight,
                zero_resident_process: !active_flight,
                last_inspected_event_seq: current_prog_seq,
                last_wakeup_at_ms: Some(now_ms),
                next_periodic_check_at_ms: None,
                stall_deadline_at_ms: None,
                shared_quota_throttled: false,
                coalesced_pending_triggers: 0,
                active_escalation: None,
                recent_notes: Vec::new(),
            });
            sup.last_inspected_event_seq = sup.last_inspected_event_seq.max(current_prog_seq);
            sup.last_wakeup_at_ms = Some(now_ms);
            sup.active_escalation = Some(escalation.clone());
            sup.recent_notes.push(SupervisorNoteEntry {
                note_id: format!("sn-{}", Uuid::now_v7().simple()),
                trigger: req.trigger,
                summary: clean_summary.clone(),
                escalated: true,
                created_at_ms: now_ms,
            });
            if sup.recent_notes.len() > SUPERVISOR_MAX_RECENT_NOTES {
                let excess = sup.recent_notes.len() - SUPERVISOR_MAX_RECENT_NOTES;
                sup.recent_notes.drain(0..excess);
            }
            redact_supervisor_status(&mut sup, &self.redactor);

            let (_, _, envelopes) = self
                .store
                .commit_supervisor_patrol_event(SupervisorPatrolCommit {
                    task_id: req.task_id.clone(),
                    session_id: req.caller_session_id,
                    template_fallback: None,
                    supervisor: sup,
                    role_update: None,
                    emit_note: Some((
                        req.trigger,
                        clean_summary,
                        true,
                        Some(escalation),
                    )),
                    updated_at_ms: now_ms,
                })
                .await
                .map_err(|e| format!("DB_ERROR: {e}"))?;
            for mut env in envelopes {
                redact_stream_event(&mut env.event, &self.redactor);
                let _ = self.broadcast_tx.send(env);
            }

            // Trigger `S-05`/`S-29` per-task mute + DND-aware + 15s burst-coalesced content-free VAPID wakeup (`B-07`).
            let task_muted_until_ms = self
                .store
                .get_task(&req.task_id)
                .await
                .ok()
                .flatten()
                .and_then(|t| t.muted_until_ms);
            let settings = self
                .store
                .get_effective_settings()
                .await
                .unwrap_or_else(|_| fallback_effective_settings(&self.host_id));
            let subs = self
                .store
                .list_active_vapid_subscriptions()
                .await
                .unwrap_or_default();
            let vapid_out = self.vapid_notifier.notify_task_wakeup(
                &self.host_id,
                &req.task_id,
                task_muted_until_ms,
                &settings,
                &subs,
                now_ms,
            );
            let vapid_status = match vapid_out {
                VapidEscalationOutcome::Dispatched { .. } => "dispatched".to_owned(),
                VapidEscalationOutcome::Coalesced { .. } => "coalesced_15s".to_owned(),
                VapidEscalationOutcome::SuppressedDnd { .. } => "suppressed_dnd".to_owned(),
                VapidEscalationOutcome::SuppressedTaskMuted { .. } => {
                    "suppressed_task_muted".to_owned()
                }
            };

            Ok(McpEscalateToUserReply {
                escalation_id,
                task_id: req.task_id,
                escalated: true,
                vapid_status,
            })
        })
    }

    fn generate_design_image<'a>(
        &'a self,
        req: McpGenerateImageRequest,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<McpGenerateImageReply, String>> + Send + 'a>,
    > {
        Box::pin(async move {
            if !matches!(req.caller_role, RoleSlot::Orchestrator | RoleSlot::Designer) {
                return Err(format!(
                    "ROLE_DENIED: `{}` may not call generate_image (only orchestrator/designer allowed)",
                    format_role_slot_str(&req.caller_role)
                ));
            }
            let clean_prompt = self.redactor.redact_cow(req.prompt.trim()).into_owned();
            if clean_prompt.chars().count() < MIN_DESIGN_PROMPT_CHARS {
                return Err("INVALID_GENERATE_IMAGE: prompt must be at least 4 characters".to_owned());
            }
            let Some(task) = self
                .store
                .get_task(&req.task_id)
                .await
                .map_err(|e| format!("DB_ERROR: {e}"))?
            else {
                return Err(format!("TASK_NOT_FOUND: `{}`", req.task_id));
            };
            if matches!(task.status, TaskStatus::Completed | TaskStatus::Cancelled) {
                return Err(format!("TASK_TERMINAL: `{}`", req.task_id));
            }
            let Some(ref generator) = self.design_generator else {
                return Err(
                    "HARNESS_NOT_INSTALLED: 宿主机 Codex 订阅未安装或未配置生图驱动，可上传本地参考设计稿继续"
                        .to_owned(),
                );
            };

            let worktree = self.resolve_task_worktree(&task).await;
            // Acquire `SharedReader` lease so code-writing `Implementer` runs in true parallel (`FD-5`).
            let _read_lease = self.leases.acquire_shared_reader(&req.task_id).await;

            let reference_image = if let Some(ref_hash) = req
                .reference_blake3
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let (mut imgs, _) = TaskAssetStore::resolve_turn_attachments(
                    self.store.as_ref(),
                    &req.task_id,
                    &worktree,
                    &[ref_hash.to_owned()],
                    Some(&self.host_id),
                    Some(HarnessKind::Codex),
                )
                .await
                .map_err(|e| format!("{:?}: {}", e.code, e.summary))?;
                imgs.pop()
            } else {
                None
            };

            let generated = generator
                .generate_design_image(DesignImageRequest {
                    host_id: self.host_id.clone(),
                    task_id: req.task_id.clone(),
                    worktree_path: worktree.clone(),
                    prompt: clean_prompt.clone(),
                    reference_image,
                    channel_id: task.channel_id.clone(),
                })
                .await
                .map_err(|e| format!("{:?}: {}", e.code, e.summary))?;

            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            let final_prompt = generated.revised_prompt.unwrap_or(clean_prompt);

            let (outcome, _) = validate_and_persist_design_image(
                self.store.as_ref(),
                &worktree,
                &self.redactor,
                Some(&self.host_id),
                None,
                None,
                Some(task.project_id.clone()),
                &req.task_id,
                req.caller_session_id,
                req.caller_role,
                &generated.mime,
                &generated.bytes,
                Some(&final_prompt),
                now_ms,
            )
            .await
            .map_err(|e| format!("{:?}: {}", e.code, e.summary))?;

            match outcome {
                DesignAssetCommitOutcome::Produced { asset, mut envelope } => {
                    redact_stream_event(&mut envelope.event, &self.redactor);
                    let _ = self.broadcast_tx.send(*envelope);
                    Ok(McpGenerateImageReply {
                        task_id: asset.task_id,
                        blake3_hex: asset.blake3_hex,
                        rel_path: asset.rel_path,
                        mime: asset.mime,
                        width: asset.width,
                        height: asset.height,
                        byte_len: asset.byte_len,
                        state: "pending".to_owned(),
                    })
                }
                DesignAssetCommitOutcome::Duplicate { .. } => {
                    Err("DUPLICATE_DESIGN_ASSET".to_owned())
                }
                DesignAssetCommitOutcome::TaskNotFound => {
                    Err(format!("TASK_NOT_FOUND: `{}`", req.task_id))
                }
            }
        })
    }
}

impl<S: HostStore, A: HarnessAdapter> MinimalTaskStreamPump<S, A> {
    async fn handle_generate_design_asset(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: String,
        prompt: String,
        reference_blake3: Option<String>,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        let clean_prompt = self.redactor.redact_cow(prompt.trim()).into_owned();
        if clean_prompt.chars().count() < MIN_DESIGN_PROMPT_CHARS {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                Some(HarnessKind::Codex),
            )
            .with_summary("请描述需要生成的界面布局与交互要素（至少 4 个字符）"));
        }
        let Some(task) = self
            .store
            .get_task(&task_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        else {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                Some(HarnessKind::Codex),
            )
            .with_summary("目标任务不存在，无法生成设计稿"));
        };
        if matches!(task.status, TaskStatus::Completed | TaskStatus::Cancelled) {
            return Err(AppError::from_code(
                ErrorCode::TaskAlreadyIdle,
                Some(self.host_id.clone()),
                Some(HarnessKind::Codex),
            )
            .with_summary("当前任务已结束，不可继续生成设计稿"));
        }
        let Some(ref generator) = self.design_generator else {
            return Err(AppError::from_code(
                ErrorCode::HarnessNotInstalled,
                Some(self.host_id.clone()),
                Some(HarnessKind::Codex),
            )
            .with_summary(
                "宿主机 Codex 订阅未登录或生图配额已耗尽，可直接上传本地参考设计稿继续下游实施",
            ));
        };

        let worktree = self.resolve_task_worktree(&task).await;
        // Acquire `SharedReader` lease so concurrent `Implementer` code writes remain unblocked (`FD-5`).
        let _read_lease = self.leases.acquire_shared_reader(&task_id).await;

        let reference_image = if let Some(ref_hash) = reference_blake3
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let (mut imgs, _) = TaskAssetStore::resolve_turn_attachments(
                self.store.as_ref(),
                &task_id,
                &worktree,
                &[ref_hash.to_owned()],
                Some(&self.host_id),
                Some(HarnessKind::Codex),
            )
            .await?;
            imgs.pop()
        } else {
            None
        };

        let generated = generator
            .generate_design_image(DesignImageRequest {
                host_id: self.host_id.clone(),
                task_id: task_id.clone(),
                worktree_path: worktree.clone(),
                prompt: clean_prompt.clone(),
                reference_image,
                channel_id: task.channel_id.clone(),
            })
            .await?;
        let final_prompt = generated.revised_prompt.unwrap_or(clean_prompt);

        let (outcome, _) = validate_and_persist_design_image(
            self.store.as_ref(),
            &worktree,
            &self.redactor,
            Some(&self.host_id),
            Some(cmd_id),
            Some(client_pubkey.to_owned()),
            Some(task.project_id.clone()),
            &task_id,
            None,
            RoleSlot::Designer,
            &generated.mime,
            &generated.bytes,
            Some(&final_prompt),
            now_ms,
        )
        .await?;

        match outcome {
            DesignAssetCommitOutcome::Produced {
                asset,
                mut envelope,
            } => {
                let seq = envelope.event_seq;
                redact_stream_event(&mut envelope.event, &self.redactor);
                let _ = self.broadcast_tx.send(*envelope);
                Ok(StreamCommandOutcome::DesignAssetProduced {
                    task_id,
                    asset,
                    event_seq: seq,
                })
            }
            DesignAssetCommitOutcome::Duplicate { result_seq } => {
                Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
            }
            DesignAssetCommitOutcome::TaskNotFound => Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                Some(HarnessKind::Codex),
            )
            .with_summary("目标任务不存在，无法落盘设计稿")),
        }
    }

    async fn handle_register_design_mockup(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: String,
        blake3_hex: String,
        title: Option<String>,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        let Some(task) = self
            .store
            .get_task(&task_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        else {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("目标任务不存在，无法登记参考设计稿"));
        };
        if matches!(task.status, TaskStatus::Completed | TaskStatus::Cancelled) {
            return Err(AppError::from_code(
                ErrorCode::TaskAlreadyIdle,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("当前任务已结束，不可继续登记参考设计稿"));
        }
        let worktree = self.resolve_task_worktree(&task).await;
        let _read_lease = self.leases.acquire_shared_reader(&task_id).await;

        let (asset, env_opt, is_dup) = promote_uploaded_design_mockup(
            self.store.as_ref(),
            &worktree,
            &self.redactor,
            Some(&self.host_id),
            cmd_id,
            client_pubkey.to_owned(),
            Some(task.project_id.clone()),
            &task_id,
            &blake3_hex,
            title.as_deref(),
            now_ms,
        )
        .await?;

        if is_dup {
            return Ok(StreamCommandOutcome::DuplicateIgnored { result_seq: 0 });
        }
        let event_seq = if let Some(mut env) = env_opt {
            let seq = env.event_seq;
            redact_stream_event(&mut env.event, &self.redactor);
            let _ = self.broadcast_tx.send(env);
            seq
        } else {
            0
        };
        Ok(StreamCommandOutcome::DesignAssetProduced {
            task_id,
            asset: Box::new(asset),
            event_seq,
        })
    }

    async fn handle_adopt_asset(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: String,
        blake3_hex: String,
        adopt: bool,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        let hash = blake3_hex.trim().to_ascii_lowercase();
        let outcome = self
            .store
            .commit_adopt_asset_idempotent(cmd_id, client_pubkey, &task_id, &hash, adopt, now_ms)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
        match outcome {
            AdoptAssetCommitOutcome::Updated {
                asset,
                mut envelope,
            } => {
                let seq = envelope.event_seq;
                redact_stream_event(&mut envelope.event, &self.redactor);
                let _ = self.broadcast_tx.send(*envelope);
                Ok(StreamCommandOutcome::DesignAssetDecided {
                    task_id,
                    blake3_hex: asset.blake3_hex,
                    state: asset.state,
                    already_converged: false,
                    event_seq: seq,
                })
            }
            AdoptAssetCommitOutcome::AlreadyConverged { asset, result_seq } => {
                Ok(StreamCommandOutcome::DesignAssetDecided {
                    task_id,
                    blake3_hex: asset.blake3_hex,
                    state: asset.state,
                    already_converged: true,
                    event_seq: result_seq,
                })
            }
            AdoptAssetCommitOutcome::Duplicate { result_seq } => {
                Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
            }
            AdoptAssetCommitOutcome::TaskTerminal { .. } => Err(AppError::from_code(
                ErrorCode::TaskAlreadyIdle,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("当前任务已结束，不可变更历史设计稿采用状态")),
            AdoptAssetCommitOutcome::NotFound => Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("未找到对应设计稿资产，无法更新采用状态")),
        }
    }

    fn resolve_task_manager(&self) -> Arc<TaskManager<S>> {
        if let Some(ref tm) = self.task_manager {
            return Arc::clone(tm);
        }
        let cfg = TaskManagerConfig {
            git_bin: self.git_bin.clone(),
            ..Default::default()
        };
        Arc::new(TaskManager::new(
            self.host_id.clone(),
            Arc::clone(&self.store),
            Arc::clone(&self.leases),
            cfg,
        ))
    }

    async fn count_active_project_execution_slots(
        &self,
        project_id: &str,
        exclude_task_id: Option<&str>,
    ) -> usize {
        let tasks = self
            .store
            .list_tasks(Some(project_id))
            .await
            .unwrap_or_default();
        let active_in_mem: std::collections::HashSet<String> = {
            let guard = self.tasks.lock().await;
            guard
                .iter()
                .filter(|(_, st)| st.active.is_some())
                .map(|(tid, _)| tid.clone())
                .collect()
        };
        tasks
            .into_iter()
            .filter(|t| {
                if exclude_task_id.is_some_and(|ex| ex == t.task_id) {
                    return false;
                }
                matches!(
                    t.status,
                    TaskStatus::Running | TaskStatus::AwaitingApproval
                ) || active_in_mem.contains(&t.task_id)
            })
            .count()
    }

    async fn has_conflicting_active_main_dir_write_task(
        &self,
        project_id: &str,
        repo_path: Option<&str>,
        exclude_task_id: &str,
    ) -> bool {
        let active_in_mem: std::collections::HashSet<String> = {
            let guard = self.tasks.lock().await;
            guard
                .iter()
                .filter(|(_, st)| st.active.is_some())
                .map(|(tid, _)| tid.clone())
                .collect()
        };
        let matching_project_ids: std::collections::HashSet<String> =
            if let Some(target_repo) = repo_path {
                let target_canon = std::fs::canonicalize(target_repo)
                    .unwrap_or_else(|_| PathBuf::from(target_repo));
                self.store
                    .list_projects()
                    .await
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|p| {
                        p.project_id == project_id
                            || p.repo_path == target_repo
                            || std::fs::canonicalize(&p.repo_path)
                                .unwrap_or_else(|_| PathBuf::from(&p.repo_path))
                                == target_canon
                    })
                    .map(|p| p.project_id)
                    .collect()
            } else {
                let mut s = std::collections::HashSet::new();
                s.insert(project_id.to_owned());
                s
            };
        let all_tasks = self.store.list_tasks(None).await.unwrap_or_default();
        all_tasks.into_iter().any(|other| {
            other.task_id != exclude_task_id
                && matching_project_ids.contains(&other.project_id)
                && other.work_mode == WorkMode::MainDir
                && other.permission_level != PermissionLevel::ReadOnly
                && !matches!(
                    other.status,
                    TaskStatus::Completed | TaskStatus::Cancelled | TaskStatus::Failed
                )
                && (other.status != TaskStatus::Queued || active_in_mem.contains(&other.task_id))
        })
    }

    /// Promotes queued Cron tasks whose owning project now has free `max_concurrent` slots
    /// while strictly obeying the `main_dir` active write mutex (`S-28` §4.2 / `domain-spec.md` §1.2).
    pub fn drain_queued_cron_turns<'a>(
        &'a self,
        now_ms: i64,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = usize> + Send + 'a>> {
        Box::pin(async move {
            let mut started = 0usize;
            let pending_all: Vec<(String, String, String)> = {
                let mut q = self.queued_cron_prompts.lock().await;
                q.drain(..).collect()
            };
            let mut remaining: Vec<(String, String, String)> = Vec::new();
            let mut promoted_main_dir_repos: std::collections::HashSet<String> =
                std::collections::HashSet::new();
            for (project_id, task_id, prompt) in pending_all {
                let Some(task) = self.store.get_task(&task_id).await.ok().flatten() else {
                    continue;
                };
                if matches!(task.status, TaskStatus::Completed | TaskStatus::Cancelled) {
                    continue;
                }
                let project = self.store.get_project(&project_id).await.ok().flatten();
                let max_concurrent = project
                    .as_ref()
                    .map(|p| p.max_concurrent.max(1) as usize)
                    .unwrap_or(3);
                let active = self
                    .count_active_project_execution_slots(&project_id, Some(&task_id))
                    .await;
                if active >= max_concurrent {
                    remaining.push((project_id, task_id, prompt));
                    continue;
                }
                let needs_main_dir_mutex = task.work_mode == WorkMode::MainDir
                    && task.permission_level != PermissionLevel::ReadOnly;
                let repo_key = project
                    .as_ref()
                    .map(|p| p.repo_path.clone())
                    .unwrap_or_else(|| project_id.clone());
                if needs_main_dir_mutex
                    && (promoted_main_dir_repos.contains(&repo_key)
                        || self
                            .has_conflicting_active_main_dir_write_task(
                                &project_id,
                                project.as_ref().map(|p| p.repo_path.as_str()),
                                &task_id,
                            )
                            .await)
                {
                    remaining.push((project_id, task_id, prompt));
                    continue;
                }
                if self
                    .handle_send_turn(
                        Uuid::now_v7(),
                        "cron-scheduler",
                        task_id.clone(),
                        prompt.clone(),
                        Vec::new(),
                        Vec::new(),
                        Some(task.last_turn_seq),
                        now_ms,
                    )
                    .await
                    .is_ok()
                {
                    if needs_main_dir_mutex {
                        promoted_main_dir_repos.insert(repo_key);
                    }
                    started = started.saturating_add(1);
                } else {
                    remaining.push((project_id, task_id, prompt));
                }
            }
            if !remaining.is_empty() {
                let mut q = self.queued_cron_prompts.lock().await;
                for item in remaining {
                    q.push_back(item);
                }
            }
            started
        })
    }

    async fn handle_upsert_cron_job(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        job_json: String,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        if let Some(result_seq) = self
            .store
            .find_dedup_seq(cmd_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            return Ok(StreamCommandOutcome::DuplicateIgnored { result_seq });
        }

        let candidate_id = serde_json::from_str::<CronJobSummary>(&job_json)
            .ok()
            .map(|j| j.cron_id.trim().to_owned())
            .filter(|s| !s.is_empty());
        let is_existing = if let Some(ref cid) = candidate_id {
            self.store
                .get_cron_job(cid)
                .await
                .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
                .is_some()
        } else {
            false
        };

        let prepared = validate_and_prepare_cron_job_upsert(
            &job_json,
            is_existing,
            now_ms,
            self.cron_clock.as_ref(),
            &self.redactor,
            Some(&self.host_id),
        )?;

        match self
            .store
            .upsert_cron_job_idempotent(cmd_id, client_pubkey, prepared, now_ms)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            UpsertCronJobOutcome::Applied {
                mut job,
                mut jobs,
                mut envelope,
            } => {
                redact_cron_job_summary(&mut job, &self.redactor);
                for item in &mut jobs {
                    redact_cron_job_summary(item, &self.redactor);
                }
                redact_stream_event(&mut envelope.event, &self.redactor);
                let event_seq = envelope.event_seq;
                let _ = self.broadcast_tx.send(*envelope);
                Ok(StreamCommandOutcome::CronJobUpserted {
                    job,
                    jobs,
                    event_seq,
                })
            }
            UpsertCronJobOutcome::ProjectNotFound => Err(AppError::from_code(
                ErrorCode::InvalidCronSchedule,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("所属项目不存在，请刷新项目列表后重试")),
            UpsertCronJobOutcome::Duplicate { result_seq } => {
                Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
            }
        }
    }

    async fn handle_set_cron_job_enabled(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        cron_id: String,
        enabled: bool,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        if let Some(result_seq) = self
            .store
            .find_dedup_seq(cmd_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            return Ok(StreamCommandOutcome::DuplicateIgnored { result_seq });
        }

        let Some(existing) = self
            .store
            .get_cron_job(&cron_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        else {
            return Err(AppError::from_code(
                ErrorCode::CronJobNotFound,
                Some(self.host_id.clone()),
                None,
            ));
        };

        let next_fire_when_enabled = if enabled {
            recompute_next_fire_for_enable(
                &existing,
                now_ms,
                self.cron_clock.as_ref(),
                Some(&self.host_id),
            )?
        } else {
            None
        };

        match self
            .store
            .set_cron_job_enabled_idempotent(
                cmd_id,
                client_pubkey,
                &cron_id,
                enabled,
                next_fire_when_enabled,
                now_ms,
            )
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            SetCronEnabledOutcome::Applied {
                mut jobs,
                mut envelope,
                ..
            } => {
                for item in &mut jobs {
                    redact_cron_job_summary(item, &self.redactor);
                }
                redact_stream_event(&mut envelope.event, &self.redactor);
                let event_seq = envelope.event_seq;
                let _ = self.broadcast_tx.send(*envelope);
                Ok(StreamCommandOutcome::CronJobEnabledChanged {
                    cron_id,
                    enabled,
                    jobs,
                    already_converged: false,
                    event_seq,
                })
            }
            SetCronEnabledOutcome::AlreadyConverged { result_seq, .. } => {
                let jobs = self.list_cron_jobs(None).await.unwrap_or_default();
                Ok(StreamCommandOutcome::CronJobEnabledChanged {
                    cron_id,
                    enabled,
                    jobs,
                    already_converged: true,
                    event_seq: result_seq,
                })
            }
            SetCronEnabledOutcome::MaxRunsReached => Err(AppError::from_code(
                ErrorCode::InvalidCronSchedule,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("该定时任务已达到最大执行次数上限，请编辑调高或清空最大次数后再启用")),
            SetCronEnabledOutcome::ExpiredOneShot => Err(AppError::from_code(
                ErrorCode::InvalidCronSchedule,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("一次性定时任务已完成执行，请编辑设置新的未来时间后再启用")),
            SetCronEnabledOutcome::NotFound => Err(AppError::from_code(
                ErrorCode::CronJobNotFound,
                Some(self.host_id.clone()),
                None,
            )),
            SetCronEnabledOutcome::Duplicate { result_seq } => {
                Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
            }
        }
    }

    async fn handle_delete_cron_job(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        cron_id: String,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        if let Some(result_seq) = self
            .store
            .find_dedup_seq(cmd_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            return Ok(StreamCommandOutcome::DuplicateIgnored { result_seq });
        }

        match self
            .store
            .delete_cron_job_idempotent(cmd_id, client_pubkey, &cron_id, now_ms)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            DeleteCronJobOutcome::Deleted {
                mut jobs,
                mut envelope,
            } => {
                for item in &mut jobs {
                    redact_cron_job_summary(item, &self.redactor);
                }
                redact_stream_event(&mut envelope.event, &self.redactor);
                let event_seq = envelope.event_seq;
                let _ = self.broadcast_tx.send(*envelope);
                Ok(StreamCommandOutcome::CronJobDeleted {
                    cron_id,
                    jobs,
                    event_seq,
                })
            }
            DeleteCronJobOutcome::NotFound => Err(AppError::from_code(
                ErrorCode::CronJobNotFound,
                Some(self.host_id.clone()),
                None,
            )),
            DeleteCronJobOutcome::Duplicate { result_seq } => {
                Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
            }
        }
    }

    async fn handle_set_task_mute(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: String,
        muted_until_ms: Option<i64>,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        if let Some(result_seq) = self
            .store
            .find_dedup_seq(cmd_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            return Ok(StreamCommandOutcome::DuplicateIgnored { result_seq });
        }

        match self
            .store
            .set_task_mute_idempotent(cmd_id, client_pubkey, &task_id, muted_until_ms, now_ms)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            SetTaskMuteOutcome::Applied {
                mut envelope,
                muted_until_ms,
            } => {
                redact_stream_event(&mut envelope.event, &self.redactor);
                let event_seq = envelope.event_seq;
                let _ = self.broadcast_tx.send(*envelope);
                Ok(StreamCommandOutcome::TaskMuteUpdated {
                    task_id,
                    muted_until_ms,
                    event_seq,
                })
            }
            SetTaskMuteOutcome::Duplicate { result_seq } => {
                Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
            }
            SetTaskMuteOutcome::TaskNotFound => Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("目标任务不存在或已被移除，请刷新任务列表")),
            SetTaskMuteOutcome::TaskTerminal => Err(AppError::from_code(
                ErrorCode::TaskAlreadyIdle,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("已完结任务无需设置通知静音")),
        }
    }

    /// Scans concluded (`Completed | Failed | Cancelled`) isolated worktrees for `S-30` GC preview.
    pub async fn preview_worktree_gc(&self) -> Result<Vec<WorktreeGcCandidate>, AppError> {
        preview_worktree_gc_candidates(&self.git_bin, self.store.as_ref(), &self.redactor, &self.host_id)
            .await
    }

    async fn handle_archive_task(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: String,
        archive: bool,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        if let Some(result_seq) = self
            .store
            .find_dedup_seq(cmd_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            return Ok(StreamCommandOutcome::DuplicateIgnored { result_seq });
        }

        if archive {
            let guard = self.tasks.lock().await;
            if guard.get(&task_id).and_then(|s| s.active.as_ref()).is_some() {
                return Err(AppError::from_code(
                    ErrorCode::TaskNotTerminalForArchive,
                    Some(self.host_id.clone()),
                    None,
                ));
            }
        }

        match self
            .store
            .set_task_archived_idempotent(cmd_id, client_pubkey, &task_id, archive, now_ms)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            SetTaskArchivedOutcome::Applied {
                mut envelope,
                archived,
                archived_at_ms,
            } => {
                redact_stream_event(&mut envelope.event, &self.redactor);
                let event_seq = envelope.event_seq;
                let _ = self.broadcast_tx.send(*envelope);
                Ok(StreamCommandOutcome::TaskArchived {
                    task_id,
                    archived,
                    archived_at_ms,
                    event_seq,
                })
            }
            SetTaskArchivedOutcome::Duplicate { result_seq } => {
                Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
            }
            SetTaskArchivedOutcome::TaskNotFound => Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary("目标任务不存在或已被移除，请刷新任务列表")),
            SetTaskArchivedOutcome::TaskNotTerminal => Err(AppError::from_code(
                ErrorCode::TaskNotTerminalForArchive,
                Some(self.host_id.clone()),
                None,
            )),
        }
    }

    async fn handle_execute_worktree_gc(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_ids: Vec<String>,
        force_dirty: bool,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        let _gc_guard = self.worktree_gc_lock.lock().await;

        // Guard against any in-memory active turn before touching disk (`S-30` Non-Goals).
        {
            let guard = self.tasks.lock().await;
            for tid in &task_ids {
                if guard.get(tid).and_then(|s| s.active.as_ref()).is_some() {
                    return Err(AppError::from_code(
                        ErrorCode::TaskNotTerminalForArchive,
                        Some(self.host_id.clone()),
                        None,
                    ));
                }
            }
        }

        match execute_worktree_gc_on_host(
            &self.git_bin,
            self.store.as_ref(),
            &self.redactor,
            &self.host_id,
            cmd_id,
            client_pubkey,
            task_ids,
            force_dirty,
            now_ms,
        )
        .await?
        {
            WorktreeGcExecutionOutcome::Executed {
                cleaned_task_ids,
                skipped_dirty_task_ids,
                freed_bytes,
                mut envelope,
            } => {
                redact_stream_event(&mut envelope.event, &self.redactor);
                let event_seq = envelope.event_seq;
                let _ = self.broadcast_tx.send(*envelope);
                Ok(StreamCommandOutcome::WorktreeGcExecuted {
                    cleaned_task_ids,
                    skipped_dirty_task_ids,
                    freed_bytes,
                    event_seq,
                })
            }
            WorktreeGcExecutionOutcome::DuplicateIgnored { result_seq } => {
                Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn dispatch_cron_job_fire(
        &self,
        job: &CronJobSummary,
        trigger_kind: CronTriggerKind,
        coalesced_missed_count: u32,
        next_fire_at_ms_if_enabled: Option<i64>,
        disable_after_fire: bool,
        cmd_id: Option<Uuid>,
        client_pubkey: Option<&str>,
        now_ms: i64,
    ) -> Result<(CronRunRecord, Box<TaskDetail>, bool, u64), AppError> {
        let settings = self
            .store
            .get_effective_settings()
            .await
            .unwrap_or_else(|_| fallback_effective_settings(&self.host_id));
        let triple = job
            .payload
            .triple
            .clone()
            .unwrap_or_else(|| settings.default_triple.clone());
        let project = self
            .store
            .get_project(&job.project_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
            .ok_or_else(|| {
                AppError::from_code(
                    ErrorCode::InvalidCronSchedule,
                    Some(self.host_id.clone()),
                    None,
                )
                .with_summary("定时任务所属项目不存在，请刷新项目列表")
            })?;

        let manager = self.resolve_task_manager();
        let create_cmd = ClientCommandEnvelope {
            client_cmd_id: Uuid::now_v7(),
            host_id: self.host_id.clone(),
            client_pubkey_hex: client_pubkey.unwrap_or("cron-scheduler").to_owned(),
            issued_at_ms: now_ms,
            command: ClientCommand::CreateTask {
                project_id: job.project_id.clone(),
                title: job.payload.title.clone(),
                work_mode: job.payload.work_mode,
                base_branch: Some(project.default_branch.clone()),
                triple,
                channel_id: None,
                permission_level: job.payload.permission_level,
                team_template_id: job.payload.team_template_id.clone(),
            },
            ed25519_sig_hex: None,
        };
        let (created_task, created_seq) = match manager.handle_command(create_cmd, now_ms).await? {
            TaskCommandOutcome::TaskCreated { task, event_seq } => (task, event_seq),
            TaskCommandOutcome::DuplicateIgnored { result_seq } => {
                return Err(AppError::from_code(
                    ErrorCode::InternalError,
                    Some(self.host_id.clone()),
                    None,
                )
                .with_summary(format!("定时任务派发命中重复键（seq={result_seq}）")));
            }
            TaskCommandOutcome::TaskCancelled { .. } => {
                return Err(AppError::from_code(
                    ErrorCode::InternalError,
                    Some(self.host_id.clone()),
                    None,
                ));
            }
        };

        // Forward `TaskCreated` envelope onto stream pump subscribers so every client receives
        // monotonic `TaskCreated` -> `CronJobFired` -> `CronJobsUpdated` -> `TurnStarted`.
        if let Ok(replayed) = self
            .store
            .replay_since(created_seq.saturating_sub(1), 8)
            .await
        {
            for mut env in replayed {
                if env.event_seq == created_seq {
                    redact_stream_event(&mut env.event, &self.redactor);
                    let _ = self.broadcast_tx.send(env);
                    break;
                }
            }
        }

        let run = CronRunRecord {
            run_id: format!("cron-run-{}", Uuid::now_v7().simple()),
            cron_id: job.cron_id.clone(),
            task_id: created_task.task_id.clone(),
            trigger_kind,
            coalesced_missed_count,
            fired_at_ms: now_ms,
        };

        let record_outcome = self
            .store
            .record_cron_job_fired(RecordCronFiredCommit {
                cmd_id,
                client_pubkey: client_pubkey.map(str::to_owned),
                cron_id: job.cron_id.clone(),
                run: run.clone(),
                next_fire_at_ms_if_enabled,
                force_disable: disable_after_fire,
                ts_ms: now_ms,
            })
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;

        let updated_seq = match record_outcome {
            RecordCronFiredOutcome::Recorded {
                mut fired_envelope,
                mut updated_envelope,
                ..
            } => {
                redact_stream_event(&mut fired_envelope.event, &self.redactor);
                redact_stream_event(&mut updated_envelope.event, &self.redactor);
                let seq = updated_envelope.event_seq;
                let _ = self.broadcast_tx.send(*fired_envelope);
                let _ = self.broadcast_tx.send(*updated_envelope);
                seq
            }
            RecordCronFiredOutcome::NotFound => {
                return Err(AppError::from_code(
                    ErrorCode::CronJobNotFound,
                    Some(self.host_id.clone()),
                    None,
                ));
            }
            RecordCronFiredOutcome::Duplicate { result_seq } => result_seq,
        };

        // Respect project `max_concurrent` concurrency cap (`S-28` Non-Goals / §4.2):
        // if project slots are saturated, keep task cleanly `Queued` and promote once a slot frees.
        let max_concurrent = project.max_concurrent.max(1) as usize;
        let active_slots = self
            .count_active_project_execution_slots(&job.project_id, Some(&created_task.task_id))
            .await;

        let queued_for_slot = if active_slots >= max_concurrent {
            let mut q = self.queued_cron_prompts.lock().await;
            q.push_back((
                job.project_id.clone(),
                created_task.task_id.clone(),
                job.payload.prompt.clone(),
            ));
            true
        } else {
            let _ = self
                .handle_send_turn(
                    Uuid::now_v7(),
                    client_pubkey.unwrap_or("cron-scheduler"),
                    created_task.task_id.clone(),
                    job.payload.prompt.clone(),
                    Vec::new(),
                    Vec::new(),
                    Some(0),
                    now_ms + 1,
                )
                .await;
            false
        };

        Ok((run, created_task, queued_for_slot, updated_seq))
    }

    async fn handle_trigger_cron_now(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        cron_id: String,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        let _cron_lock = self.cron_dispatch_lock.lock().await;
        if let Some(result_seq) = self
            .store
            .find_dedup_seq(cmd_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            return Ok(StreamCommandOutcome::DuplicateIgnored { result_seq });
        }

        let Some(job) = self
            .store
            .get_cron_job(&cron_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        else {
            return Err(AppError::from_code(
                ErrorCode::CronJobNotFound,
                Some(self.host_id.clone()),
                None,
            ));
        };

        let next_if_enabled = if job.enabled {
            if let Some(expr) = job.schedule_expr.as_deref() {
                parse_five_field_cron(expr, None).ok().and_then(|cron| {
                    next_cron_fire_after_ms(&cron, now_ms, self.cron_clock.timezone_mode())
                })
            } else {
                job.next_fire_at_ms
            }
        } else {
            None
        };

        let (run, task, queued_for_slot, event_seq) = self
            .dispatch_cron_job_fire(
                &job,
                CronTriggerKind::ManualTrial,
                0,
                next_if_enabled,
                false,
                Some(cmd_id),
                Some(client_pubkey),
                now_ms,
            )
            .await?;

        Ok(StreamCommandOutcome::CronJobTriggered {
            cron_id,
            run,
            task,
            queued_for_slot,
            event_seq,
        })
    }

    /// Boot/wake missed-window reconciliation state machine (`S-28` §一 #2, zero-avalanche):
    /// - `Queue`: coalesces all `K >= 1` missed windows into strictly `1` task (`MissedCoalesced`, `coalesced_missed_count = K`) and advances `next_fire_at_ms > now_ms`.
    /// - `Skip`: spawns `0` tasks and advances `next_fire_at_ms > now_ms`.
    /// - `RunOnce`: fires `1` task & disables if within `grace_window_ms` (default `24h`), else disables without firing.
    pub async fn reconcile_missed_cron_windows(
        &self,
        now_ms: i64,
    ) -> Result<Vec<CronRunRecord>, AppError> {
        self.run_cron_reconcile_pass(now_ms, true).await
    }

    /// Periodic scheduler tick evaluating due local `CronJob`s and draining queued concurrency slots (`S-28`).
    pub async fn tick_cron_scheduler(&self, now_ms: i64) -> Result<Vec<CronRunRecord>, AppError> {
        let _ = self.drain_queued_cron_turns(now_ms).await;
        self.run_cron_reconcile_pass(now_ms, false).await
    }

    async fn run_cron_reconcile_pass(
        &self,
        now_ms: i64,
        treat_due_as_boot_recovery: bool,
    ) -> Result<Vec<CronRunRecord>, AppError> {
        let _cron_lock = self.cron_dispatch_lock.lock().await;
        let jobs = self
            .store
            .list_cron_jobs(None)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
        let mut fired_runs = Vec::new();

        for job in jobs {
            match evaluate_cron_due_window(
                &job,
                now_ms,
                self.cron_clock.as_ref(),
                treat_due_as_boot_recovery,
            ) {
                CronReconcileDecision::NotDue => {}
                CronReconcileDecision::SkipAndAdvance {
                    next_fire_at_ms,
                    enabled,
                } => {
                    if let Ok(Some(mut env)) = self
                        .store
                        .advance_cron_job_schedule(&job.cron_id, enabled, next_fire_at_ms, now_ms)
                        .await
                    {
                        redact_stream_event(&mut env.event, &self.redactor);
                        let _ = self.broadcast_tx.send(env);
                    }
                }
                CronReconcileDecision::ExpireAndDisable => {
                    if let Ok(Some(mut env)) = self
                        .store
                        .advance_cron_job_schedule(&job.cron_id, false, None, now_ms)
                        .await
                    {
                        redact_stream_event(&mut env.event, &self.redactor);
                        let _ = self.broadcast_tx.send(env);
                    }
                }
                CronReconcileDecision::FireOnce {
                    trigger_kind,
                    coalesced_missed_count,
                    next_fire_at_ms,
                    disable_after_fire,
                } => {
                    match self
                        .dispatch_cron_job_fire(
                            &job,
                            trigger_kind,
                            coalesced_missed_count,
                            next_fire_at_ms,
                            disable_after_fire,
                            None,
                            None,
                            now_ms,
                        )
                        .await
                    {
                        Ok((run, _, _, _)) => fired_runs.push(run),
                        Err(err) if err.code == ErrorCode::WorkspaceMainDirBusy => {
                            // Never trample an active `main_dir` write task (`S-28` §4.2);
                            // advance schedule past missed window without spin-looping.
                            let next_enabled = !disable_after_fire && next_fire_at_ms.is_some();
                            if let Ok(Some(mut env)) = self
                                .store
                                .advance_cron_job_schedule(
                                    &job.cron_id,
                                    next_enabled,
                                    if next_enabled { next_fire_at_ms } else { None },
                                    now_ms,
                                )
                                .await
                            {
                                redact_stream_event(&mut env.event, &self.redactor);
                                let _ = self.broadcast_tx.send(env);
                            }
                        }
                        Err(_) => {
                            // Isolate per-job dispatch error so sibling CronJobs still reconcile.
                        }
                    }
                }
            }
        }

        Ok(fired_runs)
    }
}

fn fallback_effective_settings(host_id: &str) -> cc_protocol::EffectiveSettings {
    cc_protocol::EffectiveSettings {
        host_id: host_id.to_owned(),
        default_triple: ExecutorTriple {
            harness: HarnessKind::Claude,
            model_id: "claude-sonnet-4-6".to_owned(),
            effort: EffortLevel::High,
        },
        permission_level: PermissionLevel::Supervised,
        disposal_policy: DisposalPolicy::CreatePr,
        relay_url: None,
        managed_clone_root: "~/.cc-agent-rs/repos".to_owned(),
        dnd_start_hhmm: None,
        dnd_end_hhmm: None,
        dnd_timezone: None,
        equivalence_groups: cc_protocol::builtin_equivalence_groups(),
        quota_warning_pct: 80,
    }
}

fn redact_in_place(s: &mut String, redactor: &SecretRedactor) {
    if let std::borrow::Cow::Owned(cleaned) = redactor.redact_cow(s) {
        *s = cleaned;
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

/// Exhaustively redacts every free-form string across all `DomainEvent` variants before SQLite WAL
/// persistence, FTS5 indexing, or wire broadcast (`CODING_STANDARDS.md#CS-10`).
pub fn redact_stream_event(event: &mut DomainEvent, redactor: &SecretRedactor) {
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
            if let RoleSlot::Custom(custom_role) = role {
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
        DomainEvent::ExecutorSwitched { to, channel_id, .. } => {
            redact_in_place(&mut to.model_id, redactor);
            if let Some(ch) = channel_id {
                redact_in_place(ch, redactor);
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
            if let RoleSlot::Custom(custom_role) = role {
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
        | DomainEvent::V1ProjectsImported { .. }
        | DomainEvent::LearningItemDeleted { .. } => {}
        DomainEvent::LearningEpisodeCaptured { episode } => {
            redact_in_place(&mut episode.sanitized_text, redactor);
        }
        DomainEvent::LearningItemUpserted { item, .. }
        | DomainEvent::LearningRevisionRolledBack { item, .. } => {
            redact_in_place(&mut item.title, redactor);
            redact_in_place(&mut item.content, redactor);
            for glob in &mut item.trigger_globs {
                redact_in_place(glob, redactor);
            }
        }
        DomainEvent::SelfEvolutionConfigUpdated { .. }
        | DomainEvent::MemoryDistillationStarted { .. }
        | DomainEvent::MemoryDistillationCompleted { .. } => {
            crate::memory_distiller::redact_distillation_event(event, redactor);
        }
        DomainEvent::OptimizationFeatureTreeUpdated { .. }
        | DomainEvent::OptimizationConfigUpdated { .. }
        | DomainEvent::OptimizationFindingUpserted { .. }
        | DomainEvent::OptimizationRunUpdated { .. } => {
            crate::optimizer_scheduler::redact_optimization_event(event, redactor);
        }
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
            if let Some(state) = goal_state {
                redact_goal_state(state, redactor);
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
                redact_plan_dag(p, redactor);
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
                redact_supervisor_escalation(esc, redactor);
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
                redact_goal_state(gs, redactor);
            }
            if let Some(plan) = &mut task.active_plan {
                redact_plan_dag(plan, redactor);
            }
            if let Some(topology) = &mut task.team_topology {
                redact_team_topology(topology, redactor);
            }
        }
        DomainEvent::TeamTemplatesUpdated { templates } => {
            for tpl in templates {
                redact_team_template(tpl, redactor);
            }
        }
        DomainEvent::TeamTopologyUpdated { topology } => {
            redact_team_topology(topology, redactor);
        }
        DomainEvent::AgentsMdSyncProposed { proposal } => {
            redact_agents_md_proposal(proposal, redactor);
        }
        DomainEvent::AgentsMdSyncDecided { decided_by, .. } => {
            if let Some(by) = decided_by {
                redact_in_place(by, redactor);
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
            if let Some(url) = pr_url {
                redact_in_place(url, redactor);
            }
            if let Some(url) = compare_url {
                redact_in_place(url, redactor);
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
