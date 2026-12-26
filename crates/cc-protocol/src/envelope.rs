use crate::domain::{
    ApprovalResolution, AssetState, ChangedFileSummary, ClientForm, ContextMention,
    DiffCommentItem, DiffSide, DisposalPolicy, EffectiveSettings, ExecutorTriple,
    GoalControlAction, GoalStateSnapshot, HarnessKind, OfflineSkipReason, PermissionLevel,
    ProjectSummary, QuotaHealth, RiskLevel, RoleSlot, RollbackStrategy, SafeSwitchbackState,
    SecurityPostureReport, SessionTrustRule, SteerMode, SupervisorTrigger, TaskDetail, TaskStatus,
    ToolCategory, TurnErrorCategory, WorkMode,
};
use crate::error::AppError;
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

/// Any write command envelope sent from Desktop / iOS PWA / Offline Mailbox to Host (`roadmap-rs.md` §2.1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ClientCommandEnvelope {
    /// UUIDv7 global idempotency key; Host enforces Exactly-Once execution via `cmd_dedup_log`.
    pub client_cmd_id: Uuid,
    pub host_id: String,
    pub client_pubkey_hex: String,
    pub issued_at_ms: i64,
    pub command: ClientCommand,
    /// Ed25519 signature over `(client_cmd_id || host_id || issued_at_ms || blake3(named_rmp(command)))`.
    /// Optional on live authenticated channels; mandatory for Sealed Offline Mailbox frames.
    #[serde(default)]
    pub ed25519_sig_hex: Option<String>,
}

/// Monotonic Host event envelope assigned `(host_id, event_seq)` before broadcast & WAL commit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct EventEnvelope {
    pub host_id: String,
    pub event_seq: u64,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub task_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    pub ts_ms: i64,
    #[serde(default)]
    pub causality_cmd_id: Option<Uuid>,
    pub event: DomainEvent,
}

/// Complete v2.0 top-level client command union covering `S-01`..`S-38+` (`roadmap-rs.md` §2.1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientCommand {
    // M0: Pairing, revocation & offline mailbox cancel
    /// Submits a one-time pairing slot handshake (`S-35` live daemon pairing over IPC/WSS).
    CompletePairingHandshake {
        request: crate::domain::PairingHandshakeRequest,
        #[serde(default)]
        auto_confirm_sas: bool,
    },
    RevokeAuthorizedClient {
        client_pubkey_hex: String,
    },
    RevokeOfflineCommand {
        target_cmd_id: Uuid,
    },
    // M1: Doctor, settings, projects, tasks, turns, approvals, diff comments, disposal & rollback
    RunHostDoctor,
    UpdateHostSettings {
        patch_json: String,
    },
    RegisterProject {
        repo_path: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        default_branch: Option<String>,
        #[serde(default)]
        init_if_missing: bool,
    },
    CloneProject {
        repo_url: String,
        #[serde(default)]
        target_dir_name: Option<String>,
    },
    CancelCloneProject {
        clone_job_id: String,
    },
    UpdateProjectSettings {
        project_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        default_branch: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        safe_commands: Option<Vec<String>>,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            with = "crate::domain::double_option"
        )]
        #[ts(optional, type = "string | null")]
        deploy_command: Option<Option<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        max_concurrent: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        fallback_chain: Option<Vec<ExecutorTriple>>,
    },
    CreateTask {
        project_id: String,
        title: String,
        work_mode: WorkMode,
        #[serde(default)]
        base_branch: Option<String>,
        triple: ExecutorTriple,
        #[serde(default)]
        channel_id: Option<String>,
        #[serde(default)]
        permission_level: Option<PermissionLevel>,
        #[serde(default)]
        team_template_id: Option<String>,
    },
    CancelTask {
        task_id: String,
    },
    SendTurn {
        task_id: String,
        prompt: String,
        #[serde(default)]
        mentions: Vec<ContextMention>,
        #[serde(default)]
        asset_hashes: Vec<String>,
        #[serde(default)]
        expected_last_turn_seq: Option<u32>,
    },
    SteerTurn {
        task_id: String,
        text: String,
        #[serde(default)]
        force_preempt: bool,
    },
    InterruptTask {
        task_id: String,
    },
    /// Starts a fresh session thread in the same Worktree without altering code files (`/new`, `S-12`).
    ResetTaskSession {
        task_id: String,
    },
    /// Resumes a turn safely suspended in `PausedStandby` (e.g. after `HARNESS_AUTH_EXPIRED` relogin or `HARNESS_BOOT_TIMEOUT`, `S-17` §五).
    ResumeSuspendedTurn {
        task_id: String,
    },
    RollbackTurn {
        task_id: String,
        target_turn_seq: u32,
        strategy: RollbackStrategy,
    },
    ResolveApproval {
        approval_id: String,
        decision: ApprovalResolution,
        #[serde(default)]
        updated_input_json: Option<String>,
        #[serde(default)]
        trust_prefix: Option<String>,
    },
    RevokeSessionTrust {
        task_id: String,
        #[serde(default)]
        rule_id: Option<String>,
    },
    AddDiffComment {
        task_id: String,
        rel_path: String,
        line_no: u32,
        side: DiffSide,
        body: String,
    },
    UpdateDiffComment {
        task_id: String,
        comment_id: String,
        body: String,
    },
    DeleteDiffComment {
        task_id: String,
        comment_id: String,
    },
    SubmitDiffCommentsBatch {
        task_id: String,
        comment_ids: Vec<String>,
    },
    DisposeTask {
        task_id: String,
        policy: DisposalPolicy,
    },
    // M2-M5: Hot-switch, external takeover, Goal 2.0, plans, assets, Cron, archive & GC
    SwitchExecutor {
        task_id: String,
        target: ExecutorTriple,
        #[serde(default)]
        channel_id: Option<String>,
        #[serde(default)]
        enable_safe_switchback: bool,
    },
    /// Non-interrupting cancellation of an armed or pending safe-point switchback (`S-21` §三/§五).
    CancelSafeSwitchback {
        task_id: String,
    },
    TakeoverExternalSession {
        external_id: String,
        harness: HarnessKind,
    },
    ReleaseExternalSession {
        task_id: String,
    },
    /// Idempotently syncs delta dialogue entries appended externally since `synced_cursor_bytes` (`S-22` §三/§五).
    SyncExternalSessionDelta {
        task_id: String,
    },
    ControlGoal {
        task_id: String,
        action: GoalControlAction,
    },
    DecidePlan {
        plan_id: String,
        approved: bool,
        #[serde(default)]
        feedback: Option<String>,
    },
    UpsertTeamTemplate {
        template: crate::domain::TeamTemplateDto,
    },
    DeleteTeamTemplate {
        template_id: String,
    },
    DecideAgentsMdSync {
        task_id: String,
        proposal_id: String,
        approved: bool,
    },
    TriggerSupervisorNow {
        task_id: String,
    },
    ResolveSupervisorEscalation {
        task_id: String,
        escalation_id: String,
        #[serde(default)]
        steer_prompt: Option<String>,
        #[serde(default)]
        pause_task: bool,
    },
    GenerateDesignAsset {
        task_id: String,
        prompt: String,
        #[serde(default)]
        reference_blake3: Option<String>,
    },
    RegisterDesignMockup {
        task_id: String,
        blake3_hex: String,
        #[serde(default)]
        title: Option<String>,
    },
    AdoptAsset {
        task_id: String,
        blake3_hex: String,
        adopt: bool,
    },
    UpsertCronJob {
        job_json: String,
    },
    SetCronJobEnabled {
        cron_id: String,
        enabled: bool,
    },
    DeleteCronJob {
        cron_id: String,
    },
    TriggerCronNow {
        cron_id: String,
    },
    SetTaskMute {
        task_id: String,
        #[serde(default)]
        muted_until_ms: Option<i64>,
    },
    ArchiveTask {
        task_id: String,
        archive: bool,
    },
    ExecuteWorktreeGc {
        task_ids: Vec<String>,
        #[serde(default)]
        force_dirty: bool,
    },
    /// Atomically tightens local Host data directory & key/DB file permissions (`S-33` §五).
    TightenDataDirPermissions,
    /// Strictly read-only import of selected v1 JSON project manifest entries into `~/.cc-agent-rs/host.db` (`S-34` §五).
    ImportV1Projects {
        manifest_path: String,
        #[serde(default)]
        selected_repo_paths: Vec<String>,
    },
    /// Records formal v2 cutover sign-off into `host_settings["cutover_signoff"]` once all blocking gates pass (`S-34` §五).
    RecordCutoverSignOff {
        checklist_digest_blake3: String,
        #[serde(default)]
        note: Option<String>,
    },
    /// Creates, revises, or semantically merges a System 1 self-evolution memory item (`S-38` / `FD-8`).
    UpsertLearningItem {
        input: Box<crate::domain::LearningItemUpsertInput>,
    },
    /// Rolls back a System 1 memory item to a historical revision node (`S-38` / `FD-8`).
    RollbackLearningRevision {
        item_id: String,
        target_revision_no: u32,
        #[serde(default)]
        reason: Option<String>,
    },
    /// Removes a System 1 memory item and cleans up its whitelisted file if applicable (`S-38`).
    DeleteLearningItem {
        item_id: String,
    },
    /// E2EE client-relayed multi-host merge of Global System 1 memory items (`S-38` / `FD-8 §8.1`).
    SyncGlobalMemoryBundle {
        #[serde(default)]
        items: Vec<crate::domain::LearningItemDto>,
    },
    /// Updates Host-local System 1 3-tier distillation rotation & schedule config (`S-39` / `FD-8 §8.2`).
    UpdateSelfEvolutionConfig {
        config: Box<crate::domain::SelfEvolutionConfigDto>,
    },
    /// Manually triggers a Single-Flight asynchronous System 1 memory distillation run (`S-39` / `FD-8 §8.2`).
    TriggerMemoryDistillation {
        #[serde(default)]
        project_id: Option<String>,
    },
    /// Initializes (built-in `cc-agent-rs` full-stack tree or third-party auto-synthesis) a hard-capped 3-level Feature Tree (`S-40` / `FD-9 §9.1`).
    InitOptimizationFeatureTree {
        project_id: String,
    },
    /// Updates project-scoped System 2 self-optimization scheduler & model config (`S-40` / `FD-9`).
    UpdateOptimizationConfig {
        config: Box<crate::domain::ProjectOptimizationConfigDto>,
    },
    /// Submits user `/feedback` into a project's System 2 `Findings Backlog` with redaction & Jaccard dedup (`S-40` / `FD-9 §9.2`).
    SubmitOptimizationFeedback {
        project_id: String,
        #[serde(default)]
        node_key: Option<String>,
        #[serde(default)]
        file_path: Option<String>,
        #[serde(default)]
        severity: Option<crate::domain::OptimizationFindingSeverity>,
        body: String,
    },
    /// Launches a single-worktree 6-role System 2 self-optimization run (`S-41` / `FD-9 §9.3`).
    StartOptimizationRun {
        input: crate::domain::StartOptimizationRunInput,
    },
    /// Approves and merges a `review_ready` isolated optimization branch into the project default branch (`S-41` / `FD-9 §9.3`).
    ApproveOptimizationMerge {
        project_id: String,
        run_id: String,
    },
    /// Discards an unmerged optimization run, cleans up its sandbox worktree, and releases findings (`S-41` / `FD-9 §9.3`).
    DiscardOptimizationRun {
        project_id: String,
        run_id: String,
        #[serde(default)]
        reason: Option<String>,
    },
}

/// Complete v2.0 normalized domain event primitives (`roadmap-rs.md` §2.1 & `domain-spec.md` §1.4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DomainEvent {
    AuthorizedClientUpdated {
        client_pubkey_hex: String,
        device_alias: String,
        client_form: ClientForm,
        #[serde(default)]
        revoked: bool,
    },
    TurnStarted {
        turn_seq: u32,
        role: RoleSlot,
        triple: ExecutorTriple,
        #[serde(default)]
        prompt: String,
        #[serde(default)]
        mentions: Vec<ContextMention>,
        #[serde(default)]
        asset_hashes: Vec<String>,
        #[serde(default)]
        missing_mentions: Vec<String>,
    },
    TurnCompleted {
        turn_seq: u32,
        token_in: u64,
        token_out: u64,
        context_usage_pct: f32,
        duration_ms: u64,
    },
    TurnFailed {
        turn_seq: u32,
        category: TurnErrorCategory,
        error: AppError,
        retryable: bool,
    },
    TurnSteered {
        turn_seq: u32,
        mode: SteerMode,
        text: String,
        #[serde(default)]
        waiting_tool_call_id: Option<String>,
    },
    TurnRolledBack {
        target_turn_seq: u32,
        strategy: RollbackStrategy,
        restored_files: u32,
        kept_external_files: u32,
        #[serde(default)]
        restored_prompt: Option<String>,
        #[serde(default)]
        restored_mentions: Vec<ContextMention>,
        #[serde(default)]
        restored_asset_hashes: Vec<String>,
    },
    ThinkingDelta {
        text: String,
    },
    ThinkingCompleted {
        summary_lines: u32,
        duration_ms: u64,
    },
    MessageDelta {
        text: String,
    },
    MessageCompleted {
        full_text: String,
        tps: f32,
    },
    ToolCallStarted {
        call_id: String,
        category: ToolCategory,
        title: String,
        summary: String,
    },
    ToolCallOutputDelta {
        call_id: String,
        chunk: String,
    },
    ToolCallCompleted {
        call_id: String,
        ok: bool,
        duration_ms: u64,
        #[serde(default)]
        exit_code: Option<i32>,
        #[serde(default)]
        output_truncated: bool,
    },
    FileEdited {
        rel_path: String,
        additions: u32,
        deletions: u32,
    },
    WorkspaceDiffUpdated {
        changed_files: Vec<ChangedFileSummary>,
    },
    DiffCommentsUpdated {
        comments: Vec<DiffCommentItem>,
    },
    ApprovalRequested {
        approval_id: String,
        risk: RiskLevel,
        tool_name: String,
        input_json: String,
        supports_updated_input: bool,
        #[serde(default)]
        session_trust_prefix: Option<String>,
        #[serde(default)]
        hibernated: bool,
    },
    ApprovalResolved {
        approval_id: String,
        decision: ApprovalResolution,
        decided_by: String,
        #[serde(default)]
        updated_input_json: Option<String>,
    },
    ApprovalHibernated {
        approval_id: String,
    },
    SessionTrustUpdated {
        rules: Vec<SessionTrustRule>,
    },
    PlanSubmitted {
        plan_id: String,
        steps_json: String,
        #[serde(default)]
        summary: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        plan: Option<Box<crate::domain::PlanDagSnapshot>>,
    },
    PlanDecided {
        plan_id: String,
        approved: bool,
        #[serde(default)]
        feedback: Option<String>,
        #[serde(default)]
        decided_by: Option<String>,
    },
    TeamTemplatesUpdated {
        templates: Vec<crate::domain::TeamTemplateDto>,
    },
    TeamTopologyUpdated {
        topology: Box<crate::domain::TaskTeamTopologySnapshot>,
    },
    AgentsMdSyncProposed {
        proposal: Box<crate::domain::AgentsMdSyncProposalDto>,
    },
    AgentsMdSyncDecided {
        proposal_id: String,
        approved: bool,
        #[serde(default)]
        decided_by: Option<String>,
    },
    QuotaUpdated {
        harness: HarnessKind,
        channel_id: String,
        usage_pct: f32,
        health: QuotaHealth,
        #[serde(default)]
        resets_at_ms: Option<i64>,
    },
    HandoffPrepared {
        from: ExecutorTriple,
        authoritative_verbatim: bool,
        artifact_path: String,
        #[serde(default)]
        preview_markdown: Option<String>,
    },
    ExecutorSwitched {
        from_session_id: String,
        to_session_id: String,
        to: ExecutorTriple,
        #[serde(default)]
        channel_id: Option<String>,
        lineage_count: u32,
    },
    SafeSwitchbackUpdated {
        #[serde(default)]
        state: Option<SafeSwitchbackState>,
    },
    GoalIterated {
        iteration: u32,
        #[serde(default)]
        verify_exit_code: Option<i32>,
        locked_ac_count: u32,
        total_ac_count: u32,
        rotated: bool,
        #[serde(default)]
        verify_output_excerpt: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        goal_state: Option<Box<GoalStateSnapshot>>,
        #[serde(default)]
        circuit_broken: bool,
    },
    SupervisorNoted {
        trigger: SupervisorTrigger,
        note: String,
        escalated: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        escalation: Option<crate::domain::SupervisorEscalationDto>,
    },
    AssetProduced {
        blake3_hex: String,
        mime: String,
        width: u32,
        height: u32,
        role: RoleSlot,
        state: AssetState,
        #[serde(default)]
        rel_path: Option<String>,
        #[serde(default)]
        byte_len: u64,
        #[serde(default)]
        prompt: Option<String>,
    },
    ExternalSessionSynced {
        external_id: String,
        harness: HarnessKind,
        locked_by_external: bool,
        delta_items: u32,
        #[serde(default)]
        released: bool,
        #[serde(default)]
        resume_command: Option<String>,
        #[serde(default)]
        appended_entries: Vec<crate::domain::ExternalPreviewEntry>,
    },
    OfflineCommandSkipped {
        client_cmd_id: Uuid,
        reason: OfflineSkipReason,
        #[serde(default)]
        restored_draft: Option<String>,
    },
    ProjectRegistered {
        project: ProjectSummary,
    },
    ProjectUpdated {
        project: ProjectSummary,
    },
    TaskCreated {
        task: TaskDetail,
    },
    TaskStatusChanged {
        status: TaskStatus,
        #[serde(default)]
        reason: Option<String>,
    },
    ProjectCloneProgress {
        clone_job_id: String,
        repo_url: String,
        phase: String,
        #[serde(default)]
        percent: Option<u8>,
        #[serde(default)]
        finished_project_id: Option<String>,
        #[serde(default)]
        error: Option<AppError>,
    },
    HostDoctorUpdated {
        tools_json: String,
        service_active: bool,
        #[serde(default)]
        discovered_models: Vec<crate::domain::HarnessModelDescriptor>,
        #[serde(default)]
        channels: Vec<crate::domain::HarnessChannelDescriptor>,
    },
    HostSettingsUpdated {
        settings: EffectiveSettings,
    },
    TaskDisposed {
        policy: DisposalPolicy,
        #[serde(default)]
        pr_url: Option<String>,
        #[serde(default)]
        compare_url: Option<String>,
        #[serde(default)]
        conflict_files: Vec<String>,
        #[serde(default)]
        deploy_output: Option<String>,
        #[serde(default)]
        error: Option<AppError>,
    },
    CronJobsUpdated {
        #[serde(default)]
        jobs: Vec<crate::domain::CronJobSummary>,
    },
    CronJobFired {
        cron_id: String,
        run: crate::domain::CronRunRecord,
    },
    TaskMuteUpdated {
        #[serde(default)]
        muted_until_ms: Option<i64>,
    },
    TaskArchived {
        archived: bool,
        #[serde(default)]
        archived_at_ms: Option<i64>,
    },
    WorktreeGcExecuted {
        #[serde(default)]
        cleaned_task_ids: Vec<String>,
        #[serde(default)]
        skipped_dirty_task_ids: Vec<String>,
        #[serde(default)]
        freed_bytes: u64,
    },
    SecurityPostureUpdated {
        report: Box<SecurityPostureReport>,
    },
    V1ProjectsImported {
        imported_count: u32,
        skipped_count: u32,
    },
    CutoverSignOffUpdated {
        signed_off_at_ms: i64,
        checklist_digest_blake3: String,
        #[serde(default)]
        note: Option<String>,
    },
    LearningEpisodeCaptured {
        episode: Box<crate::domain::LearningEpisodeDto>,
    },
    LearningItemUpserted {
        item: Box<crate::domain::LearningItemDto>,
        op: crate::domain::LearningRevisionOp,
    },
    LearningRevisionRolledBack {
        item: Box<crate::domain::LearningItemDto>,
        rolled_back_to_revision: u32,
    },
    LearningItemDeleted {
        item_id: String,
        scope: crate::domain::LearningScope,
        slug: String,
    },
    SelfEvolutionConfigUpdated {
        config: Box<crate::domain::SelfEvolutionConfigDto>,
    },
    MemoryDistillationStarted {
        run_id: String,
        trigger: crate::domain::DistillationTriggerKind,
        pending_episodes: u32,
        selected_triple: ExecutorTriple,
        tier_used: u8,
    },
    MemoryDistillationCompleted {
        summary: Box<crate::domain::DistillationRunSummaryDto>,
    },
    OptimizationFeatureTreeUpdated {
        project_id: String,
        node_count: u32,
    },
    OptimizationConfigUpdated {
        config: Box<crate::domain::ProjectOptimizationConfigDto>,
    },
    OptimizationFindingUpserted {
        finding: Box<crate::domain::OptimizationFindingDto>,
        deduplicated: bool,
    },
    OptimizationRunUpdated {
        run: Box<crate::domain::OptimizationRunDto>,
    },
}

impl DomainEvent {
    /// Stable snake_case kind label persisted in SQLite `event_log.kind`.
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::AuthorizedClientUpdated { .. } => "authorized_client_updated",
            Self::TurnStarted { .. } => "turn_started",
            Self::TurnCompleted { .. } => "turn_completed",
            Self::TurnFailed { .. } => "turn_failed",
            Self::TurnSteered { .. } => "turn_steered",
            Self::TurnRolledBack { .. } => "turn_rolled_back",
            Self::ThinkingDelta { .. } => "thinking_delta",
            Self::ThinkingCompleted { .. } => "thinking_completed",
            Self::MessageDelta { .. } => "message_delta",
            Self::MessageCompleted { .. } => "message_completed",
            Self::ToolCallStarted { .. } => "tool_call_started",
            Self::ToolCallOutputDelta { .. } => "tool_call_output_delta",
            Self::ToolCallCompleted { .. } => "tool_call_completed",
            Self::FileEdited { .. } => "file_edited",
            Self::WorkspaceDiffUpdated { .. } => "workspace_diff_updated",
            Self::DiffCommentsUpdated { .. } => "diff_comments_updated",
            Self::ApprovalRequested { .. } => "approval_requested",
            Self::ApprovalResolved { .. } => "approval_resolved",
            Self::ApprovalHibernated { .. } => "approval_hibernated",
            Self::SessionTrustUpdated { .. } => "session_trust_updated",
            Self::PlanSubmitted { .. } => "plan_submitted",
            Self::PlanDecided { .. } => "plan_decided",
            Self::TeamTemplatesUpdated { .. } => "team_templates_updated",
            Self::TeamTopologyUpdated { .. } => "team_topology_updated",
            Self::AgentsMdSyncProposed { .. } => "agents_md_sync_proposed",
            Self::AgentsMdSyncDecided { .. } => "agents_md_sync_decided",
            Self::QuotaUpdated { .. } => "quota_updated",
            Self::HandoffPrepared { .. } => "handoff_prepared",
            Self::ExecutorSwitched { .. } => "executor_switched",
            Self::SafeSwitchbackUpdated { .. } => "safe_switchback_updated",
            Self::GoalIterated { .. } => "goal_iterated",
            Self::SupervisorNoted { .. } => "supervisor_noted",
            Self::AssetProduced { .. } => "asset_produced",
            Self::ExternalSessionSynced { .. } => "external_session_synced",
            Self::OfflineCommandSkipped { .. } => "offline_command_skipped",
            Self::ProjectRegistered { .. } => "project_registered",
            Self::ProjectUpdated { .. } => "project_updated",
            Self::TaskCreated { .. } => "task_created",
            Self::TaskStatusChanged { .. } => "task_status_changed",
            Self::ProjectCloneProgress { .. } => "project_clone_progress",
            Self::HostDoctorUpdated { .. } => "host_doctor_updated",
            Self::HostSettingsUpdated { .. } => "host_settings_updated",
            Self::TaskDisposed { .. } => "task_disposed",
            Self::CronJobsUpdated { .. } => "cron_jobs_updated",
            Self::CronJobFired { .. } => "cron_job_fired",
            Self::TaskMuteUpdated { .. } => "task_mute_updated",
            Self::TaskArchived { .. } => "task_archived",
            Self::WorktreeGcExecuted { .. } => "worktree_gc_executed",
            Self::SecurityPostureUpdated { .. } => "security_posture_updated",
            Self::V1ProjectsImported { .. } => "v1_projects_imported",
            Self::CutoverSignOffUpdated { .. } => "cutover_sign_off_updated",
            Self::LearningEpisodeCaptured { .. } => "learning_episode_captured",
            Self::LearningItemUpserted { .. } => "learning_item_upserted",
            Self::LearningRevisionRolledBack { .. } => "learning_revision_rolled_back",
            Self::LearningItemDeleted { .. } => "learning_item_deleted",
            Self::SelfEvolutionConfigUpdated { .. } => "self_evolution_config_updated",
            Self::MemoryDistillationStarted { .. } => "memory_distillation_started",
            Self::MemoryDistillationCompleted { .. } => "memory_distillation_completed",
            Self::OptimizationFeatureTreeUpdated { .. } => "optimization_feature_tree_updated",
            Self::OptimizationConfigUpdated { .. } => "optimization_config_updated",
            Self::OptimizationFindingUpserted { .. } => "optimization_finding_upserted",
            Self::OptimizationRunUpdated { .. } => "optimization_run_updated",
        }
    }

    /// Extracts terminal searchable text for asynchronous FTS5 trigram indexing (`cc-db` `S-03`).
    pub fn searchable_text(&self) -> Option<String> {
        match self {
            Self::TurnStarted { prompt, .. } if !prompt.is_empty() => Some(prompt.clone()),
            Self::MessageCompleted { full_text, .. } => Some(full_text.clone()),
            Self::ToolCallStarted { title, summary, .. } => Some(format!("{title} {summary}")),
            Self::FileEdited { rel_path, .. } => Some(rel_path.clone()),
            Self::WorkspaceDiffUpdated { changed_files } if !changed_files.is_empty() => Some(
                changed_files
                    .iter()
                    .map(|f| f.rel_path.as_str())
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
            Self::DiffCommentsUpdated { comments } if !comments.is_empty() => Some(
                comments
                    .iter()
                    .map(|c| format!("{} {}", c.rel_path, c.body))
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
            Self::TurnSteered { text, .. } => Some(text.clone()),
            Self::AssetProduced {
                rel_path, prompt, ..
            } => {
                let mut parts: Vec<&str> = Vec::new();
                if let Some(p) = prompt.as_deref()
                    && !p.trim().is_empty()
                {
                    parts.push(p);
                }
                if let Some(rp) = rel_path.as_deref()
                    && !rp.trim().is_empty()
                {
                    parts.push(rp);
                }
                if parts.is_empty() {
                    None
                } else {
                    Some(parts.join(" "))
                }
            }
            Self::SupervisorNoted {
                note, escalation, ..
            } => {
                let mut parts: Vec<&str> = Vec::new();
                if !note.trim().is_empty() {
                    parts.push(note.as_str());
                }
                if let Some(esc) = escalation {
                    if !esc.summary.trim().is_empty() && esc.summary != *note {
                        parts.push(esc.summary.as_str());
                    }
                    if let Some(action) = esc.suggested_action.as_deref()
                        && !action.trim().is_empty()
                    {
                        parts.push(action);
                    }
                }
                if parts.is_empty() {
                    None
                } else {
                    Some(parts.join(" "))
                }
            }
            Self::TurnFailed { error, .. } => Some(error.summary.clone()),
            Self::ApprovalRequested {
                tool_name,
                input_json,
                ..
            } => Some(format!("{tool_name} {input_json}")),
            Self::ProjectRegistered { project } | Self::ProjectUpdated { project } => {
                Some(format!("{} {}", project.name, project.repo_path))
            }
            Self::TaskCreated { task } => Some(format!(
                "{} {}",
                task.title,
                task.branch_name.as_deref().unwrap_or("")
            )),
            Self::TaskStatusChanged { reason, .. } => reason.clone(),
            Self::HandoffPrepared {
                preview_markdown: Some(preview),
                ..
            } if !preview.is_empty() => Some(preview.clone()),
            Self::ExternalSessionSynced {
                appended_entries, ..
            } if !appended_entries.is_empty() => Some(
                appended_entries
                    .iter()
                    .map(|e| e.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
            Self::PlanSubmitted {
                steps_json,
                summary,
                plan,
                ..
            } => {
                let mut parts: Vec<&str> = Vec::new();
                if let Some(s) = summary.as_deref()
                    && !s.trim().is_empty()
                {
                    parts.push(s);
                }
                if let Some(p) = plan.as_deref() {
                    if let Some(ps) = p.summary.as_deref()
                        && !ps.trim().is_empty()
                    {
                        parts.push(ps);
                    }
                    for step in &p.steps {
                        if !step.title.trim().is_empty() {
                            parts.push(step.title.as_str());
                        }
                        if !step.goal.trim().is_empty() {
                            parts.push(step.goal.as_str());
                        }
                    }
                } else if !steps_json.trim().is_empty() {
                    parts.push(steps_json.as_str());
                }
                if parts.is_empty() {
                    None
                } else {
                    Some(parts.join(" "))
                }
            }
            Self::PlanDecided {
                feedback,
                decided_by,
                ..
            } => {
                let mut parts: Vec<&str> = Vec::new();
                if let Some(fb) = feedback.as_deref()
                    && !fb.trim().is_empty()
                {
                    parts.push(fb);
                }
                if let Some(by) = decided_by.as_deref()
                    && !by.trim().is_empty()
                {
                    parts.push(by);
                }
                if parts.is_empty() {
                    None
                } else {
                    Some(parts.join(" "))
                }
            }
            Self::TeamTemplatesUpdated { templates } if !templates.is_empty() => Some(
                templates
                    .iter()
                    .map(|t| t.name.as_str())
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
            Self::TeamTopologyUpdated { topology } => {
                let mut parts: Vec<&str> = Vec::new();
                if !topology.template_name.trim().is_empty() {
                    parts.push(topology.template_name.as_str());
                }
                for sub in &topology.subtasks {
                    if let Some(s) = sub.summary.as_deref()
                        && !s.trim().is_empty()
                    {
                        parts.push(s);
                    }
                }
                if parts.is_empty() {
                    None
                } else {
                    Some(parts.join(" "))
                }
            }
            Self::AgentsMdSyncProposed { proposal } => Some(format!(
                "AGENTS.md {} {}",
                proposal.rationale, proposal.unified_diff
            )),
            Self::AgentsMdSyncDecided { decided_by, .. } => decided_by
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(|by| format!("AGENTS.md {by}")),
            Self::GoalIterated {
                verify_output_excerpt,
                goal_state,
                ..
            } => {
                let mut parts: Vec<&str> = Vec::new();
                if let Some(gs) = goal_state.as_deref() {
                    if !gs.contract.objective.trim().is_empty() {
                        parts.push(gs.contract.objective.as_str());
                    }
                    if let Some(reason) = gs.status_reason.as_deref()
                        && !reason.trim().is_empty()
                    {
                        parts.push(reason);
                    }
                }
                if let Some(excerpt) = verify_output_excerpt.as_deref()
                    && !excerpt.trim().is_empty()
                {
                    parts.push(excerpt);
                }
                if parts.is_empty() {
                    None
                } else {
                    Some(parts.join(" "))
                }
            }
            Self::CronJobsUpdated { jobs } if !jobs.is_empty() => {
                let mut parts: Vec<&str> = Vec::new();
                for job in jobs {
                    if !job.payload.title.trim().is_empty() {
                        parts.push(job.payload.title.as_str());
                    }
                    if !job.payload.prompt.trim().is_empty() {
                        parts.push(job.payload.prompt.as_str());
                    }
                    if let Some(expr) = job.schedule_expr.as_deref()
                        && !expr.trim().is_empty()
                    {
                        parts.push(expr);
                    }
                }
                if parts.is_empty() {
                    None
                } else {
                    Some(parts.join(" "))
                }
            }
            Self::CronJobFired { cron_id, run } => {
                let text = format!("{cron_id} {}", run.task_id);
                if text.trim().is_empty() {
                    None
                } else {
                    Some(text)
                }
            }
            Self::LearningItemUpserted { item, .. }
            | Self::LearningRevisionRolledBack { item, .. } => {
                Some(format!("{} {} {}", item.slug, item.title, item.content))
            }
            Self::OptimizationFindingUpserted { finding, .. } => Some(format!(
                "{} {} {}",
                finding.file_path, finding.title, finding.evidence
            )),
            Self::OptimizationRunUpdated { run } => Some(format!(
                "{} {} {}",
                run.project_id,
                run.node_key,
                run.root_cause_excerpt.as_deref().unwrap_or("")
            )),
            Self::LearningEpisodeCaptured { .. }
            | Self::LearningItemDeleted { .. }
            | Self::SelfEvolutionConfigUpdated { .. }
            | Self::MemoryDistillationStarted { .. }
            | Self::MemoryDistillationCompleted { .. }
            | Self::OptimizationFeatureTreeUpdated { .. }
            | Self::OptimizationConfigUpdated { .. }
            | Self::SecurityPostureUpdated { .. }
            | Self::V1ProjectsImported { .. }
            | Self::CutoverSignOffUpdated { .. } => None,
            _ => None,
        }
    }
}
