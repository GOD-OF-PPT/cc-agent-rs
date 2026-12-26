use crate::error::{DbError, map_rusqlite_error};
use crate::fts::{build_matched_snippet, escape_fts5_phrase, escape_like_contains};
use crate::memory_store::{
    DeleteLearningItemOutcome, RollbackLearningRevisionOutcome, SyncGlobalMemoryBundleOutcome,
    UpdateSelfEvolutionConfigOutcome, UpsertLearningItemOutcome, append_learning_episode_tx,
    delete_learning_item_idempotent_tx, ensure_tasks_system_hidden_column,
    get_self_evolution_config_conn, list_harness_routing_priors_conn, list_learning_episodes_conn,
    list_learning_items_conn, list_learning_revisions_conn, mark_learning_episodes_status_tx,
    pending_episode_weight_for_task_conn, put_self_evolution_config_tx,
    record_harness_routing_outcome_tx, record_session_learning_attribution_tx,
    rollback_learning_revision_idempotent_tx, sync_global_memory_bundle_idempotent_tx,
    update_self_evolution_config_idempotent_tx, upsert_learning_item_idempotent_tx,
};
use crate::optimizer_store::{
    CommitOptimizationRunOutcome, FeatureNodeScheduleOutcomeUpdate, ReplaceFeatureTreeOutcome,
    SettleFindingsOutcome, StoredOptimizationRunRecord, UpdateOptimizationConfigOutcome,
    UpsertOptimizationFindingOutcome, backfill_optimization_run_diff_snapshot_tx,
    claim_findings_for_node_tx, commit_optimization_run_event_idempotent_tx,
    get_optimization_run_conn, get_project_optimization_config_conn,
    list_optimization_findings_conn, list_optimization_runs_conn, list_project_feature_nodes_conn,
    replace_project_feature_tree_idempotent_tx, settle_claimed_findings_for_run_tx,
    update_feature_node_schedule_outcome_tx, update_project_optimization_config_idempotent_tx,
    upsert_optimization_finding_idempotent_tx, upsert_optimization_run_tx,
};
use cc_protocol::{
    AgentsMdSyncProposalDto, AppError, ApprovalResolution, AssetState, AuthorizedClientSummary,
    ClientForm, ContextMention, CronJobPayload, CronJobSummary, CronMissedPolicy, CronRunRecord,
    CronTriggerKind, DEFAULT_QUOTA_WARNING_PCT, DiffCommentItem, DiffSide, DisposalPolicy,
    DomainEvent, EffectiveSettings, EffortLevel, EventEnvelope, ExecutorTriple,
    ExternalPreviewEntry, ExternalTakeoverInfo, GoalStateSnapshot, HarnessKind,
    HarnessRoutingPriorDto, HostDoctorReport, LearningEpisodeDto, LearningEpisodeStatus,
    LearningItemDto, LearningItemUpsertInput, LearningRevisionDto, LearningScope,
    OptimizationFindingDto, OptimizationFindingStatus,
    PendingApprovalSummary, PermissionLevel, PlanDagSnapshot, PlanDecisionStatus, PlanStepStatus,
    ProjectFeatureNodeDto, ProjectOptimizationConfigDto, ProjectSummary,
    QuotaHealth, QuotaSnapshotDto, RiskLevel, RoleSessionRuntimeSummary, RoleSlot, RoleSlotBinding,
    RollbackStrategy, SafeSwitchbackState, SearchHit, SelfEvolutionConfigDto,
    SessionLearningAttributionDto, SessionTrustRule, SubtaskDispatchSummary,
    SupervisorEscalationDto, SupervisorStatusSnapshot, SupervisorTrigger, TaskAssetSummary,
    TaskDetail, TaskStatus, TaskTeamTopologySnapshot, TeamTemplateDto, TurnCheckpointSummary,
    WorkMode, builtin_equivalence_groups, builtin_team_templates, is_archivable_terminal_status,
};
use rusqlite::{Connection, OpenFlags, TransactionBehavior, params};
use std::collections::BTreeMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use tokio::sync::{mpsc, oneshot};
use uuid::{Uuid, Version};

pub const HOST_SCHEMA_SQL: &str = include_str!("../migrations/0001_host_init.sql");
pub const SUPPORTED_USER_VERSION: i32 = 2;
pub const MAX_REPLAY_LIMIT: u32 = 2000;
pub const MAX_BEFORE_LIMIT: u32 = 200;
pub const SHORT_QUERY_SCAN_LIMIT: i64 = 5000;
const WRITER_CHANNEL_CAPACITY: usize = 4096;
const WRITER_MAX_BATCH: usize = 256;
/// Small background FTS chunk size so live writes stay < 1 ms during burst ingestion (`S-03` §4.2).
const FTS_INDEX_BATCH_SIZE: i64 = 256;
/// Larger chunk size used only during explicit deterministic `flush_fts()` calls.
const FTS_FLUSH_BATCH_SIZE: i64 = 4096;

/// Outcome of an atomic idempotent command commit (`HostStore::commit_idempotent`).
#[derive(Debug, Clone, PartialEq)]
pub enum CommitOutcome {
    Applied { envelope: Box<EventEnvelope> },
    Duplicate { result_seq: u64 },
}

/// Typed state mutation paired with a monotonic `event_log` record inside one SQLite transaction.
#[derive(Debug, Clone)]
pub enum HostMutation {
    UpsertHostMeta {
        host_id: String,
        alias: String,
        os_kind: String,
        managed_clone_root: String,
        ts_ms: i64,
        event: DomainEvent,
    },
    PairAuthorizedClient {
        client_pubkey_hex: String,
        x25519_pubkey_hex: String,
        device_alias: String,
        client_form: ClientForm,
        paired_at_ms: i64,
        vapid_sub_json: Option<String>,
    },
    RevokeAuthorizedClient {
        client_pubkey_hex: String,
        revoked_at_ms: i64,
    },
    RegisterProject {
        project_id: String,
        name: String,
        repo_path: String,
        github_repo: Option<String>,
        default_branch: String,
        fallback_chain: Vec<ExecutorTriple>,
        created_at_ms: i64,
        event: DomainEvent,
    },
    CreateTask {
        task_id: String,
        project_id: String,
        title: String,
        work_mode: WorkMode,
        branch_name: Option<String>,
        base_branch: Option<String>,
        worktree_path: Option<String>,
        status: TaskStatus,
        permission_level: PermissionLevel,
        default_triple: ExecutorTriple,
        channel_id: Option<String>,
        team_template_json: Option<String>,
        created_at_ms: i64,
        event: DomainEvent,
    },
    AppendEvent {
        project_id: Option<String>,
        task_id: Option<String>,
        session_id: Option<String>,
        ts_ms: i64,
        event: DomainEvent,
    },
    SaveHostDoctorReport {
        tools_json: String,
        service_active: bool,
        discovered_models: Vec<cc_protocol::HarnessModelDescriptor>,
        channels: Vec<cc_protocol::HarnessChannelDescriptor>,
        checked_at_ms: i64,
    },
    UpdateHostSettings {
        settings: EffectiveSettings,
        updated_at_ms: i64,
    },
    UpdateProjectSettings {
        project_id: String,
        default_branch: Option<String>,
        safe_commands: Option<Vec<String>>,
        deploy_command: Option<Option<String>>,
        max_concurrent: Option<u32>,
        fallback_chain: Option<Vec<ExecutorTriple>>,
        updated_at_ms: i64,
    },
    UpdateTaskStatus {
        task_id: String,
        status: TaskStatus,
        reason: Option<String>,
        updated_at_ms: i64,
    },
    ResolvePendingApproval {
        approval_id: String,
        decision: ApprovalResolution,
        updated_input_json: Option<String>,
        trust_rule: Option<SessionTrustRule>,
        decided_by_fallback: Option<String>,
        resolved_at_ms: i64,
    },
    RevokeSessionTrustRule {
        task_id: String,
        rule_id: Option<String>,
        updated_at_ms: i64,
    },
    AddDiffComment {
        project_id: Option<String>,
        comment: DiffCommentItem,
    },
    UpdateDiffComment {
        project_id: Option<String>,
        task_id: String,
        comment_id: String,
        body: String,
        updated_at_ms: i64,
    },
    DeleteDiffComment {
        project_id: Option<String>,
        task_id: String,
        comment_id: String,
        deleted_at_ms: i64,
    },
    SubmitDiffCommentsBatch {
        project_id: Option<String>,
        task_id: String,
        comment_ids: Vec<String>,
        submitted_at_ms: i64,
    },
    RollbackTurn {
        project_id: Option<String>,
        task_id: String,
        session_id: Option<String>,
        target_turn_seq: u32,
        strategy: RollbackStrategy,
        restored_files: u32,
        kept_external_files: u32,
        restored_prompt: Option<String>,
        restored_mentions: Vec<ContextMention>,
        restored_asset_hashes: Vec<String>,
        rolled_back_at_ms: i64,
    },
    CompleteTaskDisposal {
        project_id: Option<String>,
        task_id: String,
        policy: DisposalPolicy,
        mark_completed: bool,
        pr_url: Option<String>,
        compare_url: Option<String>,
        conflict_files: Vec<String>,
        deploy_output: Option<String>,
        error: Option<AppError>,
        disposed_at_ms: i64,
    },
    /// Same-harness in-pool subscription `Channel` switch (`S-19` §五) preserving
    /// `session_id`, `external_thread_id`, and `worktree_path` with zero `/handoff` loss.
    SwitchSessionChannel {
        task_id: String,
        target: ExecutorTriple,
        channel_id: String,
        updated_at_ms: i64,
    },
    /// Controlled cross-harness target switch (`S-20` §三 & §4.2, zero schema migration):
    /// marks previous active implementer session `switched_out`, creates a clean fresh session
    /// with `external_thread_id = NULL` (`domain-spec.md` §3.3 rule 3), updates `tasks.default_triple_json`,
    /// and emits `DomainEvent::ExecutorSwitched` (without premature `S-21` `HandoffPrepared`).
    SwitchSessionTarget {
        task_id: String,
        target: ExecutorTriple,
        channel_id: String,
        updated_at_ms: i64,
    },
}

/// System/streaming event appended by Host Engine without a client idempotency key.
#[derive(Debug, Clone)]
pub struct NewHostEvent {
    pub project_id: Option<String>,
    pub task_id: Option<String>,
    pub session_id: Option<String>,
    pub ts_ms: i64,
    pub causality_cmd_id: Option<Uuid>,
    pub event: DomainEvent,
}

/// Durable task image/multimodal asset record stored in existing `task_assets` (`S-12`, zero migration).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredTaskAssetRecord {
    pub task_id: String,
    pub blake3_hex: String,
    pub kind: String,
    pub mime: String,
    pub rel_path: String,
    pub byte_len: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub state: AssetState,
    pub created_at_ms: i64,
}

/// Durable approval record stored in existing `approvals` table (`S-13`, zero schema migration).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredApprovalRecord {
    pub approval_id: String,
    pub task_id: String,
    pub session_id: String,
    pub risk_level: RiskLevel,
    pub tool_name: String,
    pub input_json: String,
    pub supports_rewrite: bool,
    pub session_trust_prefix: Option<String>,
    pub hibernated: bool,
    pub status: String,
    pub updated_input_json: Option<String>,
    pub decided_by_client: Option<String>,
    pub created_at_ms: i64,
    pub resolved_at_ms: Option<i64>,
}

impl StoredApprovalRecord {
    /// Converts a persisted Host approval row into the canonical protocol DTO (`S-29` §五 / `CS-09`).
    pub fn to_pending_summary(&self) -> PendingApprovalSummary {
        PendingApprovalSummary {
            approval_id: self.approval_id.clone(),
            task_id: self.task_id.clone(),
            session_id: self.session_id.clone(),
            risk: self.risk_level,
            tool_name: self.tool_name.clone(),
            input_json: self.input_json.clone(),
            supports_updated_input: self.supports_rewrite,
            session_trust_prefix: self.session_trust_prefix.clone(),
            hibernated: self.hibernated,
            created_at_ms: self.created_at_ms,
        }
    }
}

/// Structured outcome for `HostStore::set_task_mute_idempotent` (`S-29` §一 #3 / `B-07`).
#[derive(Debug, Clone, PartialEq)]
pub enum SetTaskMuteOutcome {
    Applied {
        envelope: Box<EventEnvelope>,
        muted_until_ms: Option<i64>,
    },
    Duplicate {
        result_seq: u64,
    },
    TaskNotFound,
    TaskTerminal,
}

/// Structured outcome for `HostStore::set_task_archived_idempotent` (`S-30` §一 #2).
#[derive(Debug, Clone, PartialEq)]
pub enum SetTaskArchivedOutcome {
    Applied {
        envelope: Box<EventEnvelope>,
        archived: bool,
        archived_at_ms: Option<i64>,
    },
    Duplicate {
        result_seq: u64,
    },
    TaskNotFound,
    TaskNotTerminal,
}

/// Structured outcome for `HostStore::record_worktree_gc_executed_idempotent` (`S-30` §一 #3).
#[derive(Debug, Clone, PartialEq)]
pub enum RecordWorktreeGcOutcome {
    Applied {
        envelope: Box<EventEnvelope>,
    },
    Duplicate {
        result_seq: u64,
    },
}

/// Validated project entry ready to be atomically persisted by `HostStore::import_v1_projects_idempotent` (`S-34` §五).
#[derive(Debug, Clone, PartialEq)]
pub struct V1ProjectImportCommitEntry {
    pub project_id: String,
    pub name: String,
    pub repo_path: String,
    pub github_repo: Option<String>,
    pub default_branch: String,
    pub safe_commands: Vec<String>,
    pub fallback_chain: Vec<ExecutorTriple>,
}

/// Structured outcome for `HostStore::import_v1_projects_idempotent` (`S-34` §四/§五).
#[derive(Debug, Clone, PartialEq)]
pub enum ImportV1ProjectsOutcome {
    Applied {
        imported_projects: Vec<ProjectSummary>,
        imported_count: u32,
        skipped_count: u32,
        envelopes: Vec<EventEnvelope>,
    },
    Duplicate {
        result_seq: u64,
    },
}

/// Persisted v2 cutover sign-off record stored in existing `host_settings["cutover_signoff"]` (`S-34` §五, zero schema migration).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredCutoverSignOffRecord {
    pub signed_off_at_ms: i64,
    pub checklist_digest_blake3: String,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub signed_by_client_pubkey: Option<String>,
}

/// Structured outcome for `HostStore::record_cutover_signoff_idempotent` (`S-34` §五).
#[derive(Debug, Clone, PartialEq)]
pub enum RecordCutoverSignOffOutcome {
    Applied {
        record: StoredCutoverSignOffRecord,
        envelope: Box<EventEnvelope>,
    },
    Duplicate {
        result_seq: u64,
    },
}

/// Durable private Git tree checkpoint record stored in existing `turn_checkpoints` (`S-16`, zero migration).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredTurnCheckpointRecord {
    pub task_id: String,
    pub turn_seq: u32,
    pub pre_tree_oid: String,
    pub post_tree_oid: Option<String>,
    pub post_files_blake3: BTreeMap<String, String>,
    pub oversized_untracked: Vec<String>,
    pub user_prompt: String,
    pub mentions: Vec<ContextMention>,
    pub asset_hashes: Vec<String>,
    pub created_at_ms: i64,
}

/// Durable subscription quota snapshot persisted in `quota_snapshots` (`S-18` §五, zero migration).
#[derive(Debug, Clone, PartialEq)]
pub struct StoredQuotaSnapshotRecord {
    pub harness: HarnessKind,
    pub channel_id: String,
    pub usage_pct: f32,
    pub health: QuotaHealth,
    pub resets_at_ms: Option<i64>,
    pub raw_meta_json: String,
    pub updated_at_ms: i64,
}

impl StoredQuotaSnapshotRecord {
    /// Converts a stored quota snapshot row into the wire/bridge `QuotaSnapshotDto` (`S-20` §五).
    pub fn to_dto(&self) -> QuotaSnapshotDto {
        QuotaSnapshotDto {
            harness: self.harness,
            channel_id: self.channel_id.clone(),
            usage_pct: self.usage_pct,
            health: self.health,
            resets_at_ms: self.resets_at_ms,
            updated_at_ms: self.updated_at_ms,
        }
    }
}

impl From<StoredQuotaSnapshotRecord> for QuotaSnapshotDto {
    fn from(rec: StoredQuotaSnapshotRecord) -> Self {
        Self {
            harness: rec.harness,
            channel_id: rec.channel_id,
            usage_pct: rec.usage_pct,
            health: rec.health,
            resets_at_ms: rec.resets_at_ms,
            updated_at_ms: rec.updated_at_ms,
        }
    }
}

/// Durable session anchor record stored in the existing `sessions` table (`S-11`/`S-21`, zero schema migration).
#[derive(Debug, Clone, PartialEq)]
pub struct StoredSessionRecord {
    pub session_id: String,
    pub task_id: String,
    pub role_slot: RoleSlot,
    pub session_kind: String,
    pub triple: ExecutorTriple,
    pub channel_id: String,
    pub permission_level: PermissionLevel,
    pub external_thread_id: Option<String>,
    pub context_usage_pct: f32,
    pub lineage_bridge_json: String,
    pub switched_from_id: Option<String>,
    pub switched_to_id: Option<String>,
    pub status: String,
    pub updated_at_ms: i64,
}

/// Atomic cross-harness lossless handoff commit payload (`S-21` §一/§五, zero schema migration).
#[derive(Debug, Clone)]
pub struct CrossHarnessHandoffCommit {
    pub task_id: String,
    pub from_triple: ExecutorTriple,
    pub target: ExecutorTriple,
    pub channel_id: String,
    pub authoritative_verbatim: bool,
    pub artifact_path: String,
    pub preview_markdown: Option<String>,
    pub lineage_bridge_json: String,
    pub lineage_count: u32,
    pub emit_safe_switchback: Option<Option<SafeSwitchbackState>>,
    pub updated_at_ms: i64,
}

/// Durable external takeover metadata persisted inside `sessions.lineage_bridge_json` under
/// `"externalTakeover"` (`S-22` §五, zero schema migration).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredExternalTakeoverMeta {
    pub external_id: String,
    pub harness: HarnessKind,
    pub released: bool,
    pub resume_command: String,
    pub synced_cursor_bytes: u64,
    pub log_path: Option<String>,
}

impl StoredExternalTakeoverMeta {
    pub fn to_public_info(&self) -> ExternalTakeoverInfo {
        ExternalTakeoverInfo {
            external_id: self.external_id.clone(),
            harness: self.harness,
            released: self.released,
            resume_command: self.resume_command.clone(),
            synced_cursor_bytes: self.synced_cursor_bytes,
        }
    }

    pub fn to_json_value(&self) -> serde_json::Value {
        let mut obj = serde_json::Map::new();
        obj.insert(
            "externalId".to_owned(),
            serde_json::Value::String(self.external_id.clone()),
        );
        obj.insert(
            "harness".to_owned(),
            serde_json::Value::String(harness_kind_str(self.harness).to_owned()),
        );
        obj.insert("released".to_owned(), serde_json::Value::Bool(self.released));
        obj.insert(
            "resumeCommand".to_owned(),
            serde_json::Value::String(self.resume_command.clone()),
        );
        obj.insert(
            "syncedCursorBytes".to_owned(),
            serde_json::Value::Number(serde_json::Number::from(self.synced_cursor_bytes)),
        );
        if let Some(ref lp) = self.log_path {
            obj.insert("logPath".to_owned(), serde_json::Value::String(lp.clone()));
        }
        serde_json::Value::Object(obj)
    }
}

/// Atomic external-session takeover commit payload (`S-22` §一/§五, zero schema migration).
#[derive(Debug, Clone)]
pub struct ExternalTakeoverCommit {
    pub auto_register_project: Option<ProjectSummary>,
    pub task: TaskDetail,
    pub meta: StoredExternalTakeoverMeta,
    pub initial_entries: Vec<ExternalPreviewEntry>,
    pub updated_at_ms: i64,
}

/// Atomic external-session release / byte-cursor delta sync payload (`S-22` §一/§五).
#[derive(Debug, Clone)]
pub struct ExternalSessionSyncCommit {
    pub task_id: String,
    pub meta: StoredExternalTakeoverMeta,
    pub locked_by_external: bool,
    pub appended_entries: Vec<ExternalPreviewEntry>,
    pub updated_at_ms: i64,
}

/// Atomic Goal Mode 2.0 state update + `GoalIterated` (+ optional `TaskStatusChanged`) payload (`S-23` §五).
#[derive(Debug, Clone)]
pub struct GoalControlCommit {
    pub task_id: String,
    pub session_id: Option<String>,
    pub goal_state: GoalStateSnapshot,
    pub next_task_status: Option<TaskStatus>,
    pub status_change_reason: Option<String>,
    pub rotated: bool,
    pub circuit_broken: bool,
    pub updated_at_ms: i64,
}

/// Unified extensible orchestration state persisted in `tasks.team_template_json` (`S-24` §五 / `S-25` / `S-26`).
/// Zero SQLite migrations; strictly typed without `serde_json::Value` (`CS-10`).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredTaskOrchestrationState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<TeamTemplateDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_plan: Option<PlanDagSnapshot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plan_history: Vec<PlanDagSnapshot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<RoleSessionRuntimeSummary>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subtasks: Vec<SubtaskDispatchSummary>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub agents_md_proposals: Vec<AgentsMdSyncProposalDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supervisor: Option<SupervisorStatusSnapshot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub escalation_history: Vec<SupervisorEscalationDto>,
}

impl StoredTaskOrchestrationState {
    /// Builds the public `TaskTeamTopologySnapshot` projected onto `TaskDetail.team_topology` (`S-25` / `S-26` §五).
    pub fn to_topology_snapshot(&self) -> Option<TaskTeamTopologySnapshot> {
        if let Some(tpl) = self.template.as_ref() {
            return Some(TaskTeamTopologySnapshot {
                template_id: tpl.template_id.clone(),
                template_name: tpl.name.clone(),
                roles: self.roles.clone(),
                subtasks: self.subtasks.clone(),
                agents_md_proposals: self.agents_md_proposals.clone(),
                supervisor: self.supervisor.clone(),
            });
        }
        if self.supervisor.is_some() {
            let default_tpl = builtin_team_templates().into_iter().next();
            let (template_id, template_name) = default_tpl
                .map(|t| (t.template_id, t.name))
                .unwrap_or_else(|| {
                    (
                        cc_protocol::BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID.to_owned(),
                        "旗舰 5 角色团队".to_owned(),
                    )
                });
            return Some(TaskTeamTopologySnapshot {
                template_id: self.template_id.clone().unwrap_or(template_id),
                template_name,
                roles: self.roles.clone(),
                subtasks: self.subtasks.clone(),
                agents_md_proposals: self.agents_md_proposals.clone(),
                supervisor: self.supervisor.clone(),
            });
        }
        None
    }
}

/// Parses `tasks.team_template_json`, tolerating legacy plain template IDs written by `CreateTask`.
pub fn parse_orchestration_state(raw: Option<&str>) -> StoredTaskOrchestrationState {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return StoredTaskOrchestrationState::default();
    };
    if let Ok(parsed) = serde_json::from_str::<StoredTaskOrchestrationState>(trimmed) {
        return parsed;
    }
    StoredTaskOrchestrationState {
        template_id: Some(trimmed.to_owned()),
        ..Default::default()
    }
}

/// Concise bounded recent-event summary returned by local MCP `get_task_status` (`S-24` §一 #2).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactRecentEventSummary {
    pub event_seq: u64,
    pub kind: String,
    pub summary: String,
    pub ts_ms: i64,
}

/// Lightweight compact task projection queried by Host-local MCP `get_task_status` (`S-24` / `SR-09`),
/// avoiding `sessions` subqueries and `turn_checkpoints` scans on hot local IPC polling.
#[derive(Debug, Clone, PartialEq)]
pub struct CompactTaskMcpStatus {
    pub task_id: String,
    pub status: TaskStatus,
    pub last_turn_seq: u32,
    pub pending_approval_count: u32,
    pub changed_files_count: u32,
    pub recent_events: Vec<CompactRecentEventSummary>,
    pub goal_state: Option<GoalStateSnapshot>,
    pub active_plan: Option<PlanDagSnapshot>,
    pub subtasks_total: u32,
    pub subtasks_running: u32,
    pub subtasks_waiting_write_lease: u32,
    pub subtasks_completed: u32,
}

/// Outcome of deleting a custom team template (`S-25` §五).
#[derive(Debug, Clone, PartialEq)]
pub enum DeleteTeamTemplateOutcome {
    Applied {
        envelope: Box<EventEnvelope>,
        templates: Vec<TeamTemplateDto>,
    },
    Duplicate {
        result_seq: u64,
    },
    BuiltinImmutable,
    NotFound,
}

/// Atomic task team topology & subtask status update payload (`S-25` / `S-26` §五).
#[derive(Debug, Clone)]
pub struct TeamTopologyCommit {
    pub task_id: String,
    pub session_id: Option<String>,
    pub template_fallback: Option<TeamTemplateDto>,
    pub roles: Option<Vec<RoleSessionRuntimeSummary>>,
    pub upsert_subtasks: Vec<SubtaskDispatchSummary>,
    pub step_status_updates: Vec<(u32, PlanStepStatus)>,
    pub next_task_status: Option<(TaskStatus, String)>,
    pub supervisor: Option<SupervisorStatusSnapshot>,
    pub updated_at_ms: i64,
}

/// Atomic stateless supervisor patrol / note / escalation commit payload (`S-26` §五).
#[derive(Debug, Clone)]
pub struct SupervisorPatrolCommit {
    pub task_id: String,
    pub session_id: Option<String>,
    pub template_fallback: Option<TeamTemplateDto>,
    pub supervisor: SupervisorStatusSnapshot,
    pub role_update: Option<RoleSessionRuntimeSummary>,
    pub emit_note: Option<(
        SupervisorTrigger,
        String,
        bool,
        Option<SupervisorEscalationDto>,
    )>,
    pub updated_at_ms: i64,
}

/// Atomic `ResolveSupervisorEscalation` commit payload (`S-26` §五).
#[derive(Debug, Clone)]
pub struct ResolveSupervisorEscalationCommit {
    pub task_id: String,
    pub escalation_id: String,
    pub pause_task: bool,
    pub resolved_at_ms: i64,
}

/// Structured outcome for `HostStore::commit_resolve_supervisor_escalation_idempotent` (`S-26` §四/§五).
#[derive(Debug, Clone, PartialEq)]
pub enum ResolveSupervisorEscalationOutcome {
    Applied {
        escalation: Box<SupervisorEscalationDto>,
        topology: Box<TaskTeamTopologySnapshot>,
        envelopes: Vec<EventEnvelope>,
    },
    Duplicate {
        result_seq: u64,
    },
    AlreadyResolved {
        escalation: Box<SupervisorEscalationDto>,
        topology: Option<Box<TaskTeamTopologySnapshot>>,
    },
    NotFound,
    TaskTerminal,
}

/// Atomic `DecideAgentsMdSync` commit payload (`S-25` §五).
#[derive(Debug, Clone)]
pub struct AgentsMdDecisionCommit {
    pub task_id: String,
    pub proposal_id: String,
    pub approved: bool,
    pub decided_by: String,
    pub decided_at_ms: i64,
}

/// Structured outcome for `HostStore::commit_agents_md_decision_idempotent` (`S-25` §五).
#[derive(Debug, Clone, PartialEq)]
pub enum AgentsMdDecisionOutcome {
    Applied {
        proposal: Box<AgentsMdSyncProposalDto>,
        topology: Option<Box<TaskTeamTopologySnapshot>>,
        envelopes: Vec<EventEnvelope>,
    },
    Duplicate {
        result_seq: u64,
    },
    AlreadyDecided {
        proposal: Box<AgentsMdSyncProposalDto>,
    },
    NotFound,
    TaskTerminal,
}

/// Atomic `submit_plan` commit payload (`S-24` §五).
#[derive(Debug, Clone)]
pub struct PlanSubmitCommit {
    pub task_id: String,
    pub session_id: Option<String>,
    pub plan: PlanDagSnapshot,
    pub steps_json: String,
    pub updated_at_ms: i64,
}

/// Atomic `DecidePlan` commit payload (`S-24` §五).
#[derive(Debug, Clone)]
pub struct PlanDecisionCommit {
    pub plan_id: String,
    pub approved: bool,
    pub feedback: Option<String>,
    pub decided_by: String,
    pub decided_at_ms: i64,
}

/// Structured outcome for `HostStore::commit_plan_decision_idempotent` (`S-24` §四/§五).
#[derive(Debug, Clone, PartialEq)]
pub enum PlanDecisionOutcome {
    Applied {
        task_id: String,
        plan: Box<PlanDagSnapshot>,
        envelopes: Vec<EventEnvelope>,
    },
    Duplicate {
        result_seq: u64,
    },
    AlreadyDecided {
        task_id: String,
        plan: Box<PlanDagSnapshot>,
    },
    NotFound,
    TaskTerminal {
        task_id: String,
    },
}

/// Atomic design asset production commit payload (`S-27` §五 / `GAS-03`, zero schema migration).
#[derive(Debug, Clone)]
pub struct DesignAssetCommit {
    pub cmd_id: Option<Uuid>,
    pub client_pubkey: Option<String>,
    pub project_id: Option<String>,
    pub session_id: Option<String>,
    pub asset: StoredTaskAssetRecord,
    pub role: RoleSlot,
    pub prompt: Option<String>,
    pub ts_ms: i64,
}

/// Structured outcome for `HostStore::commit_design_asset_produced` (`S-27` §五).
#[derive(Debug, Clone, PartialEq)]
pub enum DesignAssetCommitOutcome {
    Produced {
        asset: Box<TaskAssetSummary>,
        envelope: Box<EventEnvelope>,
    },
    Duplicate {
        result_seq: u64,
    },
    TaskNotFound,
}

/// Structured outcome for `HostStore::commit_adopt_asset_idempotent` (`S-27` §四/§五).
#[derive(Debug, Clone, PartialEq)]
pub enum AdoptAssetCommitOutcome {
    Updated {
        asset: Box<TaskAssetSummary>,
        envelope: Box<EventEnvelope>,
    },
    AlreadyConverged {
        asset: Box<TaskAssetSummary>,
        result_seq: u64,
    },
    Duplicate {
        result_seq: u64,
    },
    NotFound,
    TaskTerminal {
        task_id: String,
    },
}

/// Sliding-window cap for `CronJobPayload.recent_runs` (`S-28` §一 #3).
const CRON_MAX_RECENT_RUNS: usize = 20;

/// Outcome of `HostStore::upsert_cron_job_idempotent` (`S-28` §五).
#[derive(Debug, Clone)]
pub enum UpsertCronJobOutcome {
    Applied {
        job: Box<CronJobSummary>,
        jobs: Vec<CronJobSummary>,
        envelope: Box<EventEnvelope>,
    },
    ProjectNotFound,
    Duplicate {
        result_seq: u64,
    },
}

/// Outcome of `HostStore::set_cron_job_enabled_idempotent` (`S-28` §五).
#[derive(Debug, Clone)]
pub enum SetCronEnabledOutcome {
    Applied {
        job: Box<CronJobSummary>,
        jobs: Vec<CronJobSummary>,
        envelope: Box<EventEnvelope>,
    },
    AlreadyConverged {
        job: Box<CronJobSummary>,
        result_seq: u64,
    },
    MaxRunsReached,
    ExpiredOneShot,
    NotFound,
    Duplicate {
        result_seq: u64,
    },
}

/// Outcome of `HostStore::delete_cron_job_idempotent` (`S-28` §五).
#[derive(Debug, Clone)]
pub enum DeleteCronJobOutcome {
    Deleted {
        jobs: Vec<CronJobSummary>,
        envelope: Box<EventEnvelope>,
    },
    NotFound,
    Duplicate {
        result_seq: u64,
    },
}

/// Atomic commit request when a local Cron job triggers and spawns a controlled `Task` (`S-28`).
#[derive(Debug, Clone)]
pub struct RecordCronFiredCommit {
    pub cmd_id: Option<Uuid>,
    pub client_pubkey: Option<String>,
    pub cron_id: String,
    pub run: CronRunRecord,
    pub next_fire_at_ms_if_enabled: Option<i64>,
    pub force_disable: bool,
    pub ts_ms: i64,
}

/// Outcome of `HostStore::record_cron_job_fired` (`S-28`).
#[derive(Debug, Clone)]
pub enum RecordCronFiredOutcome {
    Recorded {
        job: Box<CronJobSummary>,
        jobs: Vec<CronJobSummary>,
        fired_envelope: Box<EventEnvelope>,
        updated_envelope: Box<EventEnvelope>,
    },
    NotFound,
    Duplicate {
        result_seq: u64,
    },
}

/// L2 Host SSoT Seam (`docs/roadmap-rs.md` §2.3 & `S-03` §3).
pub trait HostStore: Send + Sync + 'static {
    fn commit_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        mutation: HostMutation,
    ) -> impl Future<Output = Result<CommitOutcome, DbError>> + Send;

    fn append_system_events(
        &self,
        events: Vec<NewHostEvent>,
    ) -> impl Future<Output = Result<Vec<EventEnvelope>, DbError>> + Send;

    fn replay_since(
        &self,
        since_seq: u64,
        limit: u32,
    ) -> impl Future<Output = Result<Vec<EventEnvelope>, DbError>> + Send;

    fn fetch_events_before(
        &self,
        task_id: &str,
        before_seq: u64,
        limit: u32,
    ) -> impl Future<Output = Result<Vec<EventEnvelope>, DbError>> + Send;

    fn search_events(
        &self,
        query: &str,
        task_id: Option<&str>,
        limit: u32,
    ) -> impl Future<Output = Result<Vec<SearchHit>, DbError>> + Send;

    fn fts_lag_count(&self) -> impl Future<Output = Result<u64, DbError>> + Send;

    fn list_authorized_clients(
        &self,
    ) -> impl Future<Output = Result<Vec<AuthorizedClientSummary>, DbError>> + Send;

    fn is_client_authorized(
        &self,
        client_pubkey_hex: &str,
    ) -> impl Future<Output = Result<bool, DbError>> + Send;

    fn find_dedup_seq(
        &self,
        cmd_id: Uuid,
    ) -> impl Future<Output = Result<Option<u64>, DbError>> + Send;

    fn get_host_doctor_report(
        &self,
    ) -> impl Future<Output = Result<Option<HostDoctorReport>, DbError>> + Send;

    fn get_effective_settings(
        &self,
    ) -> impl Future<Output = Result<EffectiveSettings, DbError>> + Send;

    fn list_projects(&self) -> impl Future<Output = Result<Vec<ProjectSummary>, DbError>> + Send;

    fn get_project(
        &self,
        project_id: &str,
    ) -> impl Future<Output = Result<Option<ProjectSummary>, DbError>> + Send;

    fn find_project_by_repo_path(
        &self,
        normalized_repo_path: &str,
    ) -> impl Future<Output = Result<Option<ProjectSummary>, DbError>> + Send;

    fn get_managed_clone_root(&self) -> impl Future<Output = Result<String, DbError>> + Send;

    fn list_tasks(
        &self,
        project_id: Option<&str>,
    ) -> impl Future<Output = Result<Vec<TaskDetail>, DbError>> + Send;

    fn get_task(
        &self,
        task_id: &str,
    ) -> impl Future<Output = Result<Option<TaskDetail>, DbError>> + Send;

    fn find_active_main_dir_write_task(
        &self,
        project_id: &str,
    ) -> impl Future<Output = Result<Option<TaskDetail>, DbError>> + Send;

    fn get_active_session(
        &self,
        task_id: &str,
        role_slot: RoleSlot,
    ) -> impl Future<Output = Result<Option<StoredSessionRecord>, DbError>> + Send;

    fn list_task_sessions(
        &self,
        task_id: &str,
    ) -> impl Future<Output = Result<Vec<StoredSessionRecord>, DbError>> + Send;

    fn list_all_sessions(
        &self,
    ) -> impl Future<Output = Result<Vec<StoredSessionRecord>, DbError>> + Send;

    fn upsert_session(
        &self,
        session: StoredSessionRecord,
    ) -> impl Future<Output = Result<bool, DbError>> + Send;

    fn update_session_lineage_bridge(
        &self,
        session_id: &str,
        lineage_bridge_json: &str,
        updated_at_ms: i64,
    ) -> impl Future<Output = Result<bool, DbError>> + Send;

    fn mark_session_handoff_consumed(
        &self,
        session_id: &str,
        updated_at_ms: i64,
    ) -> impl Future<Output = Result<bool, DbError>> + Send;

    fn reset_active_session(
        &self,
        task_id: &str,
        role_slot: RoleSlot,
        updated_at_ms: i64,
    ) -> impl Future<Output = Result<usize, DbError>> + Send;

    fn upsert_task_asset(
        &self,
        asset: StoredTaskAssetRecord,
    ) -> impl Future<Output = Result<bool, DbError>> + Send;

    fn get_task_asset(
        &self,
        task_id: &str,
        blake3_hex: &str,
    ) -> impl Future<Output = Result<Option<StoredTaskAssetRecord>, DbError>> + Send;

    fn list_task_assets(
        &self,
        task_id: &str,
    ) -> impl Future<Output = Result<Vec<TaskAssetSummary>, DbError>> + Send;

    fn commit_design_asset_produced(
        &self,
        commit: DesignAssetCommit,
    ) -> impl Future<Output = Result<DesignAssetCommitOutcome, DbError>> + Send;

    fn commit_adopt_asset_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: &str,
        blake3_hex: &str,
        adopt: bool,
        ts_ms: i64,
    ) -> impl Future<Output = Result<AdoptAssetCommitOutcome, DbError>> + Send;

    fn create_pending_approval(
        &self,
        approval: StoredApprovalRecord,
        project_id: Option<String>,
    ) -> impl Future<Output = Result<EventEnvelope, DbError>> + Send;

    fn hibernate_pending_approval(
        &self,
        approval_id: &str,
        updated_at_ms: i64,
    ) -> impl Future<Output = Result<Option<EventEnvelope>, DbError>> + Send;

    fn get_approval(
        &self,
        approval_id: &str,
    ) -> impl Future<Output = Result<Option<StoredApprovalRecord>, DbError>> + Send;

    fn list_pending_approvals(
        &self,
        task_id: Option<&str>,
    ) -> impl Future<Output = Result<Vec<StoredApprovalRecord>, DbError>> + Send;

    fn list_diff_comments(
        &self,
        task_id: &str,
    ) -> impl Future<Output = Result<Vec<DiffCommentItem>, DbError>> + Send;

    fn submit_diff_comments_batch_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        project_id: Option<String>,
        task_id: String,
        comment_ids: Vec<String>,
        submitted_at_ms: i64,
    ) -> impl Future<Output = Result<(CommitOutcome, Vec<DiffCommentItem>), DbError>> + Send;

    fn upsert_turn_checkpoint(
        &self,
        record: StoredTurnCheckpointRecord,
    ) -> impl Future<Output = Result<bool, DbError>> + Send;

    fn prune_turn_checkpoints_keep_latest(
        &self,
        task_id: &str,
        keep: usize,
    ) -> impl Future<Output = Result<Vec<u32>, DbError>> + Send;

    fn list_turn_checkpoints(
        &self,
        task_id: &str,
    ) -> impl Future<Output = Result<Vec<StoredTurnCheckpointRecord>, DbError>> + Send;

    fn get_turn_checkpoint(
        &self,
        task_id: &str,
        turn_seq: u32,
    ) -> impl Future<Output = Result<Option<StoredTurnCheckpointRecord>, DbError>> + Send;

    fn list_quota_snapshots(
        &self,
    ) -> impl Future<Output = Result<Vec<StoredQuotaSnapshotRecord>, DbError>> + Send;

    /// Records a converged no-op command in `cmd_dedup_log` referencing the latest `event_seq`
    /// without appending any duplicate event to `event_log` (`S-20` §4.2 row 1 single-winner race).
    fn record_converged_dedup(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: &str,
        applied_at_ms: i64,
    ) -> impl Future<Output = Result<u64, DbError>> + Send;

    /// Atomically commits a cross-harness lossless handoff (`S-21`): links `switched_from_id` /
    /// `switched_to_id`, writes `lineage_bridge_json`, updates `tasks.default_triple_json`, and
    /// appends `HandoffPrepared`, `ExecutorSwitched`, and optional `SafeSwitchbackUpdated` in one
    /// SQLite transaction.
    fn commit_cross_harness_handoff_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        req: CrossHarnessHandoffCommit,
    ) -> impl Future<Output = Result<(CommitOutcome, Vec<EventEnvelope>), DbError>> + Send;

    /// Atomically updates `safe_switchback` inside the active implementer session's
    /// `lineage_bridge_json` and appends `DomainEvent::SafeSwitchbackUpdated` idempotently.
    #[allow(clippy::too_many_arguments)]
    fn commit_safe_switchback_update_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: String,
        session_id: Option<String>,
        lineage_bridge_json: Option<String>,
        state: Option<SafeSwitchbackState>,
        updated_at_ms: i64,
    ) -> impl Future<Output = Result<CommitOutcome, DbError>> + Send;

    /// Atomically takes over an external CLI session (`S-22`): deduplicates concurrent takeovers
    /// by `(harness, external_id)`, optionally registers the local repo, creates `sessions(session_kind = 'external_takeover')`,
    /// and emits `TaskCreated` + `ExternalSessionSynced` in one SQLite transaction.
    fn commit_external_takeover_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        req: ExternalTakeoverCommit,
    ) -> impl Future<Output = Result<(CommitOutcome, String, Vec<EventEnvelope>), DbError>> + Send;

    /// Atomically persists an external session release or byte-cursor delta catch-up (`S-22`).
    fn commit_external_session_sync_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        req: ExternalSessionSyncCommit,
    ) -> impl Future<Output = Result<CommitOutcome, DbError>> + Send;

    /// Atomically persists a client `ControlGoal` mutation (`tasks.goal_contract_json` + optional
    /// `tasks.status` + `DomainEvent::GoalIterated` + optional `TaskStatusChanged`) idempotently (`S-23`).
    fn commit_goal_control_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        req: GoalControlCommit,
    ) -> impl Future<Output = Result<(CommitOutcome, Vec<EventEnvelope>), DbError>> + Send;

    /// Atomically persists a background post-turn Goal Mode 2.0 iteration settlement (`S-23`).
    fn commit_goal_settlement(
        &self,
        req: GoalControlCommit,
    ) -> impl Future<Output = Result<Vec<EventEnvelope>, DbError>> + Send;

    /// Atomically persists a validated DAG `submit_plan` into `tasks.team_template_json`, sets
    /// `tasks.status = 'awaiting_approval'`, and appends `PlanSubmitted` + `TaskStatusChanged` (`S-24`).
    fn commit_plan_submitted(
        &self,
        req: PlanSubmitCommit,
    ) -> impl Future<Output = Result<Vec<EventEnvelope>, DbError>> + Send;

    /// Atomically applies a client `DecidePlan` mutation idempotently via `cmd_dedup_log`,
    /// distinguishing `AlreadyDecided`, `TaskTerminal`, and `NotFound` (`S-24`).
    fn commit_plan_decision_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        req: PlanDecisionCommit,
    ) -> impl Future<Output = Result<PlanDecisionOutcome, DbError>> + Send;

    /// Lists `(plan_id, task_id, is_pending)` across all tasks for `FD-6` offline causality guard (`S-24`).
    fn list_plan_causality_states(
        &self,
    ) -> impl Future<Output = Result<Vec<(String, String, bool)>, DbError>> + Send;

    /// Lightweight single-row task status projection for Host-local `rmcp` `get_task_status` (`SR-09`).
    fn get_task_mcp_status(
        &self,
        task_id: &str,
    ) -> impl Future<Output = Result<Option<CompactTaskMcpStatus>, DbError>> + Send;

    /// Lists all reusable 5-role team templates with built-in flagship template first (`S-25` §五).
    fn list_team_templates(&self) -> impl Future<Output = Result<Vec<TeamTemplateDto>, DbError>> + Send;

    /// Looks up a single team template by `template_id` (`S-25` §五).
    fn get_team_template(
        &self,
        template_id: &str,
    ) -> impl Future<Output = Result<Option<TeamTemplateDto>, DbError>> + Send;

    /// Reads the raw `StoredTaskOrchestrationState` persisted in `tasks.team_template_json` (`S-25`).
    fn get_task_orchestration_state(
        &self,
        task_id: &str,
    ) -> impl Future<Output = Result<Option<StoredTaskOrchestrationState>, DbError>> + Send;

    /// Idempotently creates or updates a custom team template and broadcasts `TeamTemplatesUpdated` (`S-25`).
    fn upsert_team_template_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        template: TeamTemplateDto,
        now_ms: i64,
    ) -> impl Future<Output = Result<(CommitOutcome, Vec<TeamTemplateDto>), DbError>> + Send;

    /// Idempotently deletes a non-builtin team template and broadcasts `TeamTemplatesUpdated` (`S-25`).
    fn delete_team_template_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        template_id: String,
        now_ms: i64,
    ) -> impl Future<Output = Result<DeleteTeamTemplateOutcome, DbError>> + Send;

    /// Atomically updates `roles`, `subtasks`, and optional plan step statuses in `tasks.team_template_json` (`S-25`).
    fn commit_team_topology_update(
        &self,
        req: TeamTopologyCommit,
    ) -> impl Future<Output = Result<(TaskTeamTopologySnapshot, Vec<EventEnvelope>), DbError>> + Send;

    /// Atomically records an `AGENTS.md` Unified Diff sync proposal and emits `AgentsMdSyncProposed` (`S-25`).
    fn commit_agents_md_proposal(
        &self,
        task_id: String,
        session_id: Option<String>,
        proposal: AgentsMdSyncProposalDto,
        now_ms: i64,
    ) -> impl Future<Output = Result<Vec<EventEnvelope>, DbError>> + Send;

    /// Idempotently applies a `DecideAgentsMdSync` approval/rejection and emits `AgentsMdSyncDecided` (`S-25`).
    fn commit_agents_md_decision_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        req: AgentsMdDecisionCommit,
    ) -> impl Future<Output = Result<AgentsMdDecisionOutcome, DbError>> + Send;

    /// Lists `(proposal_id, task_id, is_pending)` across all tasks for `FD-6` offline causality guard (`S-25`).
    fn list_agents_md_causality_states(
        &self,
    ) -> impl Future<Output = Result<Vec<(String, String, bool)>, DbError>> + Send;

    /// Returns `(max_task_event_seq, max_non_supervisor_progress_seq, last_progress_ts_ms)` (`S-26`).
    fn get_task_progress_watermark(
        &self,
        task_id: &str,
    ) -> impl Future<Output = Result<(u64, u64, Option<i64>), DbError>> + Send;

    /// Atomically updates `StoredTaskOrchestrationState.supervisor` (200-note cap) and appends
    /// optional `SupervisorNoted` + `TeamTopologyUpdated` (`S-26`).
    fn commit_supervisor_patrol_event(
        &self,
        req: SupervisorPatrolCommit,
    ) -> impl Future<
        Output = Result<
            (
                SupervisorStatusSnapshot,
                TaskTeamTopologySnapshot,
                Vec<EventEnvelope>,
            ),
            DbError,
        >,
    > + Send;

    /// Idempotently resolves an active supervisor escalation and optionally pauses the task (`S-26`).
    fn commit_resolve_supervisor_escalation_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        req: ResolveSupervisorEscalationCommit,
    ) -> impl Future<Output = Result<ResolveSupervisorEscalationOutcome, DbError>> + Send;

    /// Lists `(escalation_id, task_id, is_pending)` across all tasks for `FD-6` offline causality guard (`S-26`).
    fn list_escalation_causality_states(
        &self,
    ) -> impl Future<Output = Result<Vec<(String, String, bool)>, DbError>> + Send;

    /// Lists `(client_pubkey_hex, vapid_sub_json)` for active mobile push-subscribed clients (`S-26`).
    fn list_active_vapid_subscriptions(
        &self,
    ) -> impl Future<Output = Result<Vec<(String, String)>, DbError>> + Send;

    /// Lists all Host-local `CronJob` records, optionally filtered by `project_id` (`S-28`).
    fn list_cron_jobs(
        &self,
        project_id: Option<&str>,
    ) -> impl Future<Output = Result<Vec<CronJobSummary>, DbError>> + Send;

    /// Fetches a single Host-local `CronJob` by `cron_id` (`S-28`).
    fn get_cron_job(
        &self,
        cron_id: &str,
    ) -> impl Future<Output = Result<Option<CronJobSummary>, DbError>> + Send;

    /// Idempotently creates or updates a `CronJob` in `cron_jobs` (`S-28` §五).
    /// When updating an existing `cron_id`, authoritative `run_count`, `last_fired_at_ms`, and `recent_runs` are preserved.
    fn upsert_cron_job_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        job: CronJobSummary,
        ts_ms: i64,
    ) -> impl Future<Output = Result<UpsertCronJobOutcome, DbError>> + Send;

    /// Idempotently enables or disables a `CronJob` and updates `next_fire_at_ms` (`S-28` §五).
    fn set_cron_job_enabled_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        cron_id: &str,
        enabled: bool,
        next_fire_at_ms_when_enabled: Option<i64>,
        ts_ms: i64,
    ) -> impl Future<Output = Result<SetCronEnabledOutcome, DbError>> + Send;

    /// Idempotently deletes a `CronJob` rule without deleting historical tasks (`S-28` §三).
    fn delete_cron_job_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        cron_id: &str,
        ts_ms: i64,
    ) -> impl Future<Output = Result<DeleteCronJobOutcome, DbError>> + Send;

    /// Atomically records a Cron trigger execution (`recent_runs` capped at 20, `max_runs` auto-disable)
    /// and appends `CronJobFired` + `CronJobsUpdated` (`S-28` §一 #3).
    fn record_cron_job_fired(
        &self,
        commit: RecordCronFiredCommit,
    ) -> impl Future<Output = Result<RecordCronFiredOutcome, DbError>> + Send;

    /// Advances `next_fire_at_ms` / `enabled` without spawning a task (`Skip` / expired `RunOnce`, `S-28`).
    fn advance_cron_job_schedule(
        &self,
        cron_id: &str,
        enabled: bool,
        next_fire_at_ms: Option<i64>,
        ts_ms: i64,
    ) -> impl Future<Output = Result<Option<EventEnvelope>, DbError>> + Send;

    /// Idempotently updates `tasks.muted_until_ms` and appends `DomainEvent::TaskMuteUpdated` (`S-29` §一 #3).
    fn set_task_mute_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: &str,
        muted_until_ms: Option<i64>,
        ts_ms: i64,
    ) -> impl Future<Output = Result<SetTaskMuteOutcome, DbError>> + Send;

    /// Idempotently archives or unarchives a concluded (`Completed | Failed | Cancelled`) task
    /// via `tasks.archived_at_ms` without ever deleting `event_log` rows (`S-30` §一 #2).
    fn set_task_archived_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: &str,
        archive: bool,
        ts_ms: i64,
    ) -> impl Future<Output = Result<SetTaskArchivedOutcome, DbError>> + Send;

    /// Atomically clears `tasks.worktree_path`, deletes cleaned `turn_checkpoints` / `task_assets`
    /// rows (NEVER `event_log`), writes `cmd_dedup_log`, and appends `DomainEvent::WorktreeGcExecuted` (`S-30`).
    fn record_worktree_gc_executed_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        cleaned_task_ids: Vec<String>,
        skipped_dirty_task_ids: Vec<String>,
        freed_bytes: u64,
        ts_ms: i64,
    ) -> impl Future<Output = Result<RecordWorktreeGcOutcome, DbError>> + Send;

    /// Atomically imports validated v1 project entries into `projects` (`S-34` §四/§五, zero schema migration):
    /// skips any `repo_path` already registered (even under concurrent Desktop+iPhone race), appends
    /// `ProjectRegistered` for each newly inserted project, appends `V1ProjectsImported`, and logs `cmd_dedup_log`.
    fn import_v1_projects_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        entries: Vec<V1ProjectImportCommitEntry>,
        pre_skipped_count: u32,
        ts_ms: i64,
    ) -> impl Future<Output = Result<ImportV1ProjectsOutcome, DbError>> + Send;

    /// Reads the persisted v2 cutover sign-off record from `host_settings["cutover_signoff"]` (`S-34` §五).
    fn get_cutover_signoff(
        &self,
    ) -> impl Future<Output = Result<Option<StoredCutoverSignOffRecord>, DbError>> + Send;

    /// Atomically persists v2 cutover sign-off in `host_settings["cutover_signoff"]`, appends
    /// `DomainEvent::CutoverSignOffUpdated`, and logs `cmd_dedup_log` (`S-34` §五).
    fn record_cutover_signoff_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        checklist_digest_blake3: String,
        note: Option<String>,
        ts_ms: i64,
    ) -> impl Future<Output = Result<RecordCutoverSignOffOutcome, DbError>> + Send;

    /// Returns total `SQLITE_BUSY` / `SQLITE_LOCKED` occurrences observed by `DbWriterActor` (`S-34` telemetry).
    fn sqlite_busy_count(&self) -> usize;

    /// Checks `event_log` monotonicity and returns `(event_count, seq_gap_count)` (`S-34` telemetry).
    fn event_log_integrity_summary(
        &self,
    ) -> impl Future<Output = Result<(u64, u64), DbError>> + Send;

    /// Returns the highest monotonic `event_seq` currently committed in `event_log` in `O(1)` (`S-35`).
    fn latest_event_seq(&self) -> impl Future<Output = Result<u64, DbError>> + Send {
        async { Ok(0) }
    }

    /// Reads a raw JSON value from `host_settings` by key (`S-35` shared pairing slots & daemon state).
    fn get_raw_host_setting(
        &self,
        _key: &str,
    ) -> impl Future<Output = Result<Option<String>, DbError>> + Send {
        async { Ok(None) }
    }

    /// Upserts a raw JSON value in `host_settings` through the single-writer SQLite WAL actor (`S-35`).
    fn put_raw_host_setting(
        &self,
        _key: &str,
        _value_json: &str,
        _updated_at_ms: i64,
    ) -> impl Future<Output = Result<(), DbError>> + Send {
        async { Ok(()) }
    }

    /// Marks or clears `tasks.system_hidden` for internal System 1 distillation carrier tasks (`S-38`).
    fn set_task_system_hidden(
        &self,
        _task_id: &str,
        _hidden: bool,
    ) -> impl Future<Output = Result<(), DbError>> + Send {
        async { Ok(()) }
    }

    /// Appends a sanitized & slash-neutralized passive episode into `learning_episodes` (`S-38` / `FD-8 §8.1`).
    fn append_learning_episode(
        &self,
        _episode: LearningEpisodeDto,
    ) -> impl Future<Output = Result<(LearningEpisodeDto, EventEnvelope), DbError>> + Send {
        async { Err(DbError::InvalidArgument("unsupported".into())) }
    }

    /// Lists captured `learning_episodes` ordered by recency (`S-38`).
    fn list_learning_episodes(
        &self,
        _status: Option<LearningEpisodeStatus>,
        _limit: u32,
    ) -> impl Future<Output = Result<Vec<LearningEpisodeDto>, DbError>> + Send {
        async { Ok(Vec::new()) }
    }

    /// Sums pending episode weight for a single task (`FD-8 §8.2` `>= 5` trigger check).
    fn pending_episode_weight_for_task(
        &self,
        _task_id: &str,
    ) -> impl Future<Output = Result<u32, DbError>> + Send {
        async { Ok(0) }
    }

    /// Atomically creates, revises, semantically merges (`>= 0.52`), or cross-project promotes (`>= 2` projects) a learning item (`S-38`).
    fn upsert_learning_item_idempotent(
        &self,
        _cmd_id: Uuid,
        _client_pubkey: &str,
        _input: LearningItemUpsertInput,
        _ts_ms: i64,
    ) -> impl Future<Output = Result<UpsertLearningItemOutcome, DbError>> + Send {
        async { Err(DbError::InvalidArgument("unsupported".into())) }
    }

    /// Atomically rolls back a learning item to a prior revision number in `learning_revisions` (`S-38`).
    fn rollback_learning_revision_idempotent(
        &self,
        _cmd_id: Uuid,
        _client_pubkey: &str,
        _item_id: &str,
        _target_revision_no: u32,
        _reason: Option<String>,
        _ts_ms: i64,
    ) -> impl Future<Output = Result<RollbackLearningRevisionOutcome, DbError>> + Send {
        async { Err(DbError::InvalidArgument("unsupported".into())) }
    }

    /// Atomically deletes a learning item (`S-38`).
    fn delete_learning_item_idempotent(
        &self,
        _cmd_id: Uuid,
        _client_pubkey: &str,
        _item_id: &str,
        _ts_ms: i64,
    ) -> impl Future<Output = Result<DeleteLearningItemOutcome, DbError>> + Send {
        async { Err(DbError::InvalidArgument("unsupported".into())) }
    }

    /// Idempotently merges a client-relayed E2EE bundle of `Global` memory items (`S-38` / `FD-8 §8.1`).
    fn sync_global_memory_bundle_idempotent(
        &self,
        _cmd_id: Uuid,
        _client_pubkey: &str,
        _items: Vec<LearningItemDto>,
        _ts_ms: i64,
    ) -> impl Future<Output = Result<SyncGlobalMemoryBundleOutcome, DbError>> + Send {
        async { Err(DbError::InvalidArgument("unsupported".into())) }
    }

    /// Lists System 1 learning items optionally filtered by scope and/or project (`S-38`).
    fn list_learning_items(
        &self,
        _scope: Option<LearningScope>,
        _project_id: Option<&str>,
    ) -> impl Future<Output = Result<Vec<LearningItemDto>, DbError>> + Send {
        async { Ok(Vec::new()) }
    }

    /// Lists RSI revision history for a learning item ordered newest-first (`S-38`).
    fn list_learning_revisions(
        &self,
        _item_id: &str,
    ) -> impl Future<Output = Result<Vec<LearningRevisionDto>, DbError>> + Send {
        async { Ok(Vec::new()) }
    }

    /// Records a session-level attribution and updates Bayesian utility + auto-demotion (`S-38` / `FD-8 §8.3`).
    fn record_session_learning_attribution(
        &self,
        _attribution: SessionLearningAttributionDto,
    ) -> impl Future<Output = Result<Option<LearningItemDto>, DbError>> + Send {
        async { Ok(None) }
    }

    /// Updates cross-Harness *MGM* routing win-rate priors (`S-38` / `FD-8 §8.3`).
    #[allow(clippy::too_many_arguments)]
    fn record_harness_routing_outcome(
        &self,
        _domain_key: &str,
        _harness: HarnessKind,
        _model_id: &str,
        _rescue_win: bool,
        _golden_oneshot: bool,
        _failure: bool,
        _ts_ms: i64,
    ) -> impl Future<Output = Result<HarnessRoutingPriorDto, DbError>> + Send {
        async { Err(DbError::InvalidArgument("unsupported".into())) }
    }

    /// Lists *MGM* harness routing priors optionally filtered by `domain_key` (`S-38`).
    fn list_harness_routing_priors(
        &self,
        _domain_key: Option<&str>,
    ) -> impl Future<Output = Result<Vec<HarnessRoutingPriorDto>, DbError>> + Send {
        async { Ok(Vec::new()) }
    }

    /// Reads Host-local System 1 self-evolution configuration (`S-38`).
    fn get_self_evolution_config(
        &self,
    ) -> impl Future<Output = Result<SelfEvolutionConfigDto, DbError>> + Send {
        async { Ok(SelfEvolutionConfigDto::default()) }
    }

    /// Idempotently updates Host-local System 1 self-evolution configuration (`S-39`).
    fn update_self_evolution_config_idempotent(
        &self,
        _cmd_id: Uuid,
        _client_pubkey: &str,
        _config: SelfEvolutionConfigDto,
        _ts_ms: i64,
    ) -> impl Future<Output = Result<UpdateSelfEvolutionConfigOutcome, DbError>> + Send {
        async { Err(DbError::InvalidArgument("unsupported".into())) }
    }

    /// Atomically transitions a batch of `learning_episodes` to `next_status` (`S-39`).
    fn mark_learning_episodes_status(
        &self,
        _episode_ids: Vec<String>,
        _next_status: LearningEpisodeStatus,
    ) -> impl Future<Output = Result<u32, DbError>> + Send {
        async { Ok(0) }
    }

    /// Persists Host-local System 1 self-evolution configuration (`S-38`).
    fn put_self_evolution_config(
        &self,
        _config: SelfEvolutionConfigDto,
    ) -> impl Future<Output = Result<(), DbError>> + Send {
        async { Ok(()) }
    }

    // =========================================================================
    // System 2: Multi-Project 6-Role Self-Optimization Foundation (`S-40`–`S-41`)
    // =========================================================================

    /// Atomically replaces a project's hard-capped 3-level Feature Tree (`S-40`).
    fn replace_project_feature_tree_idempotent(
        &self,
        _cmd_id: Uuid,
        _client_pubkey: &str,
        _project_id: &str,
        _nodes: Vec<ProjectFeatureNodeDto>,
        _ts_ms: i64,
    ) -> impl Future<Output = Result<ReplaceFeatureTreeOutcome, DbError>> + Send {
        async { Err(DbError::InvalidArgument("unsupported".into())) }
    }

    /// Lists a project's 3-level Feature Tree nodes (`S-40`).
    fn list_project_feature_nodes(
        &self,
        _project_id: &str,
    ) -> impl Future<Output = Result<Vec<ProjectFeatureNodeDto>, DbError>> + Send {
        async { Ok(Vec::new()) }
    }

    /// Updates schedule & cooldown state on an L3 feature node after run settlement (`S-40`).
    fn update_feature_node_schedule_outcome(
        &self,
        _update: FeatureNodeScheduleOutcomeUpdate,
    ) -> impl Future<Output = Result<(), DbError>> + Send {
        async { Ok(()) }
    }

    /// Reads project-scoped System 2 optimization configuration (falling back to safe defaults, `S-40`).
    fn get_project_optimization_config(
        &self,
        _project_id: &str,
    ) -> impl Future<Output = Result<ProjectOptimizationConfigDto, DbError>> + Send {
        async { Ok(ProjectOptimizationConfigDto::default_for_project(_project_id)) }
    }

    /// Idempotently persists project-scoped System 2 optimization configuration (`S-40`).
    fn update_project_optimization_config_idempotent(
        &self,
        _cmd_id: Uuid,
        _client_pubkey: &str,
        _config: ProjectOptimizationConfigDto,
        _ts_ms: i64,
    ) -> impl Future<Output = Result<UpdateOptimizationConfigOutcome, DbError>> + Send {
        async { Err(DbError::InvalidArgument("unsupported".into())) }
    }

    /// Idempotently inserts or deduplicates (fingerprint / Jaccard >= 0.62) a Findings Backlog entry (`S-40`).
    fn upsert_optimization_finding_idempotent(
        &self,
        _cmd_id: Uuid,
        _client_pubkey: &str,
        _finding: OptimizationFindingDto,
        _ts_ms: i64,
    ) -> impl Future<Output = Result<UpsertOptimizationFindingOutcome, DbError>> + Send {
        async { Err(DbError::InvalidArgument("unsupported".into())) }
    }

    /// Lists project Findings Backlog entries with optional status & `node_key` filters (`S-40`).
    fn list_optimization_findings(
        &self,
        _project_id: &str,
        _status: Option<OptimizationFindingStatus>,
        _node_key: Option<&str>,
    ) -> impl Future<Output = Result<Vec<OptimizationFindingDto>, DbError>> + Send {
        async { Ok(Vec::new()) }
    }

    /// Claims open non-poison-pill findings scoped to an L3 `node_key` for an active run (`S-40`).
    fn claim_findings_for_node(
        &self,
        _project_id: &str,
        _node_key: &str,
        _run_id: &str,
        _limit: usize,
        _ts_ms: i64,
    ) -> impl Future<Output = Result<Vec<OptimizationFindingDto>, DbError>> + Send {
        async { Ok(Vec::new()) }
    }

    /// Settles claimed findings on run completion or failure (`touched_paths` intersection + poison-pill skip, `S-40`).
    fn settle_claimed_findings_for_run(
        &self,
        _run_id: &str,
        _touched_paths: Vec<String>,
        _failed_increment_attempt: bool,
        _ts_ms: i64,
    ) -> impl Future<Output = Result<SettleFindingsOutcome, DbError>> + Send {
        async { Ok(SettleFindingsOutcome::default()) }
    }

    /// Upserts a `project_optimization_runs` row (`S-40` anti-collision & `S-41` 6-role pipeline).
    fn upsert_optimization_run(
        &self,
        _run: StoredOptimizationRunRecord,
    ) -> impl Future<Output = Result<(), DbError>> + Send {
        async { Ok(()) }
    }

    /// Atomically persists an optimization run transition and appends `OptimizationRunUpdated` (`S-41`).
    #[allow(clippy::too_many_arguments)]
    fn commit_optimization_run_event_idempotent(
        &self,
        _cmd_id: Option<Uuid>,
        _client_pubkey: &str,
        _run: StoredOptimizationRunRecord,
        _dto: cc_protocol::OptimizationRunDto,
        _expected_prior_dispositions: Option<Vec<cc_protocol::OptimizationRunDisposition>>,
        _ts_ms: i64,
    ) -> impl Future<Output = Result<CommitOptimizationRunOutcome, DbError>> + Send {
        async {
            Err(DbError::WriteFailed(
                "commit_optimization_run_event_idempotent not implemented".into(),
            ))
        }
    }

    /// Caches a Tier-3 backfilled unified diff snapshot onto a completed run (`S-41`).
    fn backfill_optimization_run_diff_snapshot(
        &self,
        _run_id: &str,
        _diff_snapshot: String,
    ) -> impl Future<Output = Result<bool, DbError>> + Send {
        async { Ok(false) }
    }

    /// Fetches a single `project_optimization_runs` row by `run_id` (`S-41`–`S-42`).
    fn get_optimization_run(
        &self,
        _run_id: &str,
    ) -> impl Future<Output = Result<Option<StoredOptimizationRunRecord>, DbError>> + Send {
        async { Ok(None) }
    }

    /// Lists recent `project_optimization_runs` rows for a project (`S-40`–`S-42`).
    fn list_optimization_runs(
        &self,
        _project_id: &str,
        _limit: usize,
    ) -> impl Future<Output = Result<Vec<StoredOptimizationRunRecord>, DbError>> + Send {
        async { Ok(Vec::new()) }
    }
}

type TeamTemplateUpsertResult = Result<(CommitOutcome, Vec<TeamTemplateDto>), DbError>;
type TeamTopologyCommitResult = Result<(TaskTeamTopologySnapshot, Vec<EventEnvelope>), DbError>;
type SupervisorPatrolCommitResult = Result<
    (
        SupervisorStatusSnapshot,
        TaskTeamTopologySnapshot,
        Vec<EventEnvelope>,
    ),
    DbError,
>;

type ExternalTakeoverCommitResult = Result<(CommitOutcome, String, Vec<EventEnvelope>), DbError>;
type GoalControlCommitResult = Result<(CommitOutcome, Vec<EventEnvelope>), DbError>;

enum WriterCommand {
    CommitIdempotent {
        cmd_id: Uuid,
        client_pubkey: String,
        mutation: Box<HostMutation>,
        reply: oneshot::Sender<Result<CommitOutcome, DbError>>,
    },
    AppendSystemEvents {
        events: Vec<NewHostEvent>,
        reply: oneshot::Sender<Result<Vec<EventEnvelope>, DbError>>,
    },
    UpsertSession {
        session: Box<StoredSessionRecord>,
        reply: oneshot::Sender<Result<bool, DbError>>,
    },
    UpdateSessionLineageBridge {
        session_id: String,
        lineage_bridge_json: String,
        updated_at_ms: i64,
        reply: oneshot::Sender<Result<bool, DbError>>,
    },
    MarkSessionHandoffConsumed {
        session_id: String,
        updated_at_ms: i64,
        reply: oneshot::Sender<Result<bool, DbError>>,
    },
    ResetActiveSession {
        task_id: String,
        role_slot: RoleSlot,
        updated_at_ms: i64,
        reply: oneshot::Sender<Result<usize, DbError>>,
    },
    UpsertTaskAsset {
        asset: Box<StoredTaskAssetRecord>,
        reply: oneshot::Sender<Result<bool, DbError>>,
    },
    CreatePendingApproval {
        approval: Box<StoredApprovalRecord>,
        project_id: Option<String>,
        reply: oneshot::Sender<Result<EventEnvelope, DbError>>,
    },
    HibernatePendingApproval {
        approval_id: String,
        updated_at_ms: i64,
        reply: oneshot::Sender<Result<Option<EventEnvelope>, DbError>>,
    },
    SubmitDiffCommentsBatchIdempotent {
        cmd_id: Uuid,
        client_pubkey: String,
        project_id: Option<String>,
        task_id: String,
        comment_ids: Vec<String>,
        submitted_at_ms: i64,
        reply: oneshot::Sender<Result<(CommitOutcome, Vec<DiffCommentItem>), DbError>>,
    },
    UpsertTurnCheckpoint {
        record: Box<StoredTurnCheckpointRecord>,
        reply: oneshot::Sender<Result<bool, DbError>>,
    },
    PruneTurnCheckpointsKeepLatest {
        task_id: String,
        keep: usize,
        reply: oneshot::Sender<Result<Vec<u32>, DbError>>,
    },
    RecordConvergedDedup {
        cmd_id: Uuid,
        client_pubkey: String,
        task_id: String,
        applied_at_ms: i64,
        reply: oneshot::Sender<Result<u64, DbError>>,
    },
    CommitCrossHarnessHandoffIdempotent {
        cmd_id: Uuid,
        client_pubkey: String,
        req: Box<CrossHarnessHandoffCommit>,
        reply: oneshot::Sender<Result<(CommitOutcome, Vec<EventEnvelope>), DbError>>,
    },
    CommitSafeSwitchbackUpdateIdempotent {
        cmd_id: Uuid,
        client_pubkey: String,
        task_id: String,
        session_id: Option<String>,
        lineage_bridge_json: Option<String>,
        state: Option<SafeSwitchbackState>,
        updated_at_ms: i64,
        reply: oneshot::Sender<Result<CommitOutcome, DbError>>,
    },
    CommitExternalTakeoverIdempotent {
        cmd_id: Uuid,
        client_pubkey: String,
        req: Box<ExternalTakeoverCommit>,
        reply: oneshot::Sender<ExternalTakeoverCommitResult>,
    },
    CommitExternalSessionSyncIdempotent {
        cmd_id: Uuid,
        client_pubkey: String,
        req: Box<ExternalSessionSyncCommit>,
        reply: oneshot::Sender<Result<CommitOutcome, DbError>>,
    },
    CommitGoalControlIdempotent {
        cmd_id: Uuid,
        client_pubkey: String,
        req: Box<GoalControlCommit>,
        reply: oneshot::Sender<GoalControlCommitResult>,
    },
    CommitGoalSettlement {
        req: Box<GoalControlCommit>,
        reply: oneshot::Sender<Result<Vec<EventEnvelope>, DbError>>,
    },
    CommitPlanSubmitted {
        req: Box<PlanSubmitCommit>,
        reply: oneshot::Sender<Result<Vec<EventEnvelope>, DbError>>,
    },
    CommitPlanDecisionIdempotent {
        cmd_id: Uuid,
        client_pubkey: String,
        req: Box<PlanDecisionCommit>,
        reply: oneshot::Sender<Result<PlanDecisionOutcome, DbError>>,
    },
    UpsertTeamTemplateIdempotent {
        cmd_id: Uuid,
        client_pubkey: String,
        template: Box<TeamTemplateDto>,
        now_ms: i64,
        reply: oneshot::Sender<TeamTemplateUpsertResult>,
    },
    DeleteTeamTemplateIdempotent {
        cmd_id: Uuid,
        client_pubkey: String,
        template_id: String,
        now_ms: i64,
        reply: oneshot::Sender<Result<DeleteTeamTemplateOutcome, DbError>>,
    },
    CommitTeamTopologyUpdate {
        req: Box<TeamTopologyCommit>,
        reply: oneshot::Sender<TeamTopologyCommitResult>,
    },
    CommitAgentsMdProposal {
        task_id: String,
        session_id: Option<String>,
        proposal: Box<AgentsMdSyncProposalDto>,
        now_ms: i64,
        reply: oneshot::Sender<Result<Vec<EventEnvelope>, DbError>>,
    },
    CommitAgentsMdDecisionIdempotent {
        cmd_id: Uuid,
        client_pubkey: String,
        req: Box<AgentsMdDecisionCommit>,
        reply: oneshot::Sender<Result<AgentsMdDecisionOutcome, DbError>>,
    },
    CommitSupervisorPatrolEvent {
        req: Box<SupervisorPatrolCommit>,
        reply: oneshot::Sender<SupervisorPatrolCommitResult>,
    },
    CommitResolveSupervisorEscalationIdempotent {
        cmd_id: Uuid,
        client_pubkey: String,
        req: Box<ResolveSupervisorEscalationCommit>,
        reply: oneshot::Sender<Result<ResolveSupervisorEscalationOutcome, DbError>>,
    },
    CommitDesignAssetProduced {
        req: Box<DesignAssetCommit>,
        reply: oneshot::Sender<Result<DesignAssetCommitOutcome, DbError>>,
    },
    CommitAdoptAssetIdempotent {
        cmd_id: Uuid,
        client_pubkey: String,
        task_id: String,
        blake3_hex: String,
        adopt: bool,
        ts_ms: i64,
        reply: oneshot::Sender<Result<AdoptAssetCommitOutcome, DbError>>,
    },
    UpsertCronJobIdempotent {
        cmd_id: Uuid,
        client_pubkey: String,
        job: Box<CronJobSummary>,
        ts_ms: i64,
        reply: oneshot::Sender<Result<UpsertCronJobOutcome, DbError>>,
    },
    SetCronJobEnabledIdempotent {
        cmd_id: Uuid,
        client_pubkey: String,
        cron_id: String,
        enabled: bool,
        next_fire_at_ms_when_enabled: Option<i64>,
        ts_ms: i64,
        reply: oneshot::Sender<Result<SetCronEnabledOutcome, DbError>>,
    },
    DeleteCronJobIdempotent {
        cmd_id: Uuid,
        client_pubkey: String,
        cron_id: String,
        ts_ms: i64,
        reply: oneshot::Sender<Result<DeleteCronJobOutcome, DbError>>,
    },
    RecordCronJobFired {
        req: Box<RecordCronFiredCommit>,
        reply: oneshot::Sender<Result<RecordCronFiredOutcome, DbError>>,
    },
    AdvanceCronJobSchedule {
        cron_id: String,
        enabled: bool,
        next_fire_at_ms: Option<i64>,
        ts_ms: i64,
        reply: oneshot::Sender<Result<Option<EventEnvelope>, DbError>>,
    },
    SetTaskMuteIdempotent {
        cmd_id: Uuid,
        client_pubkey: String,
        task_id: String,
        muted_until_ms: Option<i64>,
        ts_ms: i64,
        reply: oneshot::Sender<Result<SetTaskMuteOutcome, DbError>>,
    },
    SetTaskArchivedIdempotent {
        cmd_id: Uuid,
        client_pubkey: String,
        task_id: String,
        archive: bool,
        ts_ms: i64,
        reply: oneshot::Sender<Result<SetTaskArchivedOutcome, DbError>>,
    },
    RecordWorktreeGcExecutedIdempotent {
        cmd_id: Uuid,
        client_pubkey: String,
        cleaned_task_ids: Vec<String>,
        skipped_dirty_task_ids: Vec<String>,
        freed_bytes: u64,
        ts_ms: i64,
        reply: oneshot::Sender<Result<RecordWorktreeGcOutcome, DbError>>,
    },
    ImportV1ProjectsIdempotent {
        cmd_id: Uuid,
        client_pubkey: String,
        entries: Vec<V1ProjectImportCommitEntry>,
        pre_skipped_count: u32,
        ts_ms: i64,
        reply: oneshot::Sender<Result<ImportV1ProjectsOutcome, DbError>>,
    },
    RecordCutoverSignOffIdempotent {
        cmd_id: Uuid,
        client_pubkey: String,
        checklist_digest_blake3: String,
        note: Option<String>,
        ts_ms: i64,
        reply: oneshot::Sender<Result<RecordCutoverSignOffOutcome, DbError>>,
    },
    PutRawHostSetting {
        key: String,
        value_json: String,
        updated_at_ms: i64,
        reply: oneshot::Sender<Result<(), DbError>>,
    },
    SetTaskSystemHidden {
        task_id: String,
        hidden: bool,
        reply: oneshot::Sender<Result<(), DbError>>,
    },
    AppendLearningEpisode {
        episode: Box<LearningEpisodeDto>,
        reply: oneshot::Sender<Result<(LearningEpisodeDto, EventEnvelope), DbError>>,
    },
    UpsertLearningItemIdempotent {
        cmd_id: Uuid,
        client_pubkey: String,
        input: Box<LearningItemUpsertInput>,
        ts_ms: i64,
        reply: oneshot::Sender<Result<UpsertLearningItemOutcome, DbError>>,
    },
    RollbackLearningRevisionIdempotent {
        cmd_id: Uuid,
        client_pubkey: String,
        item_id: String,
        target_revision_no: u32,
        reason: Option<String>,
        ts_ms: i64,
        reply: oneshot::Sender<Result<RollbackLearningRevisionOutcome, DbError>>,
    },
    DeleteLearningItemIdempotent {
        cmd_id: Uuid,
        client_pubkey: String,
        item_id: String,
        ts_ms: i64,
        reply: oneshot::Sender<Result<DeleteLearningItemOutcome, DbError>>,
    },
    SyncGlobalMemoryBundleIdempotent {
        cmd_id: Uuid,
        client_pubkey: String,
        items: Vec<LearningItemDto>,
        ts_ms: i64,
        reply: oneshot::Sender<Result<SyncGlobalMemoryBundleOutcome, DbError>>,
    },
    RecordSessionLearningAttribution {
        attribution: SessionLearningAttributionDto,
        reply: oneshot::Sender<Result<Option<LearningItemDto>, DbError>>,
    },
    RecordHarnessRoutingOutcome {
        domain_key: String,
        harness: HarnessKind,
        model_id: String,
        rescue_win: bool,
        golden_oneshot: bool,
        failure: bool,
        ts_ms: i64,
        reply: oneshot::Sender<Result<HarnessRoutingPriorDto, DbError>>,
    },
    PutSelfEvolutionConfig {
        config: Box<SelfEvolutionConfigDto>,
        reply: oneshot::Sender<Result<(), DbError>>,
    },
    UpdateSelfEvolutionConfigIdempotent {
        cmd_id: Uuid,
        client_pubkey: String,
        config: Box<SelfEvolutionConfigDto>,
        ts_ms: i64,
        reply: oneshot::Sender<Result<UpdateSelfEvolutionConfigOutcome, DbError>>,
    },
    MarkLearningEpisodesStatus {
        episode_ids: Vec<String>,
        next_status: LearningEpisodeStatus,
        reply: oneshot::Sender<Result<u32, DbError>>,
    },
    ReplaceProjectFeatureTreeIdempotent {
        cmd_id: Uuid,
        client_pubkey: String,
        project_id: String,
        nodes: Vec<ProjectFeatureNodeDto>,
        ts_ms: i64,
        reply: oneshot::Sender<Result<ReplaceFeatureTreeOutcome, DbError>>,
    },
    UpdateFeatureNodeScheduleOutcome {
        update: Box<FeatureNodeScheduleOutcomeUpdate>,
        reply: oneshot::Sender<Result<(), DbError>>,
    },
    UpdateProjectOptimizationConfigIdempotent {
        cmd_id: Uuid,
        client_pubkey: String,
        config: Box<ProjectOptimizationConfigDto>,
        ts_ms: i64,
        reply: oneshot::Sender<Result<UpdateOptimizationConfigOutcome, DbError>>,
    },
    UpsertOptimizationFindingIdempotent {
        cmd_id: Uuid,
        client_pubkey: String,
        finding: Box<OptimizationFindingDto>,
        ts_ms: i64,
        reply: oneshot::Sender<Result<UpsertOptimizationFindingOutcome, DbError>>,
    },
    ClaimFindingsForNode {
        project_id: String,
        node_key: String,
        run_id: String,
        limit: usize,
        ts_ms: i64,
        reply: oneshot::Sender<Result<Vec<OptimizationFindingDto>, DbError>>,
    },
    SettleClaimedFindingsForRun {
        run_id: String,
        touched_paths: Vec<String>,
        failed_increment_attempt: bool,
        ts_ms: i64,
        reply: oneshot::Sender<Result<SettleFindingsOutcome, DbError>>,
    },
    UpsertOptimizationRun {
        run: Box<StoredOptimizationRunRecord>,
        reply: oneshot::Sender<Result<(), DbError>>,
    },
    CommitOptimizationRunEventIdempotent {
        cmd_id: Option<Uuid>,
        client_pubkey: String,
        run: Box<StoredOptimizationRunRecord>,
        dto: Box<cc_protocol::OptimizationRunDto>,
        expected_prior_dispositions: Option<Vec<cc_protocol::OptimizationRunDisposition>>,
        ts_ms: i64,
        reply: oneshot::Sender<Result<CommitOptimizationRunOutcome, DbError>>,
    },
    BackfillOptimizationRunDiffSnapshot {
        run_id: String,
        diff_snapshot: String,
        reply: oneshot::Sender<Result<bool, DbError>>,
    },
    IndexFtsBatch {
        max_rows: i64,
        reply: Option<oneshot::Sender<Result<u64, DbError>>>,
    },
    FlushAllFts {
        reply: oneshot::Sender<Result<u64, DbError>>,
    },
}

enum PendingReply {
    CommitIdempotent {
        reply: oneshot::Sender<Result<CommitOutcome, DbError>>,
        result: Result<CommitOutcome, DbError>,
    },
    AppendSystemEvents {
        reply: oneshot::Sender<Result<Vec<EventEnvelope>, DbError>>,
        result: Result<Vec<EventEnvelope>, DbError>,
    },
    UpsertSession {
        reply: oneshot::Sender<Result<bool, DbError>>,
        result: Result<bool, DbError>,
    },
    UpdateSessionLineageBridge {
        reply: oneshot::Sender<Result<bool, DbError>>,
        result: Result<bool, DbError>,
    },
    MarkSessionHandoffConsumed {
        reply: oneshot::Sender<Result<bool, DbError>>,
        result: Result<bool, DbError>,
    },
    ResetActiveSession {
        reply: oneshot::Sender<Result<usize, DbError>>,
        result: Result<usize, DbError>,
    },
    UpsertTaskAsset {
        reply: oneshot::Sender<Result<bool, DbError>>,
        result: Result<bool, DbError>,
    },
    CreatePendingApproval {
        reply: oneshot::Sender<Result<EventEnvelope, DbError>>,
        result: Result<EventEnvelope, DbError>,
    },
    HibernatePendingApproval {
        reply: oneshot::Sender<Result<Option<EventEnvelope>, DbError>>,
        result: Result<Option<EventEnvelope>, DbError>,
    },
    SubmitDiffCommentsBatchIdempotent {
        reply: oneshot::Sender<Result<(CommitOutcome, Vec<DiffCommentItem>), DbError>>,
        result: Result<(CommitOutcome, Vec<DiffCommentItem>), DbError>,
    },
    UpsertTurnCheckpoint {
        reply: oneshot::Sender<Result<bool, DbError>>,
        result: Result<bool, DbError>,
    },
    PruneTurnCheckpointsKeepLatest {
        reply: oneshot::Sender<Result<Vec<u32>, DbError>>,
        result: Result<Vec<u32>, DbError>,
    },
    RecordConvergedDedup {
        reply: oneshot::Sender<Result<u64, DbError>>,
        result: Result<u64, DbError>,
    },
    CommitCrossHarnessHandoffIdempotent {
        reply: oneshot::Sender<Result<(CommitOutcome, Vec<EventEnvelope>), DbError>>,
        result: Result<(CommitOutcome, Vec<EventEnvelope>), DbError>,
    },
    CommitSafeSwitchbackUpdateIdempotent {
        reply: oneshot::Sender<Result<CommitOutcome, DbError>>,
        result: Result<CommitOutcome, DbError>,
    },
    CommitExternalTakeoverIdempotent {
        reply: oneshot::Sender<ExternalTakeoverCommitResult>,
        result: ExternalTakeoverCommitResult,
    },
    CommitExternalSessionSyncIdempotent {
        reply: oneshot::Sender<Result<CommitOutcome, DbError>>,
        result: Result<CommitOutcome, DbError>,
    },
    CommitGoalControlIdempotent {
        reply: oneshot::Sender<GoalControlCommitResult>,
        result: GoalControlCommitResult,
    },
    CommitGoalSettlement {
        reply: oneshot::Sender<Result<Vec<EventEnvelope>, DbError>>,
        result: Result<Vec<EventEnvelope>, DbError>,
    },
    CommitPlanSubmitted {
        reply: oneshot::Sender<Result<Vec<EventEnvelope>, DbError>>,
        result: Result<Vec<EventEnvelope>, DbError>,
    },
    CommitPlanDecisionIdempotent {
        reply: oneshot::Sender<Result<PlanDecisionOutcome, DbError>>,
        result: Result<PlanDecisionOutcome, DbError>,
    },
    UpsertTeamTemplateIdempotent {
        reply: oneshot::Sender<TeamTemplateUpsertResult>,
        result: TeamTemplateUpsertResult,
    },
    DeleteTeamTemplateIdempotent {
        reply: oneshot::Sender<Result<DeleteTeamTemplateOutcome, DbError>>,
        result: Result<DeleteTeamTemplateOutcome, DbError>,
    },
    CommitTeamTopologyUpdate {
        reply: oneshot::Sender<TeamTopologyCommitResult>,
        result: TeamTopologyCommitResult,
    },
    CommitAgentsMdProposal {
        reply: oneshot::Sender<Result<Vec<EventEnvelope>, DbError>>,
        result: Result<Vec<EventEnvelope>, DbError>,
    },
    CommitAgentsMdDecisionIdempotent {
        reply: oneshot::Sender<Result<AgentsMdDecisionOutcome, DbError>>,
        result: Result<AgentsMdDecisionOutcome, DbError>,
    },
    CommitSupervisorPatrolEvent {
        reply: oneshot::Sender<SupervisorPatrolCommitResult>,
        result: SupervisorPatrolCommitResult,
    },
    CommitResolveSupervisorEscalationIdempotent {
        reply: oneshot::Sender<Result<ResolveSupervisorEscalationOutcome, DbError>>,
        result: Result<ResolveSupervisorEscalationOutcome, DbError>,
    },
    CommitDesignAssetProduced {
        reply: oneshot::Sender<Result<DesignAssetCommitOutcome, DbError>>,
        result: Result<DesignAssetCommitOutcome, DbError>,
    },
    CommitAdoptAssetIdempotent {
        reply: oneshot::Sender<Result<AdoptAssetCommitOutcome, DbError>>,
        result: Result<AdoptAssetCommitOutcome, DbError>,
    },
    UpsertCronJobIdempotent {
        reply: oneshot::Sender<Result<UpsertCronJobOutcome, DbError>>,
        result: Result<UpsertCronJobOutcome, DbError>,
    },
    SetCronJobEnabledIdempotent {
        reply: oneshot::Sender<Result<SetCronEnabledOutcome, DbError>>,
        result: Result<SetCronEnabledOutcome, DbError>,
    },
    DeleteCronJobIdempotent {
        reply: oneshot::Sender<Result<DeleteCronJobOutcome, DbError>>,
        result: Result<DeleteCronJobOutcome, DbError>,
    },
    RecordCronJobFired {
        reply: oneshot::Sender<Result<RecordCronFiredOutcome, DbError>>,
        result: Result<RecordCronFiredOutcome, DbError>,
    },
    AdvanceCronJobSchedule {
        reply: oneshot::Sender<Result<Option<EventEnvelope>, DbError>>,
        result: Result<Option<EventEnvelope>, DbError>,
    },
    SetTaskMuteIdempotent {
        reply: oneshot::Sender<Result<SetTaskMuteOutcome, DbError>>,
        result: Result<SetTaskMuteOutcome, DbError>,
    },
    SetTaskArchivedIdempotent {
        reply: oneshot::Sender<Result<SetTaskArchivedOutcome, DbError>>,
        result: Result<SetTaskArchivedOutcome, DbError>,
    },
    RecordWorktreeGcExecutedIdempotent {
        reply: oneshot::Sender<Result<RecordWorktreeGcOutcome, DbError>>,
        result: Result<RecordWorktreeGcOutcome, DbError>,
    },
    ImportV1ProjectsIdempotent {
        reply: oneshot::Sender<Result<ImportV1ProjectsOutcome, DbError>>,
        result: Result<ImportV1ProjectsOutcome, DbError>,
    },
    RecordCutoverSignOffIdempotent {
        reply: oneshot::Sender<Result<RecordCutoverSignOffOutcome, DbError>>,
        result: Result<RecordCutoverSignOffOutcome, DbError>,
    },
    PutRawHostSetting {
        reply: oneshot::Sender<Result<(), DbError>>,
        result: Result<(), DbError>,
    },
    SetTaskSystemHidden {
        reply: oneshot::Sender<Result<(), DbError>>,
        result: Result<(), DbError>,
    },
    AppendLearningEpisode {
        reply: oneshot::Sender<Result<(LearningEpisodeDto, EventEnvelope), DbError>>,
        result: Result<(LearningEpisodeDto, EventEnvelope), DbError>,
    },
    UpsertLearningItemIdempotent {
        reply: oneshot::Sender<Result<UpsertLearningItemOutcome, DbError>>,
        result: Result<UpsertLearningItemOutcome, DbError>,
    },
    RollbackLearningRevisionIdempotent {
        reply: oneshot::Sender<Result<RollbackLearningRevisionOutcome, DbError>>,
        result: Result<RollbackLearningRevisionOutcome, DbError>,
    },
    DeleteLearningItemIdempotent {
        reply: oneshot::Sender<Result<DeleteLearningItemOutcome, DbError>>,
        result: Result<DeleteLearningItemOutcome, DbError>,
    },
    SyncGlobalMemoryBundleIdempotent {
        reply: oneshot::Sender<Result<SyncGlobalMemoryBundleOutcome, DbError>>,
        result: Result<SyncGlobalMemoryBundleOutcome, DbError>,
    },
    RecordSessionLearningAttribution {
        reply: oneshot::Sender<Result<Option<LearningItemDto>, DbError>>,
        result: Result<Option<LearningItemDto>, DbError>,
    },
    RecordHarnessRoutingOutcome {
        reply: oneshot::Sender<Result<HarnessRoutingPriorDto, DbError>>,
        result: Result<HarnessRoutingPriorDto, DbError>,
    },
    PutSelfEvolutionConfig {
        reply: oneshot::Sender<Result<(), DbError>>,
        result: Result<(), DbError>,
    },
    UpdateSelfEvolutionConfigIdempotent {
        reply: oneshot::Sender<Result<UpdateSelfEvolutionConfigOutcome, DbError>>,
        result: Result<UpdateSelfEvolutionConfigOutcome, DbError>,
    },
    MarkLearningEpisodesStatus {
        reply: oneshot::Sender<Result<u32, DbError>>,
        result: Result<u32, DbError>,
    },
    ReplaceProjectFeatureTreeIdempotent {
        reply: oneshot::Sender<Result<ReplaceFeatureTreeOutcome, DbError>>,
        result: Result<ReplaceFeatureTreeOutcome, DbError>,
    },
    UpdateFeatureNodeScheduleOutcome {
        reply: oneshot::Sender<Result<(), DbError>>,
        result: Result<(), DbError>,
    },
    UpdateProjectOptimizationConfigIdempotent {
        reply: oneshot::Sender<Result<UpdateOptimizationConfigOutcome, DbError>>,
        result: Result<UpdateOptimizationConfigOutcome, DbError>,
    },
    UpsertOptimizationFindingIdempotent {
        reply: oneshot::Sender<Result<UpsertOptimizationFindingOutcome, DbError>>,
        result: Result<UpsertOptimizationFindingOutcome, DbError>,
    },
    ClaimFindingsForNode {
        reply: oneshot::Sender<Result<Vec<OptimizationFindingDto>, DbError>>,
        result: Result<Vec<OptimizationFindingDto>, DbError>,
    },
    SettleClaimedFindingsForRun {
        reply: oneshot::Sender<Result<SettleFindingsOutcome, DbError>>,
        result: Result<SettleFindingsOutcome, DbError>,
    },
    UpsertOptimizationRun {
        reply: oneshot::Sender<Result<(), DbError>>,
        result: Result<(), DbError>,
    },
    CommitOptimizationRunEventIdempotent {
        reply: oneshot::Sender<Result<CommitOptimizationRunOutcome, DbError>>,
        result: Result<CommitOptimizationRunOutcome, DbError>,
    },
    BackfillOptimizationRunDiffSnapshot {
        reply: oneshot::Sender<Result<bool, DbError>>,
        result: Result<bool, DbError>,
    },
}

impl PendingReply {
    fn deliver_committed(self) {
        match self {
            Self::CommitIdempotent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::AppendSystemEvents { reply, result } => {
                let _ = reply.send(result);
            }
            Self::UpsertSession { reply, result } => {
                let _ = reply.send(result);
            }
            Self::UpdateSessionLineageBridge { reply, result } => {
                let _ = reply.send(result);
            }
            Self::MarkSessionHandoffConsumed { reply, result } => {
                let _ = reply.send(result);
            }
            Self::ResetActiveSession { reply, result } => {
                let _ = reply.send(result);
            }
            Self::UpsertTaskAsset { reply, result } => {
                let _ = reply.send(result);
            }
            Self::CreatePendingApproval { reply, result } => {
                let _ = reply.send(result);
            }
            Self::HibernatePendingApproval { reply, result } => {
                let _ = reply.send(result);
            }
            Self::SubmitDiffCommentsBatchIdempotent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::UpsertTurnCheckpoint { reply, result } => {
                let _ = reply.send(result);
            }
            Self::PruneTurnCheckpointsKeepLatest { reply, result } => {
                let _ = reply.send(result);
            }
            Self::RecordConvergedDedup { reply, result } => {
                let _ = reply.send(result);
            }
            Self::CommitCrossHarnessHandoffIdempotent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::CommitSafeSwitchbackUpdateIdempotent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::CommitExternalTakeoverIdempotent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::CommitExternalSessionSyncIdempotent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::CommitGoalControlIdempotent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::CommitGoalSettlement { reply, result } => {
                let _ = reply.send(result);
            }
            Self::CommitPlanSubmitted { reply, result } => {
                let _ = reply.send(result);
            }
            Self::CommitPlanDecisionIdempotent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::UpsertTeamTemplateIdempotent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::DeleteTeamTemplateIdempotent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::CommitTeamTopologyUpdate { reply, result } => {
                let _ = reply.send(result);
            }
            Self::CommitAgentsMdProposal { reply, result } => {
                let _ = reply.send(result);
            }
            Self::CommitAgentsMdDecisionIdempotent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::CommitSupervisorPatrolEvent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::CommitResolveSupervisorEscalationIdempotent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::CommitDesignAssetProduced { reply, result } => {
                let _ = reply.send(result);
            }
            Self::CommitAdoptAssetIdempotent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::UpsertCronJobIdempotent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::SetCronJobEnabledIdempotent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::DeleteCronJobIdempotent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::RecordCronJobFired { reply, result } => {
                let _ = reply.send(result);
            }
            Self::AdvanceCronJobSchedule { reply, result } => {
                let _ = reply.send(result);
            }
            Self::SetTaskMuteIdempotent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::SetTaskArchivedIdempotent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::RecordWorktreeGcExecutedIdempotent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::ImportV1ProjectsIdempotent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::RecordCutoverSignOffIdempotent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::PutRawHostSetting { reply, result } => {
                let _ = reply.send(result);
            }
            Self::SetTaskSystemHidden { reply, result } => {
                let _ = reply.send(result);
            }
            Self::AppendLearningEpisode { reply, result } => {
                let _ = reply.send(result);
            }
            Self::UpsertLearningItemIdempotent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::RollbackLearningRevisionIdempotent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::DeleteLearningItemIdempotent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::SyncGlobalMemoryBundleIdempotent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::RecordSessionLearningAttribution { reply, result } => {
                let _ = reply.send(result);
            }
            Self::RecordHarnessRoutingOutcome { reply, result } => {
                let _ = reply.send(result);
            }
            Self::PutSelfEvolutionConfig { reply, result } => {
                let _ = reply.send(result);
            }
            Self::UpdateSelfEvolutionConfigIdempotent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::MarkLearningEpisodesStatus { reply, result } => {
                let _ = reply.send(result);
            }
            Self::ReplaceProjectFeatureTreeIdempotent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::UpdateFeatureNodeScheduleOutcome { reply, result } => {
                let _ = reply.send(result);
            }
            Self::UpdateProjectOptimizationConfigIdempotent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::UpsertOptimizationFindingIdempotent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::ClaimFindingsForNode { reply, result } => {
                let _ = reply.send(result);
            }
            Self::SettleClaimedFindingsForRun { reply, result } => {
                let _ = reply.send(result);
            }
            Self::UpsertOptimizationRun { reply, result } => {
                let _ = reply.send(result);
            }
            Self::CommitOptimizationRunEventIdempotent { reply, result } => {
                let _ = reply.send(result);
            }
            Self::BackfillOptimizationRunDiffSnapshot { reply, result } => {
                let _ = reply.send(result);
            }
        }
    }

    fn deliver_commit_failed(self, commit_err: &DbError) {
        match self {
            Self::CommitIdempotent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::AppendSystemEvents { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::UpsertSession { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::UpdateSessionLineageBridge { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::MarkSessionHandoffConsumed { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::ResetActiveSession { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::UpsertTaskAsset { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::CreatePendingApproval { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::HibernatePendingApproval { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::SubmitDiffCommentsBatchIdempotent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::UpsertTurnCheckpoint { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::PruneTurnCheckpointsKeepLatest { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::RecordConvergedDedup { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::CommitCrossHarnessHandoffIdempotent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::CommitSafeSwitchbackUpdateIdempotent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::CommitExternalTakeoverIdempotent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::CommitExternalSessionSyncIdempotent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::CommitGoalControlIdempotent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::CommitGoalSettlement { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::CommitPlanSubmitted { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::CommitPlanDecisionIdempotent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::UpsertTeamTemplateIdempotent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::DeleteTeamTemplateIdempotent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::CommitTeamTopologyUpdate { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::CommitAgentsMdProposal { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::CommitAgentsMdDecisionIdempotent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::CommitSupervisorPatrolEvent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::CommitResolveSupervisorEscalationIdempotent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::CommitDesignAssetProduced { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::CommitAdoptAssetIdempotent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::UpsertCronJobIdempotent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::SetCronJobEnabledIdempotent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::DeleteCronJobIdempotent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::RecordCronJobFired { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::AdvanceCronJobSchedule { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::SetTaskMuteIdempotent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::SetTaskArchivedIdempotent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::RecordWorktreeGcExecutedIdempotent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::ImportV1ProjectsIdempotent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::RecordCutoverSignOffIdempotent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::PutRawHostSetting { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::SetTaskSystemHidden { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::AppendLearningEpisode { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::UpsertLearningItemIdempotent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::RollbackLearningRevisionIdempotent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::DeleteLearningItemIdempotent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::SyncGlobalMemoryBundleIdempotent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::RecordSessionLearningAttribution { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::RecordHarnessRoutingOutcome { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::PutSelfEvolutionConfig { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::UpdateSelfEvolutionConfigIdempotent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::MarkLearningEpisodesStatus { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::ReplaceProjectFeatureTreeIdempotent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::UpdateFeatureNodeScheduleOutcome { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::UpdateProjectOptimizationConfigIdempotent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::UpsertOptimizationFindingIdempotent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::ClaimFindingsForNode { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::SettleClaimedFindingsForRun { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::UpsertOptimizationRun { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::CommitOptimizationRunEventIdempotent { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
            Self::BackfillOptimizationRunDiffSnapshot { reply, result } => {
                let err = match result {
                    Ok(_) => commit_err.clone(),
                    Err(orig) => orig,
                };
                let _ = reply.send(Err(err));
            }
        }
    }
}

enum DbLocation {
    File(PathBuf),
    SharedMemoryUri(String),
}

struct HostStoreInner {
    host_id: String,
    tx: Mutex<Option<mpsc::Sender<WriterCommand>>>,
    readers: Vec<Mutex<Connection>>,
    reader_rr: AtomicUsize,
    /// Shared-cache in-memory SQLite (`mode=memory&cache=shared`) cannot use WAL and ignores
    /// `PRAGMA busy_timeout` on table-level `SQLITE_LOCKED`. Coordinate readers vs. writer via
    /// this lock ONLY for `DbLocation::SharedMemoryUri`; file-backed WAL databases keep `None`
    /// for 100% lock-free concurrent readers.
    shared_mem_lock: Option<Arc<std::sync::RwLock<()>>>,
    busy_count: Arc<AtomicUsize>,
    fts_notify: Arc<(Mutex<bool>, Condvar)>,
    shutdown: Arc<AtomicBool>,
    writer_handle: Mutex<Option<JoinHandle<()>>>,
    fts_handle: Mutex<Option<JoinHandle<()>>>,
}

struct HostReaderGuard<'a> {
    conn: std::sync::MutexGuard<'a, Connection>,
    _shared_read: Option<std::sync::RwLockReadGuard<'a, ()>>,
}

impl std::ops::Deref for HostReaderGuard<'_> {
    type Target = Connection;

    fn deref(&self) -> &Self::Target {
        &self.conn
    }
}

impl Drop for HostStoreInner {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        {
            let (lock, cvar) = &*self.fts_notify;
            let mut pending = lock.lock().unwrap_or_else(|e| e.into_inner());
            *pending = true;
            cvar.notify_all();
        }
        // Drop external sender first; FtsIndexerWorker holds its own clone until it exits,
        // so writer stays alive to answer any in-flight FTS chunk and then exits cleanly.
        if let Ok(mut guard) = self.tx.lock() {
            guard.take();
        }
        if let Ok(mut h) = self.fts_handle.lock()
            && let Some(handle) = h.take()
        {
            let _ = handle.join();
        }
        if let Ok(mut h) = self.writer_handle.lock()
            && let Some(handle) = h.take()
        {
            let _ = handle.join();
        }
    }
}

/// Production SQLite WAL Host SSoT Store backed by a single-writer Actor thread and an
/// asynchronous `FtsIndexerWorker` (zero `AFTER INSERT` triggers, `SQLITE_BUSY == 0`).
#[derive(Clone)]
pub struct SqliteHostStore {
    inner: Arc<HostStoreInner>,
}

impl SqliteHostStore {
    /// Opens or creates a file-backed WAL SQLite Host SSoT database.
    pub fn open_file(path: impl AsRef<Path>, host_id: impl Into<String>) -> Result<Self, DbError> {
        Self::open_internal(DbLocation::File(path.as_ref().to_path_buf()), host_id.into())
    }

    /// Opens an isolated in-memory shared-cache SQLite Host SSoT database (`CS-08` test adapter).
    pub fn open_in_memory(host_id: impl Into<String>) -> Result<Self, DbError> {
        let uri = format!(
            "file:cc_host_mem_{}?mode=memory&cache=shared",
            Uuid::now_v7().simple()
        );
        Self::open_internal(DbLocation::SharedMemoryUri(uri), host_id.into())
    }

    fn open_internal(location: DbLocation, host_id: String) -> Result<Self, DbError> {
        let mut writer_conn = open_writer_connection(&location)?;
        run_host_migration(&mut writer_conn, &host_id)?;

        let reader_count = 4usize;
        let mut readers = Vec::with_capacity(reader_count);
        for _ in 0..reader_count {
            readers.push(Mutex::new(open_reader_connection(&location)?));
        }

        let (tx, rx) = mpsc::channel::<WriterCommand>(WRITER_CHANNEL_CAPACITY);
        let shared_mem_lock = match location {
            DbLocation::SharedMemoryUri(_) => Some(Arc::new(std::sync::RwLock::new(()))),
            DbLocation::File(_) => None,
        };
        let busy_count = Arc::new(AtomicUsize::new(0));
        let fts_notify = Arc::new((Mutex::new(true), Condvar::new()));
        let shutdown = Arc::new(AtomicBool::new(false));

        let writer_busy = Arc::clone(&busy_count);
        let writer_notify = Arc::clone(&fts_notify);
        let writer_shared_lock = shared_mem_lock.clone();
        let writer_host_id = host_id.clone();
        let writer_handle = thread::Builder::new()
            .name("cc-db-host-writer".into())
            .spawn(move || {
                run_writer_actor(
                    writer_conn,
                    writer_host_id,
                    rx,
                    writer_busy,
                    writer_notify,
                    writer_shared_lock,
                );
            })
            .map_err(|e| DbError::WriteFailed(format!("spawn writer thread: {e}")))?;

        let fts_tx = tx.clone();
        let fts_notify_worker = Arc::clone(&fts_notify);
        let fts_shutdown = Arc::clone(&shutdown);
        let fts_handle = match thread::Builder::new()
            .name("cc-db-host-fts".into())
            .spawn(move || {
                run_fts_worker(fts_tx, fts_notify_worker, fts_shutdown);
            }) {
            Ok(h) => h,
            Err(e) => {
                drop(tx);
                let _ = writer_handle.join();
                return Err(DbError::WriteFailed(format!("spawn fts worker thread: {e}")));
            }
        };

        Ok(Self {
            inner: Arc::new(HostStoreInner {
                host_id,
                tx: Mutex::new(Some(tx)),
                readers,
                reader_rr: AtomicUsize::new(0),
                shared_mem_lock,
                busy_count,
                fts_notify,
                shutdown,
                writer_handle: Mutex::new(Some(writer_handle)),
                fts_handle: Mutex::new(Some(fts_handle)),
            }),
        })
    }

    pub fn host_id(&self) -> &str {
        &self.inner.host_id
    }

    /// Returns total `SQLITE_BUSY` / `SQLITE_LOCKED` occurrences observed by `DbWriterActor`.
    pub fn busy_count(&self) -> usize {
        self.inner.busy_count.load(Ordering::Relaxed)
    }

    /// Deterministically flushes all unindexed `event_log` rows into `events_fts` and returns the
    /// number of rows indexed.
    pub async fn flush_fts(&self) -> Result<u64, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::FlushAllFts { reply: reply_tx })
            .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn send_writer(&self, cmd: WriterCommand) -> Result<(), DbError> {
        let sender = {
            let guard = self.inner.tx.lock().map_err(|_| DbError::ActorClosed)?;
            guard.clone().ok_or(DbError::ActorClosed)?
        };
        sender.send(cmd).await.map_err(|_| DbError::ActorClosed)
    }
}

impl HostStoreInner {
    fn acquire_reader(&self) -> Result<HostReaderGuard<'_>, DbError> {
        let shared_read = self
            .shared_mem_lock
            .as_ref()
            .map(|rw| rw.read().unwrap_or_else(|e| e.into_inner()));
        let len = self.readers.len();
        let start = self.reader_rr.fetch_add(1, Ordering::Relaxed) % len;
        for offset in 0..len {
            match self.readers[(start + offset) % len].try_lock() {
                Ok(conn) => {
                    return Ok(HostReaderGuard {
                        conn,
                        _shared_read: shared_read,
                    });
                }
                Err(std::sync::TryLockError::WouldBlock) => continue,
                Err(std::sync::TryLockError::Poisoned(_)) => {
                    return Err(DbError::WriteFailed("reader lock poisoned".into()));
                }
            }
        }
        let conn = self.readers[start]
            .lock()
            .map_err(|_| DbError::WriteFailed("reader lock poisoned".into()))?;
        Ok(HostReaderGuard {
            conn,
            _shared_read: shared_read,
        })
    }
}

impl HostStore for SqliteHostStore {
    async fn commit_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        mutation: HostMutation,
    ) -> Result<CommitOutcome, DbError> {
        if cmd_id.get_version() != Some(Version::SortRand) {
            return Err(DbError::InvalidArgument(
                "client_cmd_id must be a valid RFC 9562 UUIDv7".into(),
            ));
        }
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::CommitIdempotent {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            mutation: Box::new(mutation),
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn append_system_events(
        &self,
        events: Vec<NewHostEvent>,
    ) -> Result<Vec<EventEnvelope>, DbError> {
        if events.is_empty() {
            return Ok(Vec::new());
        }
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::AppendSystemEvents {
            events,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn replay_since(&self, since_seq: u64, limit: u32) -> Result<Vec<EventEnvelope>, DbError> {
        if limit == 0 || limit > MAX_REPLAY_LIMIT {
            return Err(DbError::InvalidArgument(format!(
                "replay_since limit must be in 1..={MAX_REPLAY_LIMIT}, got {limit}"
            )));
        }
        let inner = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT event_seq, project_id, task_id, session_id, ts_ms, causality_cmd_id, payload_rmp
                     FROM event_log
                     WHERE event_seq > ?1
                     ORDER BY event_seq ASC
                     LIMIT ?2",
                )
                .map_err(map_rusqlite_error)?;
            let since_i64 = since_seq.min(i64::MAX as u64) as i64;
            let rows = stmt
                .query_map(params![since_i64, limit as i64], |row| {
                    parse_event_row(&inner.host_id, row)
                })
                .map_err(map_rusqlite_error)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(map_rusqlite_error)?);
            }
            Ok(out)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("replay_since join: {e}")))?
    }

    async fn fetch_events_before(
        &self,
        task_id: &str,
        before_seq: u64,
        limit: u32,
    ) -> Result<Vec<EventEnvelope>, DbError> {
        if limit == 0 || limit > MAX_BEFORE_LIMIT {
            return Err(DbError::InvalidArgument(format!(
                "fetch_events_before limit must be in 1..={MAX_BEFORE_LIMIT}, got {limit}"
            )));
        }
        let inner = Arc::clone(&self.inner);
        let task_id = task_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT event_seq, project_id, task_id, session_id, ts_ms, causality_cmd_id, payload_rmp
                     FROM event_log
                     WHERE task_id = ?1 AND event_seq < ?2
                     ORDER BY event_seq DESC
                     LIMIT ?3",
                )
                .map_err(map_rusqlite_error)?;
            let before_i64 = before_seq.min(i64::MAX as u64) as i64;
            let rows = stmt
                .query_map(params![task_id, before_i64, limit as i64], |row| {
                    parse_event_row(&inner.host_id, row)
                })
                .map_err(map_rusqlite_error)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(map_rusqlite_error)?);
            }
            Ok(out)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("fetch_events_before join: {e}")))?
    }

    async fn search_events(
        &self,
        query: &str,
        task_id: Option<&str>,
        limit: u32,
    ) -> Result<Vec<SearchHit>, DbError> {
        let trimmed = query.trim().to_owned();
        if trimmed.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let inner = Arc::clone(&self.inner);
        let task_id = task_id.map(str::to_owned);
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let use_fts = trimmed.chars().count() >= 3;
            let mut hits = Vec::new();

            if use_fts {
                let phrase = escape_fts5_phrase(&trimmed);
                if let Some(tid) = task_id {
                    let mut stmt = conn
                        .prepare_cached(
                            "SELECT e.event_seq, e.project_id, e.task_id, e.kind, e.ts_ms, e.searchable_text
                             FROM events_fts f
                             JOIN event_log e ON e.event_seq = f.rowid
                             WHERE events_fts MATCH ?1 AND e.task_id = ?2
                             ORDER BY f.rowid DESC
                             LIMIT ?3",
                        )
                        .map_err(map_rusqlite_error)?;
                    let rows = stmt
                        .query_map(params![phrase, tid, limit as i64], |row| {
                            parse_host_search_hit(&inner.host_id, &trimmed, row)
                        })
                        .map_err(map_rusqlite_error)?;
                    for row in rows {
                        hits.push(row.map_err(map_rusqlite_error)?);
                    }
                } else {
                    let mut stmt = conn
                        .prepare_cached(
                            "SELECT e.event_seq, e.project_id, e.task_id, e.kind, e.ts_ms, e.searchable_text
                             FROM events_fts f
                             JOIN event_log e ON e.event_seq = f.rowid
                             WHERE events_fts MATCH ?1
                             ORDER BY f.rowid DESC
                             LIMIT ?2",
                        )
                        .map_err(map_rusqlite_error)?;
                    let rows = stmt
                        .query_map(params![phrase, limit as i64], |row| {
                            parse_host_search_hit(&inner.host_id, &trimmed, row)
                        })
                        .map_err(map_rusqlite_error)?;
                    for row in rows {
                        hits.push(row.map_err(map_rusqlite_error)?);
                    }
                }
            } else {
                let pattern = escape_like_contains(&trimmed);
                if let Some(tid) = task_id {
                    let mut stmt = conn
                        .prepare_cached(
                            "SELECT event_seq, project_id, task_id, kind, ts_ms, searchable_text
                             FROM (
                               SELECT event_seq, project_id, task_id, kind, ts_ms, searchable_text
                               FROM event_log
                               WHERE task_id = ?2
                               ORDER BY event_seq DESC
                               LIMIT ?3
                             )
                             WHERE searchable_text IS NOT NULL
                               AND searchable_text LIKE ?1 ESCAPE '\\'
                             ORDER BY event_seq DESC
                             LIMIT ?4",
                        )
                        .map_err(map_rusqlite_error)?;
                    let rows = stmt
                        .query_map(
                            params![pattern, tid, SHORT_QUERY_SCAN_LIMIT, limit as i64],
                            |row| parse_host_search_hit(&inner.host_id, &trimmed, row),
                        )
                        .map_err(map_rusqlite_error)?;
                    for row in rows {
                        hits.push(row.map_err(map_rusqlite_error)?);
                    }
                } else {
                    let mut stmt = conn
                        .prepare_cached(
                            "SELECT event_seq, project_id, task_id, kind, ts_ms, searchable_text
                             FROM (
                               SELECT event_seq, project_id, task_id, kind, ts_ms, searchable_text
                               FROM event_log
                               ORDER BY event_seq DESC
                               LIMIT ?2
                             )
                             WHERE searchable_text IS NOT NULL
                               AND searchable_text LIKE ?1 ESCAPE '\\'
                             ORDER BY event_seq DESC
                             LIMIT ?3",
                        )
                        .map_err(map_rusqlite_error)?;
                    let rows = stmt
                        .query_map(
                            params![pattern, SHORT_QUERY_SCAN_LIMIT, limit as i64],
                            |row| parse_host_search_hit(&inner.host_id, &trimmed, row),
                        )
                        .map_err(map_rusqlite_error)?;
                    for row in rows {
                        hits.push(row.map_err(map_rusqlite_error)?);
                    }
                }
            }

            enrich_host_search_hits(&conn, &mut hits)?;
            Ok(hits)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("search_events join: {e}")))?
    }

    async fn fts_lag_count(&self) -> Result<u64, DbError> {
        let inner = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let max_seq: i64 = conn
                .query_row("SELECT COALESCE(MAX(event_seq), 0) FROM event_log", [], |r| {
                    r.get(0)
                })
                .map_err(map_rusqlite_error)?;
            let indexed: i64 = conn
                .query_row(
                    "SELECT last_indexed_seq FROM fts_index_state WHERE id = 1",
                    [],
                    |r| r.get(0),
                )
                .map_err(map_rusqlite_error)?;
            Ok(max_seq.saturating_sub(indexed).max(0) as u64)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("fts_lag_count join: {e}")))?
    }

    async fn list_authorized_clients(&self) -> Result<Vec<AuthorizedClientSummary>, DbError> {
        let inner = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT client_pubkey_hex, x25519_pubkey_hex, device_alias, client_form, paired_at_ms, revoked_at_ms
                     FROM authorized_clients
                     ORDER BY paired_at_ms ASC",
                )
                .map_err(map_rusqlite_error)?;
            let rows = stmt
                .query_map([], |row| {
                    let form_str: String = row.get(3)?;
                    let client_form = parse_client_form(&form_str);
                    Ok(AuthorizedClientSummary {
                        client_pubkey_hex: row.get(0)?,
                        x25519_pubkey_hex: row.get(1)?,
                        device_alias: row.get(2)?,
                        client_form,
                        paired_at_ms: row.get(4)?,
                        revoked_at_ms: row.get(5)?,
                        is_current_device: false,
                    })
                })
                .map_err(map_rusqlite_error)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(map_rusqlite_error)?);
            }
            Ok(out)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("list_authorized_clients join: {e}")))?
    }

    async fn is_client_authorized(&self, client_pubkey_hex: &str) -> Result<bool, DbError> {
        let inner = Arc::clone(&self.inner);
        let pubkey = client_pubkey_hex.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT revoked_at_ms FROM authorized_clients WHERE client_pubkey_hex = ?1",
                )
                .map_err(map_rusqlite_error)?;
            let found: rusqlite::Result<Option<i64>> = stmt.query_row(params![pubkey], |r| r.get(0));
            match found {
                Ok(None) => Ok(true),
                Ok(Some(_)) => Ok(false),
                Err(rusqlite::Error::QueryReturnedNoRows) => Ok(false),
                Err(e) => Err(map_rusqlite_error(e)),
            }
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("is_client_authorized join: {e}")))?
    }

    async fn find_dedup_seq(&self, cmd_id: Uuid) -> Result<Option<u64>, DbError> {
        let inner = Arc::clone(&self.inner);
        let cmd_id_str = cmd_id.to_string();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached("SELECT result_seq FROM cmd_dedup_log WHERE client_cmd_id = ?1")
                .map_err(map_rusqlite_error)?;
            let found: rusqlite::Result<i64> = stmt.query_row(params![cmd_id_str], |r| r.get(0));
            match found {
                Ok(seq) => Ok(Some(seq.max(0) as u64)),
                Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
                Err(e) => Err(map_rusqlite_error(e)),
            }
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("find_dedup_seq join: {e}")))?
    }

    async fn get_host_doctor_report(&self) -> Result<Option<HostDoctorReport>, DbError> {
        let inner = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT value_json FROM host_settings WHERE key = 'host_doctor_report'",
                )
                .map_err(map_rusqlite_error)?;
            let raw: rusqlite::Result<String> = stmt.query_row([], |r| r.get(0));
            match raw {
                Ok(json) => {
                    let report: HostDoctorReport = serde_json::from_str(&json)
                        .map_err(|e| DbError::WriteFailed(format!("decode doctor report: {e}")))?;
                    Ok(Some(report))
                }
                Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
                Err(e) => Err(map_rusqlite_error(e)),
            }
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("get_host_doctor_report join: {e}")))?
    }

    async fn get_effective_settings(&self) -> Result<EffectiveSettings, DbError> {
        let inner = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let clone_root: String = conn
                .query_row(
                    "SELECT managed_clone_root FROM host_meta WHERE host_id = ?1",
                    params![inner.host_id],
                    |r| r.get(0),
                )
                .unwrap_or_else(|_| "~/.cc-agent-rs/repos".to_owned());

            let raw: rusqlite::Result<String> = conn.query_row(
                "SELECT value_json FROM host_settings WHERE key = 'effective_settings'",
                [],
                |r| r.get(0),
            );
            match raw {
                Ok(json) => {
                    let mut settings: EffectiveSettings = serde_json::from_str(&json)
                        .map_err(|e| {
                            DbError::WriteFailed(format!("decode effective_settings: {e}"))
                        })?;
                    if settings.host_id.is_empty() {
                        settings.host_id = inner.host_id.clone();
                    }
                    if settings.managed_clone_root.is_empty() {
                        settings.managed_clone_root = clone_root;
                    }
                    if settings.equivalence_groups.is_empty() {
                        settings.equivalence_groups = builtin_equivalence_groups();
                    }
                    if !(50..=95).contains(&settings.quota_warning_pct) {
                        settings.quota_warning_pct = DEFAULT_QUOTA_WARNING_PCT;
                    }
                    Ok(settings)
                }
                Err(rusqlite::Error::QueryReturnedNoRows) => Ok(EffectiveSettings {
                    host_id: inner.host_id.clone(),
                    default_triple: ExecutorTriple {
                        harness: HarnessKind::Claude,
                        model_id: "claude-sonnet-4-6".to_owned(),
                        effort: EffortLevel::High,
                    },
                    permission_level: PermissionLevel::Supervised,
                    disposal_policy: DisposalPolicy::CreatePr,
                    relay_url: None,
                    managed_clone_root: clone_root,
                    dnd_start_hhmm: None,
                    dnd_end_hhmm: None,
                    dnd_timezone: None,
                    equivalence_groups: builtin_equivalence_groups(),
                    quota_warning_pct: DEFAULT_QUOTA_WARNING_PCT,
                }),
                Err(e) => Err(map_rusqlite_error(e)),
            }
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("get_effective_settings join: {e}")))?
    }

    async fn list_projects(&self) -> Result<Vec<ProjectSummary>, DbError> {
        let inner = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT project_id, name, repo_path, github_repo, default_branch, safe_commands_json, deploy_command, max_concurrent, fallback_chain_json, created_at_ms
                     FROM projects
                     ORDER BY created_at_ms ASC, project_id ASC",
                )
                .map_err(map_rusqlite_error)?;
            let rows = stmt
                .query_map([], parse_project_row)
                .map_err(map_rusqlite_error)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(map_rusqlite_error)?);
            }
            Ok(out)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("list_projects join: {e}")))?
    }

    async fn get_project(&self, project_id: &str) -> Result<Option<ProjectSummary>, DbError> {
        let inner = Arc::clone(&self.inner);
        let project_id = project_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT project_id, name, repo_path, github_repo, default_branch, safe_commands_json, deploy_command, max_concurrent, fallback_chain_json, created_at_ms
                     FROM projects
                     WHERE project_id = ?1",
                )
                .map_err(map_rusqlite_error)?;
            match stmt.query_row(params![project_id], parse_project_row) {
                Ok(p) => Ok(Some(p)),
                Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
                Err(e) => Err(map_rusqlite_error(e)),
            }
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("get_project join: {e}")))?
    }

    async fn find_project_by_repo_path(
        &self,
        normalized_repo_path: &str,
    ) -> Result<Option<ProjectSummary>, DbError> {
        let inner = Arc::clone(&self.inner);
        let normalized_repo_path = normalized_repo_path.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT project_id, name, repo_path, github_repo, default_branch, safe_commands_json, deploy_command, max_concurrent, fallback_chain_json, created_at_ms
                     FROM projects
                     WHERE repo_path = ?1",
                )
                .map_err(map_rusqlite_error)?;
            match stmt.query_row(params![normalized_repo_path], parse_project_row) {
                Ok(p) => Ok(Some(p)),
                Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
                Err(e) => Err(map_rusqlite_error(e)),
            }
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("find_project_by_repo_path join: {e}")))?
    }

    async fn get_managed_clone_root(&self) -> Result<String, DbError> {
        let settings = self.get_effective_settings().await?;
        if !settings.managed_clone_root.trim().is_empty() {
            Ok(settings.managed_clone_root)
        } else {
            Ok("~/.cc-agent-rs/repos".to_owned())
        }
    }

    async fn list_tasks(&self, project_id: Option<&str>) -> Result<Vec<TaskDetail>, DbError> {
        let inner = Arc::clone(&self.inner);
        let project_filter = project_id.map(str::to_owned);
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut out = Vec::new();
            if let Some(pid) = project_filter {
                let mut stmt = conn
                    .prepare_cached(
                        "SELECT task_id, project_id, title, work_mode, branch_name, base_branch, worktree_path, status, last_turn_seq, permission_level, default_triple_json, disposal_policy, session_trust_rules_json, (SELECT COUNT(*) FROM approvals a WHERE a.task_id = tasks.task_id AND a.status = 'pending') AS pending_approval_count, created_at_ms, updated_at_ms, (SELECT s.channel_id FROM sessions s WHERE s.task_id = tasks.task_id AND s.role_slot = 'implementer' AND s.status != 'switched_out' ORDER BY s.updated_at_ms DESC, s.session_id DESC LIMIT 1) AS active_channel_id, (SELECT s.lineage_bridge_json FROM sessions s WHERE s.task_id = tasks.task_id AND s.role_slot = 'implementer' AND s.status != 'switched_out' ORDER BY s.updated_at_ms DESC, s.session_id DESC LIMIT 1) AS active_lineage_json, goal_contract_json, team_template_json, muted_until_ms, archived_at_ms
                     FROM tasks
                     WHERE project_id = ?1 AND system_hidden = 0
                     ORDER BY created_at_ms DESC, task_id DESC",
                    )
                    .map_err(map_rusqlite_error)?;
                let rows = stmt
                    .query_map(params![pid], |row| parse_task_row(&inner.host_id, row))
                    .map_err(map_rusqlite_error)?;
                for row in rows {
                    out.push(row.map_err(map_rusqlite_error)?);
                }
            } else {
                let mut stmt = conn
                    .prepare_cached(
                        "SELECT task_id, project_id, title, work_mode, branch_name, base_branch, worktree_path, status, last_turn_seq, permission_level, default_triple_json, disposal_policy, session_trust_rules_json, (SELECT COUNT(*) FROM approvals a WHERE a.task_id = tasks.task_id AND a.status = 'pending') AS pending_approval_count, created_at_ms, updated_at_ms, (SELECT s.channel_id FROM sessions s WHERE s.task_id = tasks.task_id AND s.role_slot = 'implementer' AND s.status != 'switched_out' ORDER BY s.updated_at_ms DESC, s.session_id DESC LIMIT 1) AS active_channel_id, (SELECT s.lineage_bridge_json FROM sessions s WHERE s.task_id = tasks.task_id AND s.role_slot = 'implementer' AND s.status != 'switched_out' ORDER BY s.updated_at_ms DESC, s.session_id DESC LIMIT 1) AS active_lineage_json, goal_contract_json, team_template_json, muted_until_ms, archived_at_ms
                     FROM tasks
                     WHERE system_hidden = 0
                     ORDER BY created_at_ms DESC, task_id DESC",
                    )
                    .map_err(map_rusqlite_error)?;
                let rows = stmt
                    .query_map([], |row| parse_task_row(&inner.host_id, row))
                    .map_err(map_rusqlite_error)?;
                for row in rows {
                    out.push(row.map_err(map_rusqlite_error)?);
                }
            }
            for task in &mut out {
                let summaries = load_task_checkpoint_summaries_tx(&conn, &task.task_id)?;
                if !summaries.is_empty() {
                    task.checkpoints = Some(summaries);
                }
            }
            Ok(out)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("list_tasks join: {e}")))?
    }

    async fn get_task(&self, task_id: &str) -> Result<Option<TaskDetail>, DbError> {
        let inner = Arc::clone(&self.inner);
        let task_id = task_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                "SELECT task_id, project_id, title, work_mode, branch_name, base_branch, worktree_path, status, last_turn_seq, permission_level, default_triple_json, disposal_policy, session_trust_rules_json, (SELECT COUNT(*) FROM approvals a WHERE a.task_id = tasks.task_id AND a.status = 'pending') AS pending_approval_count, created_at_ms, updated_at_ms, (SELECT s.channel_id FROM sessions s WHERE s.task_id = tasks.task_id AND s.role_slot = 'implementer' AND s.status != 'switched_out' ORDER BY s.updated_at_ms DESC, s.session_id DESC LIMIT 1) AS active_channel_id, (SELECT s.lineage_bridge_json FROM sessions s WHERE s.task_id = tasks.task_id AND s.role_slot = 'implementer' AND s.status != 'switched_out' ORDER BY s.updated_at_ms DESC, s.session_id DESC LIMIT 1) AS active_lineage_json, goal_contract_json, team_template_json, muted_until_ms, archived_at_ms
                 FROM tasks
                 WHERE task_id = ?1",
                )
                .map_err(map_rusqlite_error)?;
            match stmt.query_row(params![task_id], |row| parse_task_row(&inner.host_id, row)) {
                Ok(mut task) => {
                    let summaries = load_task_checkpoint_summaries_tx(&conn, &task.task_id)?;
                    if !summaries.is_empty() {
                        task.checkpoints = Some(summaries);
                    }
                    Ok(Some(task))
                }
                Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
                Err(e) => Err(map_rusqlite_error(e)),
            }
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("get_task join: {e}")))?
    }

    async fn find_active_main_dir_write_task(
        &self,
        project_id: &str,
    ) -> Result<Option<TaskDetail>, DbError> {
        let inner = Arc::clone(&self.inner);
        let project_id = project_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                "SELECT task_id, project_id, title, work_mode, branch_name, base_branch, worktree_path, status, last_turn_seq, permission_level, default_triple_json, disposal_policy, session_trust_rules_json, (SELECT COUNT(*) FROM approvals a WHERE a.task_id = tasks.task_id AND a.status = 'pending') AS pending_approval_count, created_at_ms, updated_at_ms, (SELECT s.channel_id FROM sessions s WHERE s.task_id = tasks.task_id AND s.role_slot = 'implementer' AND s.status != 'switched_out' ORDER BY s.updated_at_ms DESC, s.session_id DESC LIMIT 1) AS active_channel_id, (SELECT s.lineage_bridge_json FROM sessions s WHERE s.task_id = tasks.task_id AND s.role_slot = 'implementer' AND s.status != 'switched_out' ORDER BY s.updated_at_ms DESC, s.session_id DESC LIMIT 1) AS active_lineage_json, goal_contract_json, team_template_json, muted_until_ms, archived_at_ms
                 FROM tasks
                 WHERE project_id = ?1
                   AND work_mode = 'main_dir'
                   AND permission_level != 'read_only'
                   AND status NOT IN ('completed', 'cancelled', 'failed')
                 ORDER BY created_at_ms DESC
                 LIMIT 1",
                )
                .map_err(map_rusqlite_error)?;
            match stmt.query_row(params![project_id], |row| parse_task_row(&inner.host_id, row)) {
                Ok(task) => Ok(Some(task)),
                Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
                Err(e) => Err(map_rusqlite_error(e)),
            }
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("find_active_main_dir_write_task join: {e}")))?
    }

    async fn get_active_session(
        &self,
        task_id: &str,
        role_slot: RoleSlot,
    ) -> Result<Option<StoredSessionRecord>, DbError> {
        let inner = Arc::clone(&self.inner);
        let task_id = task_id.to_owned();
        let role_str = role_slot_str(&role_slot).into_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT session_id, task_id, role_slot, session_kind, harness, model_id, effort_level,
                            channel_id, permission_level, external_thread_id, context_usage_pct,
                            lineage_bridge_json, switched_from_id, switched_to_id, status, updated_at_ms
                     FROM sessions
                     WHERE task_id = ?1 AND role_slot = ?2 AND status != 'switched_out'
                     ORDER BY updated_at_ms DESC, session_id DESC
                     LIMIT 1",
                )
                .map_err(map_rusqlite_error)?;
            match stmt.query_row(params![task_id, role_str], parse_session_row) {
                Ok(sess) => Ok(Some(sess)),
                Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
                Err(e) => Err(map_rusqlite_error(e)),
            }
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("get_active_session join: {e}")))?
    }

    async fn list_task_sessions(
        &self,
        task_id: &str,
    ) -> Result<Vec<StoredSessionRecord>, DbError> {
        let inner = Arc::clone(&self.inner);
        let task_id = task_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT session_id, task_id, role_slot, session_kind, harness, model_id, effort_level,
                            channel_id, permission_level, external_thread_id, context_usage_pct,
                            lineage_bridge_json, switched_from_id, switched_to_id, status, updated_at_ms
                     FROM sessions
                     WHERE task_id = ?1
                     ORDER BY updated_at_ms ASC, session_id ASC",
                )
                .map_err(map_rusqlite_error)?;
            let rows = stmt
                .query_map(params![task_id], parse_session_row)
                .map_err(map_rusqlite_error)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(map_rusqlite_error)?);
            }
            Ok(out)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("list_task_sessions join: {e}")))?
    }

    async fn list_all_sessions(&self) -> Result<Vec<StoredSessionRecord>, DbError> {
        let inner = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT session_id, task_id, role_slot, session_kind, harness, model_id, effort_level,
                            channel_id, permission_level, external_thread_id, context_usage_pct,
                            lineage_bridge_json, switched_from_id, switched_to_id, status, updated_at_ms
                     FROM sessions
                     ORDER BY updated_at_ms DESC, session_id DESC",
                )
                .map_err(map_rusqlite_error)?;
            let rows = stmt
                .query_map([], parse_session_row)
                .map_err(map_rusqlite_error)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(map_rusqlite_error)?);
            }
            Ok(out)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("list_all_sessions join: {e}")))?
    }

    async fn upsert_session(&self, session: StoredSessionRecord) -> Result<bool, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::UpsertSession {
            session: Box::new(session),
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn update_session_lineage_bridge(
        &self,
        session_id: &str,
        lineage_bridge_json: &str,
        updated_at_ms: i64,
    ) -> Result<bool, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::UpdateSessionLineageBridge {
            session_id: session_id.to_owned(),
            lineage_bridge_json: lineage_bridge_json.to_owned(),
            updated_at_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn mark_session_handoff_consumed(
        &self,
        session_id: &str,
        updated_at_ms: i64,
    ) -> Result<bool, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::MarkSessionHandoffConsumed {
            session_id: session_id.to_owned(),
            updated_at_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn reset_active_session(
        &self,
        task_id: &str,
        role_slot: RoleSlot,
        updated_at_ms: i64,
    ) -> Result<usize, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::ResetActiveSession {
            task_id: task_id.to_owned(),
            role_slot,
            updated_at_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn upsert_task_asset(&self, asset: StoredTaskAssetRecord) -> Result<bool, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::UpsertTaskAsset {
            asset: Box::new(asset),
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn get_task_asset(
        &self,
        task_id: &str,
        blake3_hex: &str,
    ) -> Result<Option<StoredTaskAssetRecord>, DbError> {
        let inner = Arc::clone(&self.inner);
        let task_id = task_id.to_owned();
        let blake3_hex = blake3_hex.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT task_id, blake3_hex, kind, mime, rel_path, byte_len, width, height, state, created_at_ms
                     FROM task_assets
                     WHERE task_id = ?1 AND blake3_hex = ?2
                     LIMIT 1",
                )
                .map_err(map_rusqlite_error)?;
            match stmt.query_row(params![task_id, blake3_hex], parse_task_asset_row) {
                Ok(asset) => Ok(Some(asset)),
                Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
                Err(e) => Err(map_rusqlite_error(e)),
            }
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("get_task_asset join: {e}")))?
    }

    async fn list_task_assets(&self, task_id: &str) -> Result<Vec<TaskAssetSummary>, DbError> {
        let inner = Arc::clone(&self.inner);
        let task_id = task_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            load_task_asset_summaries_conn(&conn, &task_id)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("list_task_assets join: {e}")))?
    }

    async fn commit_design_asset_produced(
        &self,
        commit: DesignAssetCommit,
    ) -> Result<DesignAssetCommitOutcome, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::CommitDesignAssetProduced {
            req: Box::new(commit),
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn commit_adopt_asset_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: &str,
        blake3_hex: &str,
        adopt: bool,
        ts_ms: i64,
    ) -> Result<AdoptAssetCommitOutcome, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::CommitAdoptAssetIdempotent {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            task_id: task_id.to_owned(),
            blake3_hex: blake3_hex.to_owned(),
            adopt,
            ts_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn create_pending_approval(
        &self,
        approval: StoredApprovalRecord,
        project_id: Option<String>,
    ) -> Result<EventEnvelope, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::CreatePendingApproval {
            approval: Box::new(approval),
            project_id,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn hibernate_pending_approval(
        &self,
        approval_id: &str,
        updated_at_ms: i64,
    ) -> Result<Option<EventEnvelope>, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::HibernatePendingApproval {
            approval_id: approval_id.to_owned(),
            updated_at_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn get_approval(
        &self,
        approval_id: &str,
    ) -> Result<Option<StoredApprovalRecord>, DbError> {
        let inner = Arc::clone(&self.inner);
        let approval_id = approval_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT approval_id, task_id, session_id, risk_level, tool_name, input_json,
                            supports_rewrite, session_trust_prefix, hibernated, status,
                            updated_input_json, decided_by_client, created_at_ms, resolved_at_ms
                     FROM approvals
                     WHERE approval_id = ?1
                     LIMIT 1",
                )
                .map_err(map_rusqlite_error)?;
            match stmt.query_row(params![approval_id], parse_approval_row) {
                Ok(rec) => Ok(Some(rec)),
                Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
                Err(e) => Err(map_rusqlite_error(e)),
            }
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("get_approval join: {e}")))?
    }

    async fn list_pending_approvals(
        &self,
        task_id: Option<&str>,
    ) -> Result<Vec<StoredApprovalRecord>, DbError> {
        let inner = Arc::clone(&self.inner);
        let task_filter = task_id.map(str::to_owned);
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut out = Vec::new();
            if let Some(tid) = task_filter {
                let mut stmt = conn
                    .prepare_cached(
                        "SELECT approval_id, task_id, session_id, risk_level, tool_name, input_json,
                                supports_rewrite, session_trust_prefix, hibernated, status,
                                updated_input_json, decided_by_client, created_at_ms, resolved_at_ms
                         FROM approvals
                         WHERE status = 'pending' AND task_id = ?1
                         ORDER BY created_at_ms ASC, approval_id ASC",
                    )
                    .map_err(map_rusqlite_error)?;
                let rows = stmt
                    .query_map(params![tid], parse_approval_row)
                    .map_err(map_rusqlite_error)?;
                for row in rows {
                    out.push(row.map_err(map_rusqlite_error)?);
                }
            } else {
                let mut stmt = conn
                    .prepare_cached(
                        "SELECT approval_id, task_id, session_id, risk_level, tool_name, input_json,
                                supports_rewrite, session_trust_prefix, hibernated, status,
                                updated_input_json, decided_by_client, created_at_ms, resolved_at_ms
                         FROM approvals
                         WHERE status = 'pending'
                         ORDER BY created_at_ms ASC, approval_id ASC",
                    )
                    .map_err(map_rusqlite_error)?;
                let rows = stmt
                    .query_map([], parse_approval_row)
                    .map_err(map_rusqlite_error)?;
                for row in rows {
                    out.push(row.map_err(map_rusqlite_error)?);
                }
            }
            Ok(out)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("list_pending_approvals join: {e}")))?
    }

    async fn list_diff_comments(&self, task_id: &str) -> Result<Vec<DiffCommentItem>, DbError> {
        let inner = Arc::clone(&self.inner);
        let tid = task_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            load_task_diff_comments_tx(&conn, &tid)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("list_diff_comments join: {e}")))?
    }

    async fn submit_diff_comments_batch_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        project_id: Option<String>,
        task_id: String,
        comment_ids: Vec<String>,
        submitted_at_ms: i64,
    ) -> Result<(CommitOutcome, Vec<DiffCommentItem>), DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::SubmitDiffCommentsBatchIdempotent {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            project_id,
            task_id,
            comment_ids,
            submitted_at_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn upsert_turn_checkpoint(
        &self,
        record: StoredTurnCheckpointRecord,
    ) -> Result<bool, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::UpsertTurnCheckpoint {
            record: Box::new(record),
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn prune_turn_checkpoints_keep_latest(
        &self,
        task_id: &str,
        keep: usize,
    ) -> Result<Vec<u32>, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::PruneTurnCheckpointsKeepLatest {
            task_id: task_id.to_owned(),
            keep,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn list_turn_checkpoints(
        &self,
        task_id: &str,
    ) -> Result<Vec<StoredTurnCheckpointRecord>, DbError> {
        let inner = Arc::clone(&self.inner);
        let tid = task_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            load_task_checkpoints_tx(&conn, &tid)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("list_turn_checkpoints join: {e}")))?
    }

    async fn get_turn_checkpoint(
        &self,
        task_id: &str,
        turn_seq: u32,
    ) -> Result<Option<StoredTurnCheckpointRecord>, DbError> {
        let inner = Arc::clone(&self.inner);
        let tid = task_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT task_id, turn_seq, pre_tree_oid, post_tree_oid,
                            post_files_blake3_json, oversized_untracked_json,
                            user_prompt, attachments_json, created_at_ms
                     FROM turn_checkpoints
                     WHERE task_id = ?1 AND turn_seq = ?2
                     LIMIT 1",
                )
                .map_err(map_rusqlite_error)?;
            match stmt.query_row(
                params![tid, i64::from(turn_seq)],
                parse_turn_checkpoint_row,
            ) {
                Ok(rec) => Ok(Some(rec)),
                Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
                Err(e) => Err(map_rusqlite_error(e)),
            }
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("get_turn_checkpoint join: {e}")))?
    }

    async fn list_quota_snapshots(&self) -> Result<Vec<StoredQuotaSnapshotRecord>, DbError> {
        let inner = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT harness, channel_id, usage_pct, health, resets_at_ms, raw_meta_json, updated_at_ms
                     FROM quota_snapshots
                     ORDER BY harness ASC, channel_id ASC",
                )
                .map_err(map_rusqlite_error)?;
            let rows = stmt
                .query_map([], |row| {
                    let harness_s: String = row.get(0)?;
                    let usage_f64: f64 = row.get(2)?;
                    let health_s: String = row.get(3)?;
                    Ok(StoredQuotaSnapshotRecord {
                        harness: parse_harness_kind(&harness_s),
                        channel_id: row.get(1)?,
                        usage_pct: sanitize_usage_pct(usage_f64 as f32),
                        health: parse_quota_health(&health_s),
                        resets_at_ms: row.get(4)?,
                        raw_meta_json: row.get(5)?,
                        updated_at_ms: row.get(6)?,
                    })
                })
                .map_err(map_rusqlite_error)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(map_rusqlite_error)?);
            }
            Ok(out)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("list_quota_snapshots join: {e}")))?
    }

    async fn record_converged_dedup(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: &str,
        applied_at_ms: i64,
    ) -> Result<u64, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::RecordConvergedDedup {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            task_id: task_id.to_owned(),
            applied_at_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn commit_cross_harness_handoff_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        req: CrossHarnessHandoffCommit,
    ) -> Result<(CommitOutcome, Vec<EventEnvelope>), DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::CommitCrossHarnessHandoffIdempotent {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            req: Box::new(req),
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn commit_safe_switchback_update_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: String,
        session_id: Option<String>,
        lineage_bridge_json: Option<String>,
        state: Option<SafeSwitchbackState>,
        updated_at_ms: i64,
    ) -> Result<CommitOutcome, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::CommitSafeSwitchbackUpdateIdempotent {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            task_id,
            session_id,
            lineage_bridge_json,
            state,
            updated_at_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn commit_external_takeover_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        req: ExternalTakeoverCommit,
    ) -> Result<(CommitOutcome, String, Vec<EventEnvelope>), DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::CommitExternalTakeoverIdempotent {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            req: Box::new(req),
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn commit_external_session_sync_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        req: ExternalSessionSyncCommit,
    ) -> Result<CommitOutcome, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::CommitExternalSessionSyncIdempotent {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            req: Box::new(req),
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn commit_goal_control_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        req: GoalControlCommit,
    ) -> Result<(CommitOutcome, Vec<EventEnvelope>), DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::CommitGoalControlIdempotent {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            req: Box::new(req),
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn commit_goal_settlement(
        &self,
        req: GoalControlCommit,
    ) -> Result<Vec<EventEnvelope>, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::CommitGoalSettlement {
            req: Box::new(req),
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn commit_plan_submitted(
        &self,
        req: PlanSubmitCommit,
    ) -> Result<Vec<EventEnvelope>, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::CommitPlanSubmitted {
            req: Box::new(req),
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn commit_plan_decision_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        req: PlanDecisionCommit,
    ) -> Result<PlanDecisionOutcome, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::CommitPlanDecisionIdempotent {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            req: Box::new(req),
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn list_plan_causality_states(&self) -> Result<Vec<(String, String, bool)>, DbError> {
        let inner = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT task_id, status, team_template_json
                     FROM tasks
                     WHERE team_template_json IS NOT NULL",
                )
                .map_err(map_rusqlite_error)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<String>>(2)?,
                    ))
                })
                .map_err(map_rusqlite_error)?;
            let mut out = Vec::new();
            for row in rows {
                let (task_id, status_s, raw) = row.map_err(map_rusqlite_error)?;
                let task_status = parse_task_status(&status_s);
                let is_terminal = matches!(task_status, TaskStatus::Completed | TaskStatus::Cancelled);
                let orch = parse_orchestration_state(raw.as_deref());
                if let Some(active) = orch.active_plan {
                    let pending = !is_terminal
                        && active.status == PlanDecisionStatus::PendingApproval;
                    out.push((active.plan_id, task_id.clone(), pending));
                }
                for past in orch.plan_history {
                    out.push((past.plan_id, task_id.clone(), false));
                }
            }
            Ok(out)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("list_plan_causality_states join: {e}")))?
    }

    async fn get_task_mcp_status(
        &self,
        task_id: &str,
    ) -> Result<Option<CompactTaskMcpStatus>, DbError> {
        let inner = Arc::clone(&self.inner);
        let task_id = task_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT status, last_turn_seq,
                            (SELECT COUNT(*) FROM approvals a WHERE a.task_id = tasks.task_id AND a.status = 'pending'),
                            goal_contract_json, team_template_json
                     FROM tasks
                     WHERE task_id = ?1",
                )
                .map_err(map_rusqlite_error)?;
            let mut compact = match stmt.query_row(params![task_id], |row| {
                let status_s: String = row.get(0)?;
                let last_turn_i64: i64 = row.get(1)?;
                let pending_i64: i64 = row.get(2)?;
                let goal_raw: Option<String> = row.get(3)?;
                let orch_raw: Option<String> = row.get(4)?;
                let goal_state = goal_raw
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .and_then(|raw| serde_json::from_str::<GoalStateSnapshot>(raw).ok());
                let orch = parse_orchestration_state(orch_raw.as_deref());
                let subtasks_total = u32::try_from(orch.subtasks.len()).unwrap_or(u32::MAX);
                let subtasks_running = u32::try_from(
                    orch.subtasks
                        .iter()
                        .filter(|s| s.status == PlanStepStatus::Running)
                        .count(),
                )
                .unwrap_or(u32::MAX);
                let subtasks_waiting_write_lease = u32::try_from(
                    orch.subtasks
                        .iter()
                        .filter(|s| {
                            s.lease_kind == "exclusive_writer"
                                && s.status == PlanStepStatus::Dispatched
                        })
                        .count(),
                )
                .unwrap_or(u32::MAX);
                let subtasks_completed = u32::try_from(
                    orch.subtasks
                        .iter()
                        .filter(|s| s.status == PlanStepStatus::Completed)
                        .count(),
                )
                .unwrap_or(u32::MAX);
                Ok(CompactTaskMcpStatus {
                    task_id: task_id.clone(),
                    status: parse_task_status(&status_s),
                    last_turn_seq: u32::try_from(last_turn_i64).unwrap_or(0),
                    pending_approval_count: u32::try_from(pending_i64).unwrap_or(0),
                    changed_files_count: 0,
                    recent_events: Vec::new(),
                    goal_state,
                    active_plan: orch.active_plan,
                    subtasks_total,
                    subtasks_running,
                    subtasks_waiting_write_lease,
                    subtasks_completed,
                })
            }) {
                Ok(compact) => compact,
                Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(None),
                Err(e) => return Err(map_rusqlite_error(e)),
            };

            // Indexed compact scan of <= 5 recent events (`idx_event_log_task_seq`), capped at 160 chars each.
            {
                let mut ev_stmt = conn
                    .prepare_cached(
                        "SELECT event_seq, kind, searchable_text, ts_ms
                         FROM event_log
                         WHERE task_id = ?1
                         ORDER BY event_seq DESC
                         LIMIT 5",
                    )
                    .map_err(map_rusqlite_error)?;
                let rows = ev_stmt
                    .query_map(params![task_id], |row| {
                        let seq_i64: i64 = row.get(0)?;
                        let kind: String = row.get(1)?;
                        let text: Option<String> = row.get(2)?;
                        let ts_ms: i64 = row.get(3)?;
                        let summary: String = text
                            .unwrap_or_default()
                            .chars()
                            .take(160)
                            .collect();
                        Ok(CompactRecentEventSummary {
                            event_seq: u64::try_from(seq_i64).unwrap_or(0),
                            kind,
                            summary,
                            ts_ms,
                        })
                    })
                    .map_err(map_rusqlite_error)?;
                for row in rows {
                    compact.recent_events.push(row.map_err(map_rusqlite_error)?);
                }
            }

            // Compute changed file count from latest `workspace_diff_updated` snapshot, falling back to `file_edited` count.
            {
                let mut diff_stmt = conn
                    .prepare_cached(
                        "SELECT payload_rmp
                         FROM event_log
                         WHERE task_id = ?1 AND kind = 'workspace_diff_updated'
                         ORDER BY event_seq DESC
                         LIMIT 1",
                    )
                    .map_err(map_rusqlite_error)?;
                let latest_diff_count: Option<u32> = match diff_stmt
                    .query_row(params![task_id], |row| row.get::<_, Vec<u8>>(0))
                {
                    Ok(blob) => match rmp_serde::from_slice::<DomainEvent>(&blob) {
                        Ok(DomainEvent::WorkspaceDiffUpdated { changed_files }) => {
                            Some(u32::try_from(changed_files.len()).unwrap_or(u32::MAX))
                        }
                        _ => None,
                    },
                    Err(rusqlite::Error::QueryReturnedNoRows) => None,
                    Err(e) => return Err(map_rusqlite_error(e)),
                };
                if let Some(cnt) = latest_diff_count {
                    compact.changed_files_count = cnt;
                } else {
                    let mut edit_stmt = conn
                        .prepare_cached(
                            "SELECT COUNT(*)
                             FROM event_log
                             WHERE task_id = ?1 AND kind = 'file_edited'",
                        )
                        .map_err(map_rusqlite_error)?;
                    let edit_cnt: i64 = edit_stmt
                        .query_row(params![task_id], |row| row.get(0))
                        .unwrap_or(0);
                    compact.changed_files_count = u32::try_from(edit_cnt).unwrap_or(0);
                }
            }

            Ok(Some(compact))
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("get_task_mcp_status join: {e}")))?
    }

    async fn list_team_templates(&self) -> Result<Vec<TeamTemplateDto>, DbError> {
        let inner = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            load_all_team_templates_conn(&conn)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("list_team_templates join: {e}")))?
    }

    async fn get_team_template(
        &self,
        template_id: &str,
    ) -> Result<Option<TeamTemplateDto>, DbError> {
        let inner = Arc::clone(&self.inner);
        let template_id = template_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT template_id, name, bindings_json, is_builtin, updated_at_ms
                     FROM team_templates
                     WHERE template_id = ?1",
                )
                .map_err(map_rusqlite_error)?;
            match stmt.query_row(params![template_id], parse_team_template_row) {
                Ok(tpl) => Ok(Some(tpl)),
                Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
                Err(e) => Err(map_rusqlite_error(e)),
            }
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("get_team_template join: {e}")))?
    }

    async fn get_task_orchestration_state(
        &self,
        task_id: &str,
    ) -> Result<Option<StoredTaskOrchestrationState>, DbError> {
        let inner = Arc::clone(&self.inner);
        let task_id = task_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached("SELECT team_template_json FROM tasks WHERE task_id = ?1")
                .map_err(map_rusqlite_error)?;
            match stmt.query_row(params![task_id], |r| r.get::<_, Option<String>>(0)) {
                Ok(raw) => Ok(Some(parse_orchestration_state(raw.as_deref()))),
                Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
                Err(e) => Err(map_rusqlite_error(e)),
            }
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("get_task_orchestration_state join: {e}")))?
    }

    async fn upsert_team_template_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        template: TeamTemplateDto,
        now_ms: i64,
    ) -> Result<(CommitOutcome, Vec<TeamTemplateDto>), DbError> {
        if cmd_id.get_version() != Some(Version::SortRand) {
            return Err(DbError::InvalidArgument(
                "client_cmd_id must be a valid RFC 9562 UUIDv7".into(),
            ));
        }
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::UpsertTeamTemplateIdempotent {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            template: Box::new(template),
            now_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn delete_team_template_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        template_id: String,
        now_ms: i64,
    ) -> Result<DeleteTeamTemplateOutcome, DbError> {
        if cmd_id.get_version() != Some(Version::SortRand) {
            return Err(DbError::InvalidArgument(
                "client_cmd_id must be a valid RFC 9562 UUIDv7".into(),
            ));
        }
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::DeleteTeamTemplateIdempotent {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            template_id,
            now_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn commit_team_topology_update(
        &self,
        req: TeamTopologyCommit,
    ) -> Result<(TaskTeamTopologySnapshot, Vec<EventEnvelope>), DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::CommitTeamTopologyUpdate {
            req: Box::new(req),
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn commit_agents_md_proposal(
        &self,
        task_id: String,
        session_id: Option<String>,
        proposal: AgentsMdSyncProposalDto,
        now_ms: i64,
    ) -> Result<Vec<EventEnvelope>, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::CommitAgentsMdProposal {
            task_id,
            session_id,
            proposal: Box::new(proposal),
            now_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn commit_agents_md_decision_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        req: AgentsMdDecisionCommit,
    ) -> Result<AgentsMdDecisionOutcome, DbError> {
        if cmd_id.get_version() != Some(Version::SortRand) {
            return Err(DbError::InvalidArgument(
                "client_cmd_id must be a valid RFC 9562 UUIDv7".into(),
            ));
        }
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::CommitAgentsMdDecisionIdempotent {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            req: Box::new(req),
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn list_agents_md_causality_states(
        &self,
    ) -> Result<Vec<(String, String, bool)>, DbError> {
        let inner = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT task_id, team_template_json
                     FROM tasks
                     WHERE team_template_json IS NOT NULL",
                )
                .map_err(map_rusqlite_error)?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
                })
                .map_err(map_rusqlite_error)?;
            let mut states = Vec::new();
            for row in rows {
                let (task_id, raw) = row.map_err(map_rusqlite_error)?;
                let orch = parse_orchestration_state(raw.as_deref());
                for proposal in orch.agents_md_proposals {
                    let is_pending = proposal.status == PlanDecisionStatus::PendingApproval;
                    states.push((proposal.proposal_id, task_id.clone(), is_pending));
                }
            }
            Ok(states)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("list_agents_md_causality_states join: {e}")))?
    }

    async fn get_task_progress_watermark(
        &self,
        task_id: &str,
    ) -> Result<(u64, u64, Option<i64>), DbError> {
        let inner = Arc::clone(&self.inner);
        let tid = task_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let max_all: i64 = conn
                .query_row(
                    "SELECT COALESCE(MAX(event_seq), 0) FROM event_log WHERE task_id = ?1",
                    params![tid],
                    |r| r.get(0),
                )
                .map_err(map_rusqlite_error)?;
            let (max_prog, last_ts): (i64, Option<i64>) = conn
                .query_row(
                    "SELECT COALESCE(MAX(event_seq), 0), MAX(ts_ms)
                     FROM event_log
                     WHERE task_id = ?1
                       AND kind NOT IN ('supervisor_noted', 'team_topology_updated')",
                    params![tid],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .map_err(map_rusqlite_error)?;
            Ok((max_all.max(0) as u64, max_prog.max(0) as u64, last_ts))
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("get_task_progress_watermark join: {e}")))?
    }

    async fn commit_supervisor_patrol_event(
        &self,
        req: SupervisorPatrolCommit,
    ) -> Result<
        (
            SupervisorStatusSnapshot,
            TaskTeamTopologySnapshot,
            Vec<EventEnvelope>,
        ),
        DbError,
    > {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::CommitSupervisorPatrolEvent {
            req: Box::new(req),
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn commit_resolve_supervisor_escalation_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        req: ResolveSupervisorEscalationCommit,
    ) -> Result<ResolveSupervisorEscalationOutcome, DbError> {
        if cmd_id.get_version() != Some(Version::SortRand) {
            return Err(DbError::InvalidArgument(
                "client_cmd_id must be a valid RFC 9562 UUIDv7".into(),
            ));
        }
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::CommitResolveSupervisorEscalationIdempotent {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            req: Box::new(req),
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn list_escalation_causality_states(
        &self,
    ) -> Result<Vec<(String, String, bool)>, DbError> {
        let inner = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT task_id, team_template_json
                     FROM tasks
                     WHERE team_template_json IS NOT NULL",
                )
                .map_err(map_rusqlite_error)?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
                })
                .map_err(map_rusqlite_error)?;
            let mut states = Vec::new();
            for row in rows {
                let (task_id, raw) = row.map_err(map_rusqlite_error)?;
                let orch = parse_orchestration_state(raw.as_deref());
                let mut seen = std::collections::HashSet::new();
                if let Some(active) = orch.supervisor.as_ref().and_then(|s| s.active_escalation.as_ref()) {
                    seen.insert(active.escalation_id.clone());
                    states.push((
                        active.escalation_id.clone(),
                        task_id.clone(),
                        !active.acknowledged,
                    ));
                }
                for hist in orch.escalation_history {
                    if seen.insert(hist.escalation_id.clone()) {
                        states.push((hist.escalation_id, task_id.clone(), !hist.acknowledged));
                    }
                }
            }
            Ok(states)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("list_escalation_causality_states join: {e}")))?
    }

    async fn list_active_vapid_subscriptions(&self) -> Result<Vec<(String, String)>, DbError> {
        let inner = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT client_pubkey_hex, vapid_sub_json
                     FROM authorized_clients
                     WHERE revoked_at_ms IS NULL
                       AND vapid_sub_json IS NOT NULL
                       AND TRIM(vapid_sub_json) != ''",
                )
                .map_err(map_rusqlite_error)?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })
                .map_err(map_rusqlite_error)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(map_rusqlite_error)?);
            }
            Ok(out)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("list_active_vapid_subscriptions join: {e}")))?
    }

    async fn list_cron_jobs(
        &self,
        project_id: Option<&str>,
    ) -> Result<Vec<CronJobSummary>, DbError> {
        let inner = Arc::clone(&self.inner);
        let project_id = project_id.map(str::to_owned);
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            load_cron_jobs_conn(&conn, project_id.as_deref())
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("list_cron_jobs join: {e}")))?
    }

    async fn get_cron_job(&self, cron_id: &str) -> Result<Option<CronJobSummary>, DbError> {
        let inner = Arc::clone(&self.inner);
        let cron_id = cron_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            load_cron_job_by_id_conn(&conn, &cron_id)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("get_cron_job join: {e}")))?
    }

    async fn upsert_cron_job_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        job: CronJobSummary,
        ts_ms: i64,
    ) -> Result<UpsertCronJobOutcome, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::UpsertCronJobIdempotent {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            job: Box::new(job),
            ts_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn set_cron_job_enabled_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        cron_id: &str,
        enabled: bool,
        next_fire_at_ms_when_enabled: Option<i64>,
        ts_ms: i64,
    ) -> Result<SetCronEnabledOutcome, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::SetCronJobEnabledIdempotent {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            cron_id: cron_id.to_owned(),
            enabled,
            next_fire_at_ms_when_enabled,
            ts_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn delete_cron_job_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        cron_id: &str,
        ts_ms: i64,
    ) -> Result<DeleteCronJobOutcome, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::DeleteCronJobIdempotent {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            cron_id: cron_id.to_owned(),
            ts_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn record_cron_job_fired(
        &self,
        commit: RecordCronFiredCommit,
    ) -> Result<RecordCronFiredOutcome, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::RecordCronJobFired {
            req: Box::new(commit),
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn advance_cron_job_schedule(
        &self,
        cron_id: &str,
        enabled: bool,
        next_fire_at_ms: Option<i64>,
        ts_ms: i64,
    ) -> Result<Option<EventEnvelope>, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::AdvanceCronJobSchedule {
            cron_id: cron_id.to_owned(),
            enabled,
            next_fire_at_ms,
            ts_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn set_task_mute_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: &str,
        muted_until_ms: Option<i64>,
        ts_ms: i64,
    ) -> Result<SetTaskMuteOutcome, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::SetTaskMuteIdempotent {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            task_id: task_id.to_owned(),
            muted_until_ms,
            ts_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn set_task_archived_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: &str,
        archive: bool,
        ts_ms: i64,
    ) -> Result<SetTaskArchivedOutcome, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::SetTaskArchivedIdempotent {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            task_id: task_id.to_owned(),
            archive,
            ts_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn record_worktree_gc_executed_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        cleaned_task_ids: Vec<String>,
        skipped_dirty_task_ids: Vec<String>,
        freed_bytes: u64,
        ts_ms: i64,
    ) -> Result<RecordWorktreeGcOutcome, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::RecordWorktreeGcExecutedIdempotent {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            cleaned_task_ids,
            skipped_dirty_task_ids,
            freed_bytes,
            ts_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn import_v1_projects_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        entries: Vec<V1ProjectImportCommitEntry>,
        pre_skipped_count: u32,
        ts_ms: i64,
    ) -> Result<ImportV1ProjectsOutcome, DbError> {
        if cmd_id.get_version() != Some(Version::SortRand) {
            return Err(DbError::InvalidArgument(
                "client_cmd_id must be a valid RFC 9562 UUIDv7".into(),
            ));
        }
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::ImportV1ProjectsIdempotent {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            entries,
            pre_skipped_count,
            ts_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn get_cutover_signoff(&self) -> Result<Option<StoredCutoverSignOffRecord>, DbError> {
        let Some(json) = self.get_raw_host_setting("cutover_signoff").await? else {
            return Ok(None);
        };
        let record: StoredCutoverSignOffRecord = serde_json::from_str(&json)
            .map_err(|e| DbError::WriteFailed(format!("decode cutover_signoff: {e}")))?;
        Ok(Some(record))
    }

    async fn latest_event_seq(&self) -> Result<u64, DbError> {
        let inner = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let seq: i64 = conn
                .query_row("SELECT COALESCE(MAX(event_seq), 0) FROM event_log", [], |r| {
                    r.get(0)
                })
                .map_err(map_rusqlite_error)?;
            Ok(seq.max(0) as u64)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("latest_event_seq join: {e}")))?
    }

    async fn get_raw_host_setting(&self, key: &str) -> Result<Option<String>, DbError> {
        let inner = Arc::clone(&self.inner);
        let key_owned = key.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached("SELECT value_json FROM host_settings WHERE key = ?1")
                .map_err(map_rusqlite_error)?;
            let raw: rusqlite::Result<String> = stmt.query_row([key_owned], |r| r.get(0));
            match raw {
                Ok(json) => Ok(Some(json)),
                Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
                Err(e) => Err(map_rusqlite_error(e)),
            }
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("get_raw_host_setting join: {e}")))?
    }

    async fn put_raw_host_setting(
        &self,
        key: &str,
        value_json: &str,
        updated_at_ms: i64,
    ) -> Result<(), DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::PutRawHostSetting {
            key: key.to_owned(),
            value_json: value_json.to_owned(),
            updated_at_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn record_cutover_signoff_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        checklist_digest_blake3: String,
        note: Option<String>,
        ts_ms: i64,
    ) -> Result<RecordCutoverSignOffOutcome, DbError> {
        if cmd_id.get_version() != Some(Version::SortRand) {
            return Err(DbError::InvalidArgument(
                "client_cmd_id must be a valid RFC 9562 UUIDv7".into(),
            ));
        }
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::RecordCutoverSignOffIdempotent {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            checklist_digest_blake3,
            note,
            ts_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    fn sqlite_busy_count(&self) -> usize {
        self.busy_count()
    }

    async fn event_log_integrity_summary(&self) -> Result<(u64, u64), DbError> {
        let inner = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let (count_i64, max_seq_i64): (i64, i64) = conn
                .query_row(
                    "SELECT COUNT(*), COALESCE(MAX(event_seq), 0) FROM event_log",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .map_err(map_rusqlite_error)?;
            let count = u64::try_from(count_i64.max(0)).unwrap_or(0);
            let max_seq = u64::try_from(max_seq_i64.max(0)).unwrap_or(0);
            let gaps = max_seq.saturating_sub(count);
            Ok((count, gaps))
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("event_log_integrity_summary join: {e}")))?
    }

    async fn set_task_system_hidden(&self, task_id: &str, hidden: bool) -> Result<(), DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::SetTaskSystemHidden {
            task_id: task_id.to_owned(),
            hidden,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn append_learning_episode(
        &self,
        episode: LearningEpisodeDto,
    ) -> Result<(LearningEpisodeDto, EventEnvelope), DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::AppendLearningEpisode {
            episode: Box::new(episode),
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn list_learning_episodes(
        &self,
        status: Option<LearningEpisodeStatus>,
        limit: u32,
    ) -> Result<Vec<LearningEpisodeDto>, DbError> {
        let inner = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            list_learning_episodes_conn(&conn, status, limit)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("list_learning_episodes join: {e}")))?
    }

    async fn pending_episode_weight_for_task(&self, task_id: &str) -> Result<u32, DbError> {
        let inner = Arc::clone(&self.inner);
        let tid = task_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            pending_episode_weight_for_task_conn(&conn, &tid)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("pending_episode_weight join: {e}")))?
    }

    async fn upsert_learning_item_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        input: LearningItemUpsertInput,
        ts_ms: i64,
    ) -> Result<UpsertLearningItemOutcome, DbError> {
        if cmd_id.get_version() != Some(Version::SortRand) {
            return Err(DbError::InvalidArgument(
                "client_cmd_id must be a valid RFC 9562 UUIDv7".into(),
            ));
        }
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::UpsertLearningItemIdempotent {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            input: Box::new(input),
            ts_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn rollback_learning_revision_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        item_id: &str,
        target_revision_no: u32,
        reason: Option<String>,
        ts_ms: i64,
    ) -> Result<RollbackLearningRevisionOutcome, DbError> {
        if cmd_id.get_version() != Some(Version::SortRand) {
            return Err(DbError::InvalidArgument(
                "client_cmd_id must be a valid RFC 9562 UUIDv7".into(),
            ));
        }
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::RollbackLearningRevisionIdempotent {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            item_id: item_id.to_owned(),
            target_revision_no,
            reason,
            ts_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn delete_learning_item_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        item_id: &str,
        ts_ms: i64,
    ) -> Result<DeleteLearningItemOutcome, DbError> {
        if cmd_id.get_version() != Some(Version::SortRand) {
            return Err(DbError::InvalidArgument(
                "client_cmd_id must be a valid RFC 9562 UUIDv7".into(),
            ));
        }
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::DeleteLearningItemIdempotent {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            item_id: item_id.to_owned(),
            ts_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn sync_global_memory_bundle_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        items: Vec<LearningItemDto>,
        ts_ms: i64,
    ) -> Result<SyncGlobalMemoryBundleOutcome, DbError> {
        if cmd_id.get_version() != Some(Version::SortRand) {
            return Err(DbError::InvalidArgument(
                "client_cmd_id must be a valid RFC 9562 UUIDv7".into(),
            ));
        }
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::SyncGlobalMemoryBundleIdempotent {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            items,
            ts_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn list_learning_items(
        &self,
        scope: Option<LearningScope>,
        project_id: Option<&str>,
    ) -> Result<Vec<LearningItemDto>, DbError> {
        let inner = Arc::clone(&self.inner);
        let pid = project_id.map(str::to_owned);
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            list_learning_items_conn(&conn, scope, pid.as_deref())
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("list_learning_items join: {e}")))?
    }

    async fn list_learning_revisions(
        &self,
        item_id: &str,
    ) -> Result<Vec<LearningRevisionDto>, DbError> {
        let inner = Arc::clone(&self.inner);
        let id = item_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            list_learning_revisions_conn(&conn, &id)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("list_learning_revisions join: {e}")))?
    }

    async fn record_session_learning_attribution(
        &self,
        attribution: SessionLearningAttributionDto,
    ) -> Result<Option<LearningItemDto>, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::RecordSessionLearningAttribution {
            attribution,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn record_harness_routing_outcome(
        &self,
        domain_key: &str,
        harness: HarnessKind,
        model_id: &str,
        rescue_win: bool,
        golden_oneshot: bool,
        failure: bool,
        ts_ms: i64,
    ) -> Result<HarnessRoutingPriorDto, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::RecordHarnessRoutingOutcome {
            domain_key: domain_key.to_owned(),
            harness,
            model_id: model_id.to_owned(),
            rescue_win,
            golden_oneshot,
            failure,
            ts_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn list_harness_routing_priors(
        &self,
        domain_key: Option<&str>,
    ) -> Result<Vec<HarnessRoutingPriorDto>, DbError> {
        let inner = Arc::clone(&self.inner);
        let dk = domain_key.map(str::to_owned);
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            list_harness_routing_priors_conn(&conn, dk.as_deref())
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("list_harness_routing_priors join: {e}")))?
    }

    async fn get_self_evolution_config(&self) -> Result<SelfEvolutionConfigDto, DbError> {
        let inner = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            get_self_evolution_config_conn(&conn)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("get_self_evolution_config join: {e}")))?
    }

    async fn put_self_evolution_config(
        &self,
        config: SelfEvolutionConfigDto,
    ) -> Result<(), DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::PutSelfEvolutionConfig {
            config: Box::new(config),
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn update_self_evolution_config_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        config: SelfEvolutionConfigDto,
        ts_ms: i64,
    ) -> Result<UpdateSelfEvolutionConfigOutcome, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::UpdateSelfEvolutionConfigIdempotent {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            config: Box::new(config),
            ts_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn mark_learning_episodes_status(
        &self,
        episode_ids: Vec<String>,
        next_status: LearningEpisodeStatus,
    ) -> Result<u32, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::MarkLearningEpisodesStatus {
            episode_ids,
            next_status,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn replace_project_feature_tree_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        project_id: &str,
        nodes: Vec<ProjectFeatureNodeDto>,
        ts_ms: i64,
    ) -> Result<ReplaceFeatureTreeOutcome, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::ReplaceProjectFeatureTreeIdempotent {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            project_id: project_id.to_owned(),
            nodes,
            ts_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn list_project_feature_nodes(
        &self,
        project_id: &str,
    ) -> Result<Vec<ProjectFeatureNodeDto>, DbError> {
        let inner = Arc::clone(&self.inner);
        let pid = project_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            list_project_feature_nodes_conn(&conn, &pid)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("list_project_feature_nodes join: {e}")))?
    }

    async fn update_feature_node_schedule_outcome(
        &self,
        update: FeatureNodeScheduleOutcomeUpdate,
    ) -> Result<(), DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::UpdateFeatureNodeScheduleOutcome {
            update: Box::new(update),
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn get_project_optimization_config(
        &self,
        project_id: &str,
    ) -> Result<ProjectOptimizationConfigDto, DbError> {
        let inner = Arc::clone(&self.inner);
        let pid = project_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            get_project_optimization_config_conn(&conn, &pid)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("get_project_optimization_config join: {e}")))?
    }

    async fn update_project_optimization_config_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        config: ProjectOptimizationConfigDto,
        ts_ms: i64,
    ) -> Result<UpdateOptimizationConfigOutcome, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::UpdateProjectOptimizationConfigIdempotent {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            config: Box::new(config),
            ts_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn upsert_optimization_finding_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        finding: OptimizationFindingDto,
        ts_ms: i64,
    ) -> Result<UpsertOptimizationFindingOutcome, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::UpsertOptimizationFindingIdempotent {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            finding: Box::new(finding),
            ts_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn list_optimization_findings(
        &self,
        project_id: &str,
        status: Option<OptimizationFindingStatus>,
        node_key: Option<&str>,
    ) -> Result<Vec<OptimizationFindingDto>, DbError> {
        let inner = Arc::clone(&self.inner);
        let pid = project_id.to_owned();
        let nk = node_key.map(str::to_owned);
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            list_optimization_findings_conn(&conn, &pid, status, nk.as_deref())
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("list_optimization_findings join: {e}")))?
    }

    async fn claim_findings_for_node(
        &self,
        project_id: &str,
        node_key: &str,
        run_id: &str,
        limit: usize,
        ts_ms: i64,
    ) -> Result<Vec<OptimizationFindingDto>, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::ClaimFindingsForNode {
            project_id: project_id.to_owned(),
            node_key: node_key.to_owned(),
            run_id: run_id.to_owned(),
            limit,
            ts_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn settle_claimed_findings_for_run(
        &self,
        run_id: &str,
        touched_paths: Vec<String>,
        failed_increment_attempt: bool,
        ts_ms: i64,
    ) -> Result<SettleFindingsOutcome, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::SettleClaimedFindingsForRun {
            run_id: run_id.to_owned(),
            touched_paths,
            failed_increment_attempt,
            ts_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn upsert_optimization_run(
        &self,
        run: StoredOptimizationRunRecord,
    ) -> Result<(), DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::UpsertOptimizationRun {
            run: Box::new(run),
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn commit_optimization_run_event_idempotent(
        &self,
        cmd_id: Option<Uuid>,
        client_pubkey: &str,
        run: StoredOptimizationRunRecord,
        dto: cc_protocol::OptimizationRunDto,
        expected_prior_dispositions: Option<Vec<cc_protocol::OptimizationRunDisposition>>,
        ts_ms: i64,
    ) -> Result<CommitOptimizationRunOutcome, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::CommitOptimizationRunEventIdempotent {
            cmd_id,
            client_pubkey: client_pubkey.to_owned(),
            run: Box::new(run),
            dto: Box::new(dto),
            expected_prior_dispositions,
            ts_ms,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn backfill_optimization_run_diff_snapshot(
        &self,
        run_id: &str,
        diff_snapshot: String,
    ) -> Result<bool, DbError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_writer(WriterCommand::BackfillOptimizationRunDiffSnapshot {
            run_id: run_id.to_owned(),
            diff_snapshot,
            reply: reply_tx,
        })
        .await?;
        reply_rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn get_optimization_run(
        &self,
        run_id: &str,
    ) -> Result<Option<StoredOptimizationRunRecord>, DbError> {
        let inner = Arc::clone(&self.inner);
        let rid = run_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            get_optimization_run_conn(&conn, &rid)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("get_optimization_run join: {e}")))?
    }

    async fn list_optimization_runs(
        &self,
        project_id: &str,
        limit: usize,
    ) -> Result<Vec<StoredOptimizationRunRecord>, DbError> {
        let inner = Arc::clone(&self.inner);
        let pid = project_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            list_optimization_runs_conn(&conn, &pid, limit)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("list_optimization_runs join: {e}")))?
    }
}

fn parse_turn_checkpoint_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<StoredTurnCheckpointRecord> {
    let seq_i64: i64 = row.get(1)?;
    let blake3_json: String = row.get(4)?;
    let oversized_json: String = row.get(5)?;
    let attachments_json: String = row.get(7)?;
    let post_files_blake3: BTreeMap<String, String> =
        serde_json::from_str(&blake3_json).unwrap_or_default();
    let oversized_untracked: Vec<String> =
        serde_json::from_str(&oversized_json).unwrap_or_default();
    let (mentions, asset_hashes): (Vec<ContextMention>, Vec<String>) =
        serde_json::from_str::<(Vec<ContextMention>, Vec<String>)>(&attachments_json)
            .unwrap_or_else(|_| {
                let hashes: Vec<String> =
                    serde_json::from_str(&attachments_json).unwrap_or_default();
                (Vec::new(), hashes)
            });
    Ok(StoredTurnCheckpointRecord {
        task_id: row.get(0)?,
        turn_seq: u32::try_from(seq_i64).unwrap_or(0),
        pre_tree_oid: row.get(2)?,
        post_tree_oid: row.get(3)?,
        post_files_blake3,
        oversized_untracked,
        user_prompt: row.get(6)?,
        mentions,
        asset_hashes,
        created_at_ms: row.get(8)?,
    })
}

fn load_task_checkpoints_tx(
    conn: &Connection,
    task_id: &str,
) -> Result<Vec<StoredTurnCheckpointRecord>, DbError> {
    let mut stmt = conn
        .prepare_cached(
            "SELECT task_id, turn_seq, pre_tree_oid, post_tree_oid,
                    post_files_blake3_json, oversized_untracked_json,
                    user_prompt, attachments_json, created_at_ms
             FROM turn_checkpoints
             WHERE task_id = ?1
             ORDER BY turn_seq ASC",
        )
        .map_err(map_rusqlite_error)?;
    let rows = stmt
        .query_map(params![task_id], parse_turn_checkpoint_row)
        .map_err(map_rusqlite_error)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(map_rusqlite_error)?);
    }
    Ok(out)
}

fn load_task_checkpoint_summaries_tx(
    conn: &Connection,
    task_id: &str,
) -> Result<Vec<TurnCheckpointSummary>, DbError> {
    let records = load_task_checkpoints_tx(conn, task_id)?;
    Ok(records
        .into_iter()
        .map(|rec| TurnCheckpointSummary {
            turn_seq: rec.turn_seq,
            available: !rec.pre_tree_oid.is_empty(),
            oversized_skipped_count: rec.oversized_untracked.len() as u32,
            created_at_ms: rec.created_at_ms,
        })
        .collect())
}

fn diff_side_str(side: DiffSide) -> &'static str {
    match side {
        DiffSide::Old => "old",
        DiffSide::New => "new",
    }
}

fn parse_diff_side(raw: &str) -> DiffSide {
    match raw {
        "old" => DiffSide::Old,
        _ => DiffSide::New,
    }
}

fn parse_diff_comment_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<DiffCommentItem> {
    let line_no_i64: i64 = row.get(3)?;
    let side_s: String = row.get(4)?;
    Ok(DiffCommentItem {
        comment_id: row.get(0)?,
        task_id: row.get(1)?,
        rel_path: row.get(2)?,
        line_no: u32::try_from(line_no_i64).unwrap_or(1),
        side: parse_diff_side(&side_s),
        body: row.get(5)?,
        status: row.get(6)?,
        created_at_ms: row.get(7)?,
    })
}

fn load_task_diff_comments_tx(
    conn: &Connection,
    task_id: &str,
) -> Result<Vec<DiffCommentItem>, DbError> {
    let mut stmt = conn
        .prepare_cached(
            "SELECT comment_id, task_id, rel_path, line_no, side, body, status, created_at_ms
             FROM diff_comments
             WHERE task_id = ?1
             ORDER BY created_at_ms ASC, comment_id ASC",
        )
        .map_err(map_rusqlite_error)?;
    let rows = stmt
        .query_map(params![task_id], parse_diff_comment_row)
        .map_err(map_rusqlite_error)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(map_rusqlite_error)?);
    }
    Ok(out)
}

fn parse_approval_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredApprovalRecord> {
    let risk_s: String = row.get(3)?;
    let supports_rewrite_i64: i64 = row.get(6)?;
    let hibernated_i64: i64 = row.get(8)?;
    Ok(StoredApprovalRecord {
        approval_id: row.get(0)?,
        task_id: row.get(1)?,
        session_id: row.get(2)?,
        risk_level: parse_risk_level(&risk_s),
        tool_name: row.get(4)?,
        input_json: row.get(5)?,
        supports_rewrite: supports_rewrite_i64 != 0,
        session_trust_prefix: row.get(7)?,
        hibernated: hibernated_i64 != 0,
        status: row.get(9)?,
        updated_input_json: row.get(10)?,
        decided_by_client: row.get(11)?,
        created_at_ms: row.get(12)?,
        resolved_at_ms: row.get(13)?,
    })
}

fn parse_task_asset_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredTaskAssetRecord> {
    let byte_len_i64: i64 = row.get(5)?;
    let width_opt: Option<i64> = row.get(6)?;
    let height_opt: Option<i64> = row.get(7)?;
    let state_s: String = row.get(8)?;
    Ok(StoredTaskAssetRecord {
        task_id: row.get(0)?,
        blake3_hex: row.get(1)?,
        kind: row.get(2)?,
        mime: row.get(3)?,
        rel_path: row.get(4)?,
        byte_len: byte_len_i64.max(0) as u64,
        width: width_opt.map(|v| v.max(0) as u32),
        height: height_opt.map(|v| v.max(0) as u32),
        state: parse_asset_state(&state_s),
        created_at_ms: row.get(9)?,
    })
}

fn parse_session_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredSessionRecord> {
    let role_s: String = row.get(2)?;
    let harness_s: String = row.get(4)?;
    let model_id: String = row.get(5)?;
    let effort_s: String = row.get(6)?;
    let perm_s: String = row.get(8)?;
    let usage_f64: f64 = row.get(10)?;
    Ok(StoredSessionRecord {
        session_id: row.get(0)?,
        task_id: row.get(1)?,
        role_slot: parse_role_slot(&role_s),
        session_kind: row.get(3)?,
        triple: ExecutorTriple {
            harness: parse_harness_kind(&harness_s),
            model_id,
            effort: parse_effort_level(&effort_s),
        },
        channel_id: row.get(7)?,
        permission_level: parse_permission_level(&perm_s),
        external_thread_id: row.get(9)?,
        context_usage_pct: usage_f64 as f32,
        lineage_bridge_json: row.get(11)?,
        switched_from_id: row.get(12)?,
        switched_to_id: row.get(13)?,
        status: row.get(14)?,
        updated_at_ms: row.get(15)?,
    })
}

fn parse_safe_switchback_from_lineage(raw: &str) -> Option<SafeSwitchbackState> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "{}" {
        return None;
    }
    let val = serde_json::from_str::<serde_json::Value>(trimmed).ok()?;
    let sb = val.get("safeSwitchback")?;
    if sb.is_null() {
        return None;
    }
    serde_json::from_value::<SafeSwitchbackState>(sb.clone()).ok()
}

pub fn parse_external_takeover_meta_from_lineage(raw: &str) -> Option<StoredExternalTakeoverMeta> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "{}" {
        return None;
    }
    let val = serde_json::from_str::<serde_json::Value>(trimmed).ok()?;
    let ext = val.get("externalTakeover")?.as_object()?;
    let external_id = ext.get("externalId")?.as_str()?.trim().to_owned();
    if external_id.is_empty() {
        return None;
    }
    let harness_str = ext.get("harness")?.as_str()?;
    let harness = parse_harness_kind(harness_str);
    let released = ext
        .get("released")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let resume_command = ext
        .get("resumeCommand")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_owned();
    let synced_cursor_bytes = ext
        .get("syncedCursorBytes")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let log_path = ext
        .get("logPath")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    Some(StoredExternalTakeoverMeta {
        external_id,
        harness,
        released,
        resume_command,
        synced_cursor_bytes,
        log_path,
    })
}

fn patch_lineage_json_field(
    existing_json: &str,
    field: &str,
    value: Option<serde_json::Value>,
) -> String {
    let mut map = match serde_json::from_str::<serde_json::Value>(existing_json.trim()) {
        Ok(serde_json::Value::Object(obj)) => obj,
        _ => serde_json::Map::new(),
    };
    match value {
        Some(v) => {
            map.insert(field.to_owned(), v);
        }
        None => {
            map.remove(field);
        }
    }
    serde_json::to_string(&serde_json::Value::Object(map)).unwrap_or_else(|_| "{}".to_owned())
}

fn parse_task_row(host_id: &str, row: &rusqlite::Row<'_>) -> rusqlite::Result<TaskDetail> {
    let work_mode_s: String = row.get(3)?;
    let status_s: String = row.get(7)?;
    let last_turn_i64: i64 = row.get(8)?;
    let perm_s: String = row.get(9)?;
    let triple_json: String = row.get(10)?;
    let disposal_s: String = row.get(11)?;
    let trust_rules_json: String = row.get(12)?;
    let pending_count_i64: i64 = row.get(13)?;
    let default_triple: ExecutorTriple =
        serde_json::from_str(&triple_json).unwrap_or(ExecutorTriple {
            harness: HarnessKind::Claude,
            model_id: "claude-sonnet-4-6".to_owned(),
            effort: EffortLevel::High,
        });
    let session_trust_rules: Vec<SessionTrustRule> =
        serde_json::from_str(&trust_rules_json).unwrap_or_default();
    let active_channel_id: Option<String> = row.get(16)?;
    let channel_id = active_channel_id
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .or_else(|| Some("default".to_owned()));
    let active_lineage_json: Option<String> = row.get(17)?;
    let safe_switchback = active_lineage_json
        .as_deref()
        .and_then(parse_safe_switchback_from_lineage)
        .map(Box::new);
    let external_takeover = active_lineage_json
        .as_deref()
        .and_then(parse_external_takeover_meta_from_lineage)
        .map(|m| Box::new(m.to_public_info()));
    let goal_contract_json: Option<String> = row.get(18)?;
    let goal_state = goal_contract_json
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|raw| serde_json::from_str::<GoalStateSnapshot>(raw).ok())
        .map(Box::new);
    let team_template_json: Option<String> = row.get(19)?;
    let muted_until_ms: Option<i64> = row.get(20)?;
    let archived_at_ms: Option<i64> = row.get(21)?;
    let orch = parse_orchestration_state(team_template_json.as_deref());
    let active_plan = orch.active_plan.clone().map(Box::new);
    let team_topology = orch.to_topology_snapshot().map(Box::new);
    Ok(TaskDetail {
        host_id: host_id.to_owned(),
        task_id: row.get(0)?,
        project_id: row.get(1)?,
        title: row.get(2)?,
        work_mode: parse_work_mode(&work_mode_s),
        branch_name: row.get(4)?,
        base_branch: row.get(5)?,
        worktree_path: row.get(6)?,
        status: parse_task_status(&status_s),
        last_turn_seq: u32::try_from(last_turn_i64).unwrap_or(0),
        permission_level: parse_permission_level(&perm_s),
        default_triple,
        channel_id,
        disposal_policy: parse_disposal_policy(&disposal_s),
        pending_approval_count: u32::try_from(pending_count_i64).unwrap_or(0),
        session_trust_rules,
        checkpoints: None,
        safe_switchback,
        external_takeover,
        goal_state,
        active_plan,
        team_topology,
        muted_until_ms,
        archived_at_ms,
        created_at_ms: row.get(14)?,
        updated_at_ms: row.get(15)?,
    })
}

fn parse_project_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectSummary> {
    let safe_json: String = row.get(5)?;
    let safe_commands: Vec<String> = serde_json::from_str(&safe_json).unwrap_or_default();
    let max_conc_i64: i64 = row.get(7)?;
    let fallback_json: String = row.get(8)?;
    let fallback_chain: Vec<ExecutorTriple> =
        serde_json::from_str(&fallback_json).unwrap_or_default();
    Ok(ProjectSummary {
        project_id: row.get(0)?,
        name: row.get(1)?,
        repo_path: row.get(2)?,
        github_repo: row.get(3)?,
        default_branch: row.get(4)?,
        safe_commands,
        deploy_command: row.get(6)?,
        max_concurrent: u32::try_from(max_conc_i64).unwrap_or(3).clamp(1, 16),
        fallback_chain,
        created_at_ms: row.get(9)?,
    })
}

fn parse_host_search_hit(
    host_id: &str,
    query: &str,
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<SearchHit> {
    let seq: i64 = row.get(0)?;
    let text: String = row.get::<_, Option<String>>(5)?.unwrap_or_default();
    Ok(SearchHit {
        host_id: host_id.to_owned(),
        event_seq: seq.max(0) as u64,
        project_id: row.get(1)?,
        task_id: row.get(2)?,
        kind: row.get(3)?,
        ts_ms: row.get(4)?,
        snippet: build_matched_snippet(&text, query, 140),
        task_title: None,
        host_alias: None,
    })
}

fn enrich_host_search_hits(conn: &Connection, hits: &mut [SearchHit]) -> Result<(), DbError> {
    if hits.is_empty() {
        return Ok(());
    }
    let mut task_stmt = conn
        .prepare_cached("SELECT title FROM tasks WHERE task_id = ?1")
        .map_err(map_rusqlite_error)?;
    let mut title_cache: BTreeMap<String, Option<String>> = BTreeMap::new();
    for hit in hits.iter_mut() {
        let Some(ref task_id) = hit.task_id else {
            continue;
        };
        if let Some(cached) = title_cache.get(task_id) {
            hit.task_title = cached.clone();
            continue;
        }
        let fetched = match task_stmt.query_row(params![task_id], |r| r.get::<_, String>(0)) {
            Ok(title) => Some(title),
            Err(rusqlite::Error::QueryReturnedNoRows) => None,
            Err(e) => return Err(map_rusqlite_error(e)),
        };
        title_cache.insert(task_id.clone(), fetched.clone());
        hit.task_title = fetched;
    }
    Ok(())
}

fn open_writer_connection(location: &DbLocation) -> Result<Connection, DbError> {
    let conn = match location {
        DbLocation::File(path) => {
            if let Some(parent) = path.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent)
                    .map_err(|e| DbError::WriteFailed(format!("create db dir: {e}")))?;
            }
            Connection::open(path).map_err(map_rusqlite_error)?
        }
        DbLocation::SharedMemoryUri(uri) => Connection::open_with_flags(
            uri,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_URI,
        )
        .map_err(map_rusqlite_error)?,
    };
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;
         PRAGMA temp_store = MEMORY;
         PRAGMA cache_size = -32000;",
    )
    .map_err(map_rusqlite_error)?;
    Ok(conn)
}

fn open_reader_connection(location: &DbLocation) -> Result<Connection, DbError> {
    let conn = match location {
        DbLocation::File(path) => Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(map_rusqlite_error)?,
        DbLocation::SharedMemoryUri(uri) => Connection::open_with_flags(
            uri,
            OpenFlags::SQLITE_OPEN_READ_ONLY
                | OpenFlags::SQLITE_OPEN_URI
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(map_rusqlite_error)?,
    };
    conn.execute_batch(
        "PRAGMA busy_timeout = 5000;
         PRAGMA temp_store = MEMORY;
         PRAGMA cache_size = -16000;",
    )
    .map_err(map_rusqlite_error)?;
    Ok(conn)
}

fn run_host_migration(conn: &mut Connection, host_id: &str) -> Result<(), DbError> {
    let version: i32 = conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(map_rusqlite_error)?;
    if version > SUPPORTED_USER_VERSION {
        return Err(DbError::MigrationFailed {
            current: version,
            supported: SUPPORTED_USER_VERSION,
        });
    }
    conn.execute_batch(HOST_SCHEMA_SQL)
        .map_err(map_rusqlite_error)?;
    ensure_tasks_system_hidden_column(conn)?;
    conn.execute(
        "INSERT OR IGNORE INTO host_meta(host_id, alias, os_kind, managed_clone_root, last_event_seq, updated_at_ms)
         VALUES (?1, ?2, ?3, ?4, 0, 0)",
        params![host_id, host_id, std::env::consts::OS, "~/.cc-agent-rs/repos"],
    )
    .map_err(map_rusqlite_error)?;
    for builtin in builtin_team_templates() {
        let bindings_json = serde_json::to_string(&builtin.bindings)
            .map_err(|e| DbError::WriteFailed(format!("serialize builtin team template: {e}")))?;
        conn.execute(
            "INSERT OR IGNORE INTO team_templates(template_id, name, bindings_json, is_builtin, updated_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                builtin.template_id,
                builtin.name,
                bindings_json,
                if builtin.is_builtin { 1i64 } else { 0i64 },
                builtin.updated_at_ms
            ],
        )
        .map_err(map_rusqlite_error)?;
    }
    if version < SUPPORTED_USER_VERSION {
        conn.pragma_update(None, "user_version", SUPPORTED_USER_VERSION)
            .map_err(map_rusqlite_error)?;
    }
    Ok(())
}

fn run_writer_actor(
    mut conn: Connection,
    host_id: String,
    mut rx: mpsc::Receiver<WriterCommand>,
    busy_count: Arc<AtomicUsize>,
    fts_notify: Arc<(Mutex<bool>, Condvar)>,
    shared_mem_lock: Option<Arc<std::sync::RwLock<()>>>,
) {
    let mut batch: Vec<WriterCommand> = Vec::with_capacity(WRITER_MAX_BATCH);

    while let Some(first) = rx.blocking_recv() {
        batch.clear();
        batch.push(first);
        while batch.len() < WRITER_MAX_BATCH {
            match rx.try_recv() {
                Ok(next) => batch.push(next),
                Err(_) => break,
            }
        }

        // Execute live write micro-batches BEFORE background FTS indexing chunks so live writes stay < 1 ms.
        let mut live_writes = Vec::new();
        let mut fts_ops = Vec::new();
        for cmd in batch.drain(..) {
            match cmd {
                WriterCommand::IndexFtsBatch { .. } | WriterCommand::FlushAllFts { .. } => {
                    fts_ops.push(cmd);
                }
                other => live_writes.push(other),
            }
        }

        if !live_writes.is_empty() {
            let had_events = {
                let _shared_write = shared_mem_lock
                    .as_ref()
                    .map(|rw| rw.write().unwrap_or_else(|e| e.into_inner()));
                execute_live_write_batch(&mut conn, &host_id, live_writes, &busy_count)
            };
            if had_events {
                let (lock, cvar) = &*fts_notify;
                let mut pending = lock.lock().unwrap_or_else(|e| e.into_inner());
                *pending = true;
                cvar.notify_one();
            }
        }

        for fts_cmd in fts_ops {
            match fts_cmd {
                WriterCommand::IndexFtsBatch { max_rows, reply } => {
                    let res = {
                        let _shared_write = shared_mem_lock
                            .as_ref()
                            .map(|rw| rw.write().unwrap_or_else(|e| e.into_inner()));
                        index_fts_batch(&mut conn, max_rows, &busy_count)
                    };
                    if let Some(ch) = reply {
                        let _ = ch.send(res);
                    }
                }
                WriterCommand::FlushAllFts { reply } => {
                    let mut total = 0u64;
                    let mut err = None;
                    loop {
                        let chunk = {
                            let _shared_write = shared_mem_lock
                                .as_ref()
                                .map(|rw| rw.write().unwrap_or_else(|e| e.into_inner()));
                            index_fts_batch(&mut conn, FTS_FLUSH_BATCH_SIZE, &busy_count)
                        };
                        match chunk {
                            Ok(0) => break,
                            Ok(n) => total += n,
                            Err(e) => {
                                err = Some(e);
                                break;
                            }
                        }
                    }
                    let _ = reply.send(match err {
                        Some(e) => Err(e),
                        None => Ok(total),
                    });
                }
                _ => {}
            }
        }
    }
}

fn execute_live_write_batch(
    conn: &mut Connection,
    host_id: &str,
    cmds: Vec<WriterCommand>,
    busy_count: &AtomicUsize,
) -> bool {
    let mut tx = match conn.transaction_with_behavior(TransactionBehavior::Immediate) {
        Ok(tx) => tx,
        Err(e) => {
            record_if_busy(&e, busy_count);
            let mapped = map_rusqlite_error(e);
            for cmd in cmds {
                fail_writer_cmd(cmd, mapped.clone());
            }
            return false;
        }
    };

    let mut pending_replies: Vec<PendingReply> = Vec::with_capacity(cmds.len());
    let mut appended_any = false;

    for cmd in cmds {
        match cmd {
            WriterCommand::CommitIdempotent {
                cmd_id,
                client_pubkey,
                mutation,
                reply,
            } => {
                let result = execute_single_idempotent_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    *mutation,
                );
                if matches!(result, Ok(CommitOutcome::Applied { .. })) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::CommitIdempotent { reply, result });
            }
            WriterCommand::AppendSystemEvents { events, reply } => {
                let result = append_system_events_tx(&mut tx, host_id, events);
                if result.as_ref().is_ok_and(|v| !v.is_empty()) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::AppendSystemEvents { reply, result });
            }
            WriterCommand::UpsertSession { session, reply } => {
                let result = upsert_session_tx(&mut tx, &session);
                pending_replies.push(PendingReply::UpsertSession { reply, result });
            }
            WriterCommand::UpdateSessionLineageBridge {
                session_id,
                lineage_bridge_json,
                updated_at_ms,
                reply,
            } => {
                let result = update_session_lineage_bridge_tx(
                    &mut tx,
                    &session_id,
                    &lineage_bridge_json,
                    updated_at_ms,
                );
                pending_replies
                    .push(PendingReply::UpdateSessionLineageBridge { reply, result });
            }
            WriterCommand::MarkSessionHandoffConsumed {
                session_id,
                updated_at_ms,
                reply,
            } => {
                let result = mark_session_handoff_consumed_tx(&mut tx, &session_id, updated_at_ms);
                pending_replies.push(PendingReply::MarkSessionHandoffConsumed { reply, result });
            }
            WriterCommand::ResetActiveSession {
                task_id,
                role_slot,
                updated_at_ms,
                reply,
            } => {
                let result = reset_active_session_tx(&mut tx, &task_id, &role_slot, updated_at_ms);
                pending_replies.push(PendingReply::ResetActiveSession { reply, result });
            }
            WriterCommand::UpsertTaskAsset { asset, reply } => {
                let result = upsert_task_asset_tx(&mut tx, &asset);
                pending_replies.push(PendingReply::UpsertTaskAsset { reply, result });
            }
            WriterCommand::CreatePendingApproval {
                approval,
                project_id,
                reply,
            } => {
                let result = create_pending_approval_tx(&mut tx, host_id, &approval, project_id);
                if result.is_ok() {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::CreatePendingApproval { reply, result });
            }
            WriterCommand::HibernatePendingApproval {
                approval_id,
                updated_at_ms,
                reply,
            } => {
                let result =
                    hibernate_pending_approval_tx(&mut tx, host_id, &approval_id, updated_at_ms);
                if result.as_ref().is_ok_and(Option::is_some) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::HibernatePendingApproval { reply, result });
            }
            WriterCommand::SubmitDiffCommentsBatchIdempotent {
                cmd_id,
                client_pubkey,
                project_id,
                task_id,
                comment_ids,
                submitted_at_ms,
                reply,
            } => {
                let result = execute_submit_diff_comments_batch_idempotent_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    project_id,
                    task_id,
                    comment_ids,
                    submitted_at_ms,
                );
                if matches!(result, Ok((CommitOutcome::Applied { .. }, _))) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::SubmitDiffCommentsBatchIdempotent {
                    reply,
                    result,
                });
            }
            WriterCommand::UpsertTurnCheckpoint { record, reply } => {
                let result = upsert_turn_checkpoint_tx(&mut tx, &record);
                pending_replies.push(PendingReply::UpsertTurnCheckpoint { reply, result });
            }
            WriterCommand::PruneTurnCheckpointsKeepLatest {
                task_id,
                keep,
                reply,
            } => {
                let result = prune_turn_checkpoints_keep_latest_tx(&mut tx, &task_id, keep);
                pending_replies
                    .push(PendingReply::PruneTurnCheckpointsKeepLatest { reply, result });
            }
            WriterCommand::RecordConvergedDedup {
                cmd_id,
                client_pubkey,
                task_id,
                applied_at_ms,
                reply,
            } => {
                let result = record_converged_dedup_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    &task_id,
                    applied_at_ms,
                );
                pending_replies.push(PendingReply::RecordConvergedDedup { reply, result });
            }
            WriterCommand::CommitCrossHarnessHandoffIdempotent {
                cmd_id,
                client_pubkey,
                req,
                reply,
            } => {
                let result = execute_cross_harness_handoff_idempotent_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    *req,
                );
                if matches!(result, Ok((CommitOutcome::Applied { .. }, _))) {
                    appended_any = true;
                }
                pending_replies
                    .push(PendingReply::CommitCrossHarnessHandoffIdempotent { reply, result });
            }
            WriterCommand::CommitSafeSwitchbackUpdateIdempotent {
                cmd_id,
                client_pubkey,
                task_id,
                session_id,
                lineage_bridge_json,
                state,
                updated_at_ms,
                reply,
            } => {
                let result = execute_safe_switchback_update_idempotent_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    task_id,
                    session_id,
                    lineage_bridge_json,
                    state,
                    updated_at_ms,
                );
                if matches!(result, Ok(CommitOutcome::Applied { .. })) {
                    appended_any = true;
                }
                pending_replies
                    .push(PendingReply::CommitSafeSwitchbackUpdateIdempotent { reply, result });
            }
            WriterCommand::CommitExternalTakeoverIdempotent {
                cmd_id,
                client_pubkey,
                req,
                reply,
            } => {
                let result = execute_external_takeover_idempotent_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    *req,
                );
                if matches!(result, Ok((CommitOutcome::Applied { .. }, _, _))) {
                    appended_any = true;
                }
                pending_replies
                    .push(PendingReply::CommitExternalTakeoverIdempotent { reply, result });
            }
            WriterCommand::CommitExternalSessionSyncIdempotent {
                cmd_id,
                client_pubkey,
                req,
                reply,
            } => {
                let result = execute_external_session_sync_idempotent_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    *req,
                );
                if matches!(result, Ok(CommitOutcome::Applied { .. })) {
                    appended_any = true;
                }
                pending_replies
                    .push(PendingReply::CommitExternalSessionSyncIdempotent { reply, result });
            }
            WriterCommand::CommitGoalControlIdempotent {
                cmd_id,
                client_pubkey,
                req,
                reply,
            } => {
                let result = execute_goal_control_idempotent_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    *req,
                );
                if matches!(result, Ok((CommitOutcome::Applied { .. }, _))) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::CommitGoalControlIdempotent { reply, result });
            }
            WriterCommand::CommitGoalSettlement { req, reply } => {
                let result = execute_goal_settlement_tx(&mut tx, host_id, *req);
                if matches!(result, Ok(ref envs) if !envs.is_empty()) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::CommitGoalSettlement { reply, result });
            }
            WriterCommand::CommitPlanSubmitted { req, reply } => {
                let result = execute_plan_submitted_tx(&mut tx, host_id, *req);
                if matches!(result, Ok(ref envs) if !envs.is_empty()) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::CommitPlanSubmitted { reply, result });
            }
            WriterCommand::CommitPlanDecisionIdempotent {
                cmd_id,
                client_pubkey,
                req,
                reply,
            } => {
                let result = execute_plan_decision_idempotent_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    *req,
                );
                if matches!(result, Ok(PlanDecisionOutcome::Applied { .. })) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::CommitPlanDecisionIdempotent { reply, result });
            }
            WriterCommand::UpsertTeamTemplateIdempotent {
                cmd_id,
                client_pubkey,
                template,
                now_ms,
                reply,
            } => {
                let result = execute_upsert_team_template_idempotent_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    *template,
                    now_ms,
                );
                if matches!(result, Ok((CommitOutcome::Applied { .. }, _))) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::UpsertTeamTemplateIdempotent { reply, result });
            }
            WriterCommand::DeleteTeamTemplateIdempotent {
                cmd_id,
                client_pubkey,
                template_id,
                now_ms,
                reply,
            } => {
                let result = execute_delete_team_template_idempotent_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    template_id,
                    now_ms,
                );
                if matches!(result, Ok(DeleteTeamTemplateOutcome::Applied { .. })) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::DeleteTeamTemplateIdempotent { reply, result });
            }
            WriterCommand::CommitTeamTopologyUpdate { req, reply } => {
                let result = execute_team_topology_update_tx(&mut tx, host_id, *req);
                if matches!(result, Ok((_, ref envs)) if !envs.is_empty()) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::CommitTeamTopologyUpdate { reply, result });
            }
            WriterCommand::CommitAgentsMdProposal {
                task_id,
                session_id,
                proposal,
                now_ms,
                reply,
            } => {
                let result = execute_agents_md_proposal_tx(
                    &mut tx,
                    host_id,
                    task_id,
                    session_id,
                    *proposal,
                    now_ms,
                );
                if matches!(result, Ok(ref envs) if !envs.is_empty()) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::CommitAgentsMdProposal { reply, result });
            }
            WriterCommand::CommitAgentsMdDecisionIdempotent {
                cmd_id,
                client_pubkey,
                req,
                reply,
            } => {
                let result = execute_agents_md_decision_idempotent_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    *req,
                );
                if matches!(result, Ok(AgentsMdDecisionOutcome::Applied { .. })) {
                    appended_any = true;
                }
                pending_replies
                    .push(PendingReply::CommitAgentsMdDecisionIdempotent { reply, result });
            }
            WriterCommand::CommitSupervisorPatrolEvent { req, reply } => {
                let result = execute_supervisor_patrol_event_tx(&mut tx, host_id, *req);
                if matches!(result, Ok((_, _, ref envs)) if !envs.is_empty()) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::CommitSupervisorPatrolEvent { reply, result });
            }
            WriterCommand::CommitResolveSupervisorEscalationIdempotent {
                cmd_id,
                client_pubkey,
                req,
                reply,
            } => {
                let result = execute_resolve_supervisor_escalation_idempotent_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    *req,
                );
                if matches!(
                    result,
                    Ok(ResolveSupervisorEscalationOutcome::Applied { .. })
                ) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::CommitResolveSupervisorEscalationIdempotent {
                    reply,
                    result,
                });
            }
            WriterCommand::CommitDesignAssetProduced { req, reply } => {
                let result = execute_design_asset_produced_tx(&mut tx, host_id, *req);
                if matches!(result, Ok(DesignAssetCommitOutcome::Produced { .. })) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::CommitDesignAssetProduced { reply, result });
            }
            WriterCommand::CommitAdoptAssetIdempotent {
                cmd_id,
                client_pubkey,
                task_id,
                blake3_hex,
                adopt,
                ts_ms,
                reply,
            } => {
                let result = execute_adopt_asset_idempotent_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    &task_id,
                    &blake3_hex,
                    adopt,
                    ts_ms,
                );
                if matches!(result, Ok(AdoptAssetCommitOutcome::Updated { .. })) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::CommitAdoptAssetIdempotent { reply, result });
            }
            WriterCommand::UpsertCronJobIdempotent {
                cmd_id,
                client_pubkey,
                job,
                ts_ms,
                reply,
            } => {
                let result = execute_upsert_cron_job_idempotent_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    *job,
                    ts_ms,
                );
                if matches!(result, Ok(UpsertCronJobOutcome::Applied { .. })) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::UpsertCronJobIdempotent { reply, result });
            }
            WriterCommand::SetCronJobEnabledIdempotent {
                cmd_id,
                client_pubkey,
                cron_id,
                enabled,
                next_fire_at_ms_when_enabled,
                ts_ms,
                reply,
            } => {
                let result = execute_set_cron_job_enabled_idempotent_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    &cron_id,
                    enabled,
                    next_fire_at_ms_when_enabled,
                    ts_ms,
                );
                if matches!(result, Ok(SetCronEnabledOutcome::Applied { .. })) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::SetCronJobEnabledIdempotent { reply, result });
            }
            WriterCommand::DeleteCronJobIdempotent {
                cmd_id,
                client_pubkey,
                cron_id,
                ts_ms,
                reply,
            } => {
                let result = execute_delete_cron_job_idempotent_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    &cron_id,
                    ts_ms,
                );
                if matches!(result, Ok(DeleteCronJobOutcome::Deleted { .. })) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::DeleteCronJobIdempotent { reply, result });
            }
            WriterCommand::RecordCronJobFired { req, reply } => {
                let result = execute_record_cron_job_fired_tx(&mut tx, host_id, *req);
                if matches!(result, Ok(RecordCronFiredOutcome::Recorded { .. })) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::RecordCronJobFired { reply, result });
            }
            WriterCommand::AdvanceCronJobSchedule {
                cron_id,
                enabled,
                next_fire_at_ms,
                ts_ms,
                reply,
            } => {
                let result = execute_advance_cron_job_schedule_tx(
                    &mut tx,
                    host_id,
                    &cron_id,
                    enabled,
                    next_fire_at_ms,
                    ts_ms,
                );
                if matches!(result, Ok(Some(_))) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::AdvanceCronJobSchedule { reply, result });
            }
            WriterCommand::SetTaskMuteIdempotent {
                cmd_id,
                client_pubkey,
                task_id,
                muted_until_ms,
                ts_ms,
                reply,
            } => {
                let result = execute_set_task_mute_idempotent_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    &task_id,
                    muted_until_ms,
                    ts_ms,
                );
                if matches!(result, Ok(SetTaskMuteOutcome::Applied { .. })) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::SetTaskMuteIdempotent { reply, result });
            }
            WriterCommand::SetTaskArchivedIdempotent {
                cmd_id,
                client_pubkey,
                task_id,
                archive,
                ts_ms,
                reply,
            } => {
                let result = execute_set_task_archived_idempotent_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    &task_id,
                    archive,
                    ts_ms,
                );
                if matches!(result, Ok(SetTaskArchivedOutcome::Applied { .. })) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::SetTaskArchivedIdempotent { reply, result });
            }
            WriterCommand::RecordWorktreeGcExecutedIdempotent {
                cmd_id,
                client_pubkey,
                cleaned_task_ids,
                skipped_dirty_task_ids,
                freed_bytes,
                ts_ms,
                reply,
            } => {
                let result = execute_record_worktree_gc_executed_idempotent_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    cleaned_task_ids,
                    skipped_dirty_task_ids,
                    freed_bytes,
                    ts_ms,
                );
                if matches!(result, Ok(RecordWorktreeGcOutcome::Applied { .. })) {
                    appended_any = true;
                }
                pending_replies
                    .push(PendingReply::RecordWorktreeGcExecutedIdempotent { reply, result });
            }
            WriterCommand::ImportV1ProjectsIdempotent {
                cmd_id,
                client_pubkey,
                entries,
                pre_skipped_count,
                ts_ms,
                reply,
            } => {
                let result = execute_import_v1_projects_idempotent_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    entries,
                    pre_skipped_count,
                    ts_ms,
                );
                if matches!(result, Ok(ImportV1ProjectsOutcome::Applied { .. })) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::ImportV1ProjectsIdempotent { reply, result });
            }
            WriterCommand::RecordCutoverSignOffIdempotent {
                cmd_id,
                client_pubkey,
                checklist_digest_blake3,
                note,
                ts_ms,
                reply,
            } => {
                let result = execute_record_cutover_signoff_idempotent_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    checklist_digest_blake3,
                    note,
                    ts_ms,
                );
                if matches!(result, Ok(RecordCutoverSignOffOutcome::Applied { .. })) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::RecordCutoverSignOffIdempotent { reply, result });
            }
            WriterCommand::PutRawHostSetting {
                key,
                value_json,
                updated_at_ms,
                reply,
            } => {
                let result = tx
                    .execute(
                        "INSERT INTO host_settings(key, value_json, updated_at_ms)
                         VALUES (?1, ?2, ?3)
                         ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms",
                        rusqlite::params![key, value_json, updated_at_ms],
                    )
                    .map(|_| ())
                    .map_err(map_rusqlite_error);
                pending_replies.push(PendingReply::PutRawHostSetting { reply, result });
            }
            WriterCommand::SetTaskSystemHidden {
                task_id,
                hidden,
                reply,
            } => {
                let result = tx
                    .execute(
                        "UPDATE tasks SET system_hidden = ?1 WHERE task_id = ?2",
                        params![if hidden { 1i64 } else { 0i64 }, task_id],
                    )
                    .map(|_| ())
                    .map_err(map_rusqlite_error);
                pending_replies.push(PendingReply::SetTaskSystemHidden { reply, result });
            }
            WriterCommand::AppendLearningEpisode { episode, reply } => {
                let result = append_learning_episode_tx(&mut tx, host_id, *episode);
                if result.is_ok() {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::AppendLearningEpisode { reply, result });
            }
            WriterCommand::UpsertLearningItemIdempotent {
                cmd_id,
                client_pubkey,
                input,
                ts_ms,
                reply,
            } => {
                let result = upsert_learning_item_idempotent_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    *input,
                    ts_ms,
                );
                if matches!(result, Ok(UpsertLearningItemOutcome::Applied { .. })) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::UpsertLearningItemIdempotent { reply, result });
            }
            WriterCommand::RollbackLearningRevisionIdempotent {
                cmd_id,
                client_pubkey,
                item_id,
                target_revision_no,
                reason,
                ts_ms,
                reply,
            } => {
                let result = rollback_learning_revision_idempotent_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    &item_id,
                    target_revision_no,
                    reason,
                    ts_ms,
                );
                if matches!(result, Ok(RollbackLearningRevisionOutcome::Applied { .. })) {
                    appended_any = true;
                }
                pending_replies
                    .push(PendingReply::RollbackLearningRevisionIdempotent { reply, result });
            }
            WriterCommand::DeleteLearningItemIdempotent {
                cmd_id,
                client_pubkey,
                item_id,
                ts_ms,
                reply,
            } => {
                let result = delete_learning_item_idempotent_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    &item_id,
                    ts_ms,
                );
                if matches!(result, Ok(DeleteLearningItemOutcome::Applied { .. })) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::DeleteLearningItemIdempotent { reply, result });
            }
            WriterCommand::SyncGlobalMemoryBundleIdempotent {
                cmd_id,
                client_pubkey,
                items,
                ts_ms,
                reply,
            } => {
                let result = sync_global_memory_bundle_idempotent_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    items,
                    ts_ms,
                );
                if matches!(result, Ok(SyncGlobalMemoryBundleOutcome::Applied { .. })) {
                    appended_any = true;
                }
                pending_replies
                    .push(PendingReply::SyncGlobalMemoryBundleIdempotent { reply, result });
            }
            WriterCommand::RecordSessionLearningAttribution { attribution, reply } => {
                let result = record_session_learning_attribution_tx(&mut tx, attribution);
                pending_replies
                    .push(PendingReply::RecordSessionLearningAttribution { reply, result });
            }
            WriterCommand::RecordHarnessRoutingOutcome {
                domain_key,
                harness,
                model_id,
                rescue_win,
                golden_oneshot,
                failure,
                ts_ms,
                reply,
            } => {
                let result = record_harness_routing_outcome_tx(
                    &mut tx,
                    &domain_key,
                    harness,
                    &model_id,
                    rescue_win,
                    golden_oneshot,
                    failure,
                    ts_ms,
                );
                pending_replies.push(PendingReply::RecordHarnessRoutingOutcome { reply, result });
            }
            WriterCommand::PutSelfEvolutionConfig { config, reply } => {
                let result = put_self_evolution_config_tx(&tx, &config);
                pending_replies.push(PendingReply::PutSelfEvolutionConfig { reply, result });
            }
            WriterCommand::UpdateSelfEvolutionConfigIdempotent {
                cmd_id,
                client_pubkey,
                config,
                ts_ms,
                reply,
            } => {
                let result = update_self_evolution_config_idempotent_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    *config,
                    ts_ms,
                );
                if matches!(result, Ok(UpdateSelfEvolutionConfigOutcome::Applied { .. })) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::UpdateSelfEvolutionConfigIdempotent {
                    reply,
                    result,
                });
            }
            WriterCommand::MarkLearningEpisodesStatus {
                episode_ids,
                next_status,
                reply,
            } => {
                let result = mark_learning_episodes_status_tx(&mut tx, &episode_ids, next_status);
                pending_replies.push(PendingReply::MarkLearningEpisodesStatus { reply, result });
            }
            WriterCommand::ReplaceProjectFeatureTreeIdempotent {
                cmd_id,
                client_pubkey,
                project_id,
                nodes,
                ts_ms,
                reply,
            } => {
                let result = replace_project_feature_tree_idempotent_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    &project_id,
                    nodes,
                    ts_ms,
                );
                if matches!(result, Ok(ReplaceFeatureTreeOutcome::Applied { .. })) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::ReplaceProjectFeatureTreeIdempotent {
                    reply,
                    result,
                });
            }
            WriterCommand::UpdateFeatureNodeScheduleOutcome { update, reply } => {
                let result = update_feature_node_schedule_outcome_tx(&mut tx, &update);
                pending_replies.push(PendingReply::UpdateFeatureNodeScheduleOutcome {
                    reply,
                    result,
                });
            }
            WriterCommand::UpdateProjectOptimizationConfigIdempotent {
                cmd_id,
                client_pubkey,
                config,
                ts_ms,
                reply,
            } => {
                let result = update_project_optimization_config_idempotent_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    *config,
                    ts_ms,
                );
                if matches!(result, Ok(UpdateOptimizationConfigOutcome::Applied { .. })) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::UpdateProjectOptimizationConfigIdempotent {
                    reply,
                    result,
                });
            }
            WriterCommand::UpsertOptimizationFindingIdempotent {
                cmd_id,
                client_pubkey,
                finding,
                ts_ms,
                reply,
            } => {
                let result = upsert_optimization_finding_idempotent_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    *finding,
                    ts_ms,
                );
                if matches!(result, Ok(UpsertOptimizationFindingOutcome::Applied { .. })) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::UpsertOptimizationFindingIdempotent {
                    reply,
                    result,
                });
            }
            WriterCommand::ClaimFindingsForNode {
                project_id,
                node_key,
                run_id,
                limit,
                ts_ms,
                reply,
            } => {
                let result = claim_findings_for_node_tx(
                    &mut tx,
                    &project_id,
                    &node_key,
                    &run_id,
                    limit,
                    ts_ms,
                );
                pending_replies.push(PendingReply::ClaimFindingsForNode { reply, result });
            }
            WriterCommand::SettleClaimedFindingsForRun {
                run_id,
                touched_paths,
                failed_increment_attempt,
                ts_ms,
                reply,
            } => {
                let result = settle_claimed_findings_for_run_tx(
                    &mut tx,
                    &run_id,
                    &touched_paths,
                    failed_increment_attempt,
                    ts_ms,
                );
                pending_replies.push(PendingReply::SettleClaimedFindingsForRun { reply, result });
            }
            WriterCommand::UpsertOptimizationRun { run, reply } => {
                let result = upsert_optimization_run_tx(&mut tx, &run);
                pending_replies.push(PendingReply::UpsertOptimizationRun { reply, result });
            }
            WriterCommand::CommitOptimizationRunEventIdempotent {
                cmd_id,
                client_pubkey,
                run,
                dto,
                expected_prior_dispositions,
                ts_ms,
                reply,
            } => {
                let result = commit_optimization_run_event_idempotent_tx(
                    &mut tx,
                    host_id,
                    cmd_id,
                    &client_pubkey,
                    &run,
                    *dto,
                    expected_prior_dispositions.as_deref(),
                    ts_ms,
                );
                if matches!(result, Ok(CommitOptimizationRunOutcome::Applied { .. })) {
                    appended_any = true;
                }
                pending_replies.push(PendingReply::CommitOptimizationRunEventIdempotent {
                    reply,
                    result,
                });
            }
            WriterCommand::BackfillOptimizationRunDiffSnapshot {
                run_id,
                diff_snapshot,
                reply,
            } => {
                let result =
                    backfill_optimization_run_diff_snapshot_tx(&mut tx, &run_id, &diff_snapshot);
                pending_replies
                    .push(PendingReply::BackfillOptimizationRunDiffSnapshot { reply, result });
            }
            _ => {}
        }
    }

    match tx.commit() {
        Ok(()) => {
            for pending in pending_replies {
                pending.deliver_committed();
            }
            appended_any
        }
        Err(e) => {
            record_if_busy(&e, busy_count);
            let mapped = map_rusqlite_error(e);
            for pending in pending_replies {
                pending.deliver_commit_failed(&mapped);
            }
            false
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn execute_submit_diff_comments_batch_idempotent_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    project_id: Option<String>,
    task_id: String,
    comment_ids: Vec<String>,
    submitted_at_ms: i64,
) -> Result<(CommitOutcome, Vec<DiffCommentItem>), DbError> {
    let cmd_id_str = cmd_id.to_string();
    {
        let mut stmt = tx
            .prepare_cached("SELECT result_seq FROM cmd_dedup_log WHERE client_cmd_id = ?1")
            .map_err(map_rusqlite_error)?;
        let existing: rusqlite::Result<i64> = stmt.query_row(params![cmd_id_str], |r| r.get(0));
        match existing {
            Ok(seq) => {
                return Ok((
                    CommitOutcome::Duplicate {
                        result_seq: seq.max(0) as u64,
                    },
                    Vec::new(),
                ));
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }
    }

    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let (envelope, transitioned) = apply_submit_diff_comments_batch_inner(
        &sp,
        host_id,
        cmd_id,
        project_id,
        task_id,
        comment_ids,
        submitted_at_ms,
    )?;
    let seq_i64 = i64::try_from(envelope.event_seq)
        .map_err(|_| DbError::InvalidArgument("event_seq exceeded i64::MAX".into()))?;
    sp.execute(
        "INSERT INTO cmd_dedup_log(client_cmd_id, client_pubkey_hex, result_seq, applied_at_ms)
         VALUES (?1, ?2, ?3, ?4)",
        params![cmd_id_str, client_pubkey, seq_i64, envelope.ts_ms],
    )
    .map_err(map_rusqlite_error)?;
    sp.commit().map_err(map_rusqlite_error)?;
    Ok((
        CommitOutcome::Applied {
            envelope: Box::new(envelope),
        },
        transitioned,
    ))
}

fn apply_submit_diff_comments_batch_inner(
    conn: &Connection,
    host_id: &str,
    cmd_id: Uuid,
    project_id: Option<String>,
    task_id: String,
    comment_ids: Vec<String>,
    submitted_at_ms: i64,
) -> Result<(EventEnvelope, Vec<DiffCommentItem>), DbError> {
    let resolved_project: Option<String> = conn
        .query_row(
            "SELECT project_id FROM tasks WHERE task_id = ?1",
            params![task_id],
            |r| r.get(0),
        )
        .ok();

    let mut transitioned = Vec::new();
    if !comment_ids.is_empty() {
        let id_set: std::collections::HashSet<&str> =
            comment_ids.iter().map(String::as_str).collect();
        let existing = load_task_diff_comments_tx(conn, &task_id)?;
        let mut stmt = conn
            .prepare_cached(
                "UPDATE diff_comments SET status = 'submitted'
                 WHERE task_id = ?1 AND comment_id = ?2 AND status = 'draft'",
            )
            .map_err(map_rusqlite_error)?;
        for item in existing {
            if item.status == "draft" && id_set.contains(item.comment_id.as_str()) {
                let changed = stmt
                    .execute(params![task_id, item.comment_id])
                    .map_err(map_rusqlite_error)?;
                if changed > 0 {
                    transitioned.push(item);
                }
            }
        }
    }

    let comments = load_task_diff_comments_tx(conn, &task_id)?;
    let envelope = insert_event_row(
        conn,
        host_id,
        project_id.or(resolved_project),
        Some(task_id),
        None,
        submitted_at_ms,
        Some(cmd_id),
        DomainEvent::DiffCommentsUpdated { comments },
    )?;
    Ok((envelope, transitioned))
}

fn execute_single_idempotent_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    mutation: HostMutation,
) -> Result<CommitOutcome, DbError> {
    let cmd_id_str = cmd_id.to_string();

    // 1. Check cmd_dedup_log first (Exactly-Once idempotency)
    {
        let mut stmt = tx
            .prepare_cached("SELECT result_seq FROM cmd_dedup_log WHERE client_cmd_id = ?1")
            .map_err(map_rusqlite_error)?;
        let existing: rusqlite::Result<i64> = stmt.query_row(params![cmd_id_str], |r| r.get(0));
        match existing {
            Ok(seq) => {
                return Ok(CommitOutcome::Duplicate {
                    result_seq: seq.max(0) as u64,
                });
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }
    }

    // 2. RAII Savepoint isolates BOTH mutation + cmd_dedup_log insert cleanly.
    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let envelope = apply_mutation_inner(&sp, host_id, cmd_id, client_pubkey, mutation)?;
    let seq_i64 = i64::try_from(envelope.event_seq)
        .map_err(|_| DbError::InvalidArgument("event_seq exceeded i64::MAX".into()))?;
    sp.execute(
        "INSERT INTO cmd_dedup_log(client_cmd_id, client_pubkey_hex, result_seq, applied_at_ms)
         VALUES (?1, ?2, ?3, ?4)",
        params![cmd_id_str, client_pubkey, seq_i64, envelope.ts_ms],
    )
    .map_err(map_rusqlite_error)?;
    sp.commit().map_err(map_rusqlite_error)?;
    Ok(CommitOutcome::Applied {
        envelope: Box::new(envelope),
    })
}

fn apply_mutation_inner(
    conn: &Connection,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    mutation: HostMutation,
) -> Result<EventEnvelope, DbError> {
    match mutation {
        HostMutation::UpsertHostMeta {
            host_id: meta_host_id,
            alias,
            os_kind,
            managed_clone_root,
            ts_ms,
            event,
        } => {
            conn.execute(
                "INSERT INTO host_meta(host_id, alias, os_kind, managed_clone_root, last_event_seq, updated_at_ms)
                 VALUES (?1, ?2, ?3, ?4, 0, ?5)
                 ON CONFLICT(host_id) DO UPDATE SET
                   alias = excluded.alias,
                   os_kind = excluded.os_kind,
                   managed_clone_root = excluded.managed_clone_root,
                   updated_at_ms = excluded.updated_at_ms",
                params![meta_host_id, alias, os_kind, managed_clone_root, ts_ms],
            )
            .map_err(map_rusqlite_error)?;
            insert_event_row(conn, host_id, None, None, None, ts_ms, Some(cmd_id), event)
        }
        HostMutation::PairAuthorizedClient {
            client_pubkey_hex,
            x25519_pubkey_hex,
            device_alias,
            client_form,
            paired_at_ms,
            vapid_sub_json,
        } => {
            conn.execute(
                "INSERT INTO authorized_clients(client_pubkey_hex, x25519_pubkey_hex, device_alias, client_form, paired_at_ms, revoked_at_ms, vapid_sub_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6)
                 ON CONFLICT(client_pubkey_hex) DO UPDATE SET
                   x25519_pubkey_hex = excluded.x25519_pubkey_hex,
                   device_alias = excluded.device_alias,
                   client_form = excluded.client_form,
                   paired_at_ms = excluded.paired_at_ms,
                   revoked_at_ms = NULL,
                   vapid_sub_json = excluded.vapid_sub_json",
                params![
                    client_pubkey_hex,
                    x25519_pubkey_hex,
                    device_alias,
                    client_form_str(client_form),
                    paired_at_ms,
                    vapid_sub_json
                ],
            )
            .map_err(map_rusqlite_error)?;
            let event = DomainEvent::AuthorizedClientUpdated {
                client_pubkey_hex,
                device_alias,
                client_form,
                revoked: false,
            };
            insert_event_row(
                conn,
                host_id,
                None,
                None,
                None,
                paired_at_ms,
                Some(cmd_id),
                event,
            )
        }
        HostMutation::RevokeAuthorizedClient {
            client_pubkey_hex,
            revoked_at_ms,
        } => {
            let (device_alias, form_str): (String, String) = match conn.query_row(
                "SELECT device_alias, client_form FROM authorized_clients WHERE client_pubkey_hex = ?1",
                params![client_pubkey_hex],
                |r| Ok((r.get(0)?, r.get(1)?)),
            ) {
                Ok(pair) => pair,
                Err(rusqlite::Error::QueryReturnedNoRows) => {
                    return Err(DbError::InvalidArgument(format!(
                        "authorized client not found: {client_pubkey_hex}"
                    )));
                }
                Err(e) => return Err(map_rusqlite_error(e)),
            };
            conn.execute(
                "UPDATE authorized_clients SET revoked_at_ms = ?2 WHERE client_pubkey_hex = ?1",
                params![client_pubkey_hex, revoked_at_ms],
            )
            .map_err(map_rusqlite_error)?;
            let event = DomainEvent::AuthorizedClientUpdated {
                client_pubkey_hex,
                device_alias,
                client_form: parse_client_form(&form_str),
                revoked: true,
            };
            insert_event_row(
                conn,
                host_id,
                None,
                None,
                None,
                revoked_at_ms,
                Some(cmd_id),
                event,
            )
        }
        HostMutation::RegisterProject {
            project_id,
            name,
            repo_path,
            github_repo,
            default_branch,
            fallback_chain,
            created_at_ms,
            event,
        } => {
            let fallback_json = serde_json::to_string(&fallback_chain)
                .map_err(|e| DbError::WriteFailed(format!("encode fallback_chain: {e}")))?;
            conn.execute(
                "INSERT INTO projects(project_id, name, repo_path, github_repo, default_branch, fallback_chain_json, created_at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    project_id,
                    name,
                    repo_path,
                    github_repo,
                    default_branch,
                    fallback_json,
                    created_at_ms
                ],
            )
            .map_err(map_rusqlite_error)?;
            insert_event_row(
                conn,
                host_id,
                Some(project_id),
                None,
                None,
                created_at_ms,
                Some(cmd_id),
                event,
            )
        }
        HostMutation::CreateTask {
            task_id,
            project_id,
            title,
            work_mode,
            branch_name,
            base_branch,
            worktree_path,
            status,
            permission_level,
            default_triple,
            channel_id,
            team_template_json,
            created_at_ms,
            event,
        } => {
            // Main-dir concurrent write mutex guard (`S-03` §2 row 7 / `S-09` §1 #2 / `FD-5`)
            if work_mode == WorkMode::MainDir && permission_level != PermissionLevel::ReadOnly {
                let active_count: i64 = conn
                    .query_row(
                        "SELECT COUNT(*) FROM tasks
                         WHERE project_id = ?1 AND work_mode = 'main_dir'
                           AND permission_level != 'read_only'
                           AND status NOT IN ('completed', 'cancelled', 'failed')",
                        params![project_id],
                        |r| r.get(0),
                    )
                    .map_err(map_rusqlite_error)?;
                if active_count > 0 {
                    return Err(DbError::WorkspaceMainDirBusy(project_id));
                }
            }
            let disposal_policy = match &event {
                DomainEvent::TaskCreated { task } => task.disposal_policy,
                _ => DisposalPolicy::CreatePr,
            };
            let resolved_channel = channel_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("default")
                .to_owned();
            let triple_json = serde_json::to_string(&default_triple)
                .map_err(|e| DbError::WriteFailed(e.to_string()))?;
            let system_hidden = i32::from(
                task_id.starts_with("sys-mem-distiller-")
                    || matches!(
                        &event,
                        DomainEvent::TaskStatusChanged {
                            reason: Some(r),
                            ..
                        } if r == "system_hidden_distiller_carrier"
                    ),
            );
            conn.execute(
                "INSERT INTO tasks(task_id, project_id, title, work_mode, branch_name, base_branch, worktree_path, status, permission_level, team_template_json, default_triple_json, disposal_policy, system_hidden, created_at_ms, updated_at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?14)",
                params![
                    task_id,
                    project_id,
                    title,
                    work_mode_str(work_mode),
                    branch_name,
                    base_branch,
                    worktree_path,
                    task_status_str(status),
                    permission_level_str(permission_level),
                    team_template_json,
                    triple_json,
                    disposal_policy_str(disposal_policy),
                    system_hidden,
                    created_at_ms
                ],
            )
            .map_err(map_rusqlite_error)?;
            let init_session_id = format!("sess-{task_id}-init");
            conn.execute(
                "INSERT OR IGNORE INTO sessions(
                    session_id, task_id, role_slot, session_kind, harness, model_id, effort_level,
                    channel_id, permission_level, external_thread_id, context_usage_pct, status, updated_at_ms
                 ) VALUES (?1, ?2, 'implementer', 'managed', ?3, ?4, ?5, ?6, ?7, NULL, 0.0, 'active', ?8)",
                params![
                    init_session_id,
                    task_id,
                    harness_kind_str(default_triple.harness),
                    default_triple.model_id,
                    effort_level_str(default_triple.effort),
                    resolved_channel,
                    permission_level_str(permission_level),
                    created_at_ms
                ],
            )
            .map_err(map_rusqlite_error)?;
            insert_event_row(
                conn,
                host_id,
                Some(project_id),
                Some(task_id),
                None,
                created_at_ms,
                Some(cmd_id),
                event,
            )
        }
        HostMutation::AppendEvent {
            project_id,
            task_id,
            session_id,
            ts_ms,
            event,
        } => insert_event_row(
            conn,
            host_id,
            project_id,
            task_id,
            session_id,
            ts_ms,
            Some(cmd_id),
            event,
        ),
        HostMutation::SaveHostDoctorReport {
            tools_json,
            service_active,
            discovered_models,
            channels,
            checked_at_ms,
        } => {
            let report = HostDoctorReport {
                host_id: host_id.to_owned(),
                service_active,
                tools_json: tools_json.clone(),
                checked_at_ms,
                discovered_models: discovered_models.clone(),
                channels: channels.clone(),
            };
            let report_json = serde_json::to_string(&report)
                .map_err(|e| DbError::WriteFailed(format!("encode doctor report: {e}")))?;
            conn.execute(
                "INSERT INTO host_settings(key, value_json, updated_at_ms)
                 VALUES ('host_doctor_report', ?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET
                   value_json = excluded.value_json,
                   updated_at_ms = excluded.updated_at_ms",
                params![report_json, checked_at_ms],
            )
            .map_err(map_rusqlite_error)?;
            let event = DomainEvent::HostDoctorUpdated {
                tools_json,
                service_active,
                discovered_models,
                channels,
            };
            insert_event_row(
                conn,
                host_id,
                None,
                None,
                None,
                checked_at_ms,
                Some(cmd_id),
                event,
            )
        }
        HostMutation::UpdateHostSettings {
            mut settings,
            updated_at_ms,
        } => {
            settings.host_id = host_id.to_owned();
            let settings_json = serde_json::to_string(&settings)
                .map_err(|e| DbError::WriteFailed(format!("encode effective_settings: {e}")))?;
            conn.execute(
                "INSERT INTO host_settings(key, value_json, updated_at_ms)
                 VALUES ('effective_settings', ?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET
                   value_json = excluded.value_json,
                   updated_at_ms = excluded.updated_at_ms",
                params![settings_json, updated_at_ms],
            )
            .map_err(map_rusqlite_error)?;
            if !settings.managed_clone_root.trim().is_empty() {
                conn.execute(
                    "UPDATE host_meta SET managed_clone_root = ?2, updated_at_ms = ?3 WHERE host_id = ?1",
                    params![host_id, settings.managed_clone_root, updated_at_ms],
                )
                .map_err(map_rusqlite_error)?;
            }
            let event = DomainEvent::HostSettingsUpdated { settings };
            insert_event_row(
                conn,
                host_id,
                None,
                None,
                None,
                updated_at_ms,
                Some(cmd_id),
                event,
            )
        }
        HostMutation::UpdateProjectSettings {
            project_id,
            default_branch,
            safe_commands,
            deploy_command,
            max_concurrent,
            fallback_chain,
            updated_at_ms,
        } => {
            let mut current = match conn.query_row(
                "SELECT project_id, name, repo_path, github_repo, default_branch, safe_commands_json, deploy_command, max_concurrent, fallback_chain_json, created_at_ms
                 FROM projects
                 WHERE project_id = ?1",
                params![project_id],
                parse_project_row,
            ) {
                Ok(p) => p,
                Err(rusqlite::Error::QueryReturnedNoRows) => {
                    return Err(DbError::ProjectNotFound(project_id));
                }
                Err(e) => return Err(map_rusqlite_error(e)),
            };

            if let Some(branch) = default_branch {
                current.default_branch = branch;
            }
            if let Some(cmds) = safe_commands {
                current.safe_commands = cmds;
            }
            if let Some(deploy) = deploy_command {
                current.deploy_command = deploy;
            }
            if let Some(conc) = max_concurrent {
                current.max_concurrent = conc;
            }
            if let Some(chain) = fallback_chain {
                current.fallback_chain = chain;
            }

            let safe_json = serde_json::to_string(&current.safe_commands)
                .map_err(|e| DbError::WriteFailed(format!("encode safe_commands: {e}")))?;
            let fallback_json = serde_json::to_string(&current.fallback_chain)
                .map_err(|e| DbError::WriteFailed(format!("encode fallback_chain: {e}")))?;
            conn.execute(
                "UPDATE projects
                 SET default_branch = ?2, safe_commands_json = ?3, deploy_command = ?4, max_concurrent = ?5, fallback_chain_json = ?6
                 WHERE project_id = ?1",
                params![
                    current.project_id,
                    current.default_branch,
                    safe_json,
                    current.deploy_command,
                    i64::from(current.max_concurrent),
                    fallback_json
                ],
            )
            .map_err(map_rusqlite_error)?;

            let pid = current.project_id.clone();
            let event = DomainEvent::ProjectUpdated { project: current };
            insert_event_row(
                conn,
                host_id,
                Some(pid),
                None,
                None,
                updated_at_ms,
                Some(cmd_id),
                event,
            )
        }
        HostMutation::UpdateTaskStatus {
            task_id,
            status,
            reason,
            updated_at_ms,
        } => {
            let (project_id, work_mode_raw, perm_raw, current_status_raw): (
                String,
                String,
                String,
                String,
            ) = match conn.query_row(
                "SELECT project_id, work_mode, permission_level, status FROM tasks WHERE task_id = ?1",
                params![task_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            ) {
                Ok(row) => row,
                Err(rusqlite::Error::QueryReturnedNoRows) => {
                    return Err(DbError::TaskNotFound(task_id));
                }
                Err(e) => return Err(map_rusqlite_error(e)),
            };

            let current_status = parse_task_status(&current_status_raw);
            if !is_valid_task_status_transition(current_status, status) {
                return Err(DbError::InvalidTaskTransition(format!(
                    "{} -> {}",
                    task_status_str(current_status),
                    task_status_str(status)
                )));
            }

            // Re-enforce main_dir write mutex atomically when reviving a Failed task (`FD-5`)
            let work_mode = parse_work_mode(&work_mode_raw);
            let perm = parse_permission_level(&perm_raw);
            if current_status == TaskStatus::Failed
                && work_mode == WorkMode::MainDir
                && perm != PermissionLevel::ReadOnly
                && !matches!(
                    status,
                    TaskStatus::Completed | TaskStatus::Cancelled | TaskStatus::Failed
                )
            {
                let busy: Option<String> = match conn.query_row(
                    "SELECT task_id FROM tasks
                     WHERE project_id = ?1
                       AND task_id != ?2
                       AND work_mode = 'main_dir'
                       AND permission_level != 'read_only'
                       AND status NOT IN ('completed', 'cancelled', 'failed')
                     LIMIT 1",
                    params![project_id, task_id],
                    |r| r.get(0),
                ) {
                    Ok(tid) => Some(tid),
                    Err(rusqlite::Error::QueryReturnedNoRows) => None,
                    Err(e) => return Err(map_rusqlite_error(e)),
                };
                if let Some(active_task_id) = busy {
                    return Err(DbError::WorkspaceMainDirBusy(active_task_id));
                }
            }

            conn.execute(
                "UPDATE tasks SET status = ?2, updated_at_ms = ?3 WHERE task_id = ?1",
                params![task_id, task_status_str(status), updated_at_ms],
            )
            .map_err(map_rusqlite_error)?;
            let event = DomainEvent::TaskStatusChanged { status, reason };
            insert_event_row(
                conn,
                host_id,
                Some(project_id),
                Some(task_id),
                None,
                updated_at_ms,
                Some(cmd_id),
                event,
            )
        }
        HostMutation::ResolvePendingApproval {
            approval_id,
            decision,
            updated_input_json,
            trust_rule,
            decided_by_fallback,
            resolved_at_ms,
        } => {
            let (task_id, session_id, existing_decided_by): (String, String, Option<String>) =
                match conn.query_row(
                    "SELECT task_id, session_id, decided_by_client FROM approvals WHERE approval_id = ?1",
                    params![approval_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                ) {
                    Ok(row) => row,
                    Err(rusqlite::Error::QueryReturnedNoRows) => {
                        return Err(DbError::ApprovalNotFound(approval_id));
                    }
                    Err(e) => return Err(map_rusqlite_error(e)),
                };

            let decided_by = conn
                .query_row(
                    "SELECT device_alias FROM authorized_clients WHERE client_pubkey_hex = ?1",
                    params![client_pubkey],
                    |r| r.get::<_, String>(0),
                )
                .ok()
                .filter(|alias| !alias.trim().is_empty())
                .or_else(|| {
                    decided_by_fallback.filter(|alias| !alias.trim().is_empty())
                })
                .unwrap_or_else(|| client_pubkey.to_owned());

            let next_status = approval_resolution_status_str(decision);
            let changed = conn
                .execute(
                    "UPDATE approvals
                     SET status = ?2,
                         updated_input_json = COALESCE(?3, updated_input_json),
                         decided_by_client = ?4,
                         resolved_at_ms = ?5
                     WHERE approval_id = ?1 AND status = 'pending'",
                    params![
                        approval_id,
                        next_status,
                        updated_input_json,
                        decided_by,
                        resolved_at_ms
                    ],
                )
                .map_err(map_rusqlite_error)?;

            if changed == 0 {
                return Err(DbError::ApprovalAlreadyResolved {
                    approval_id,
                    decided_by: existing_decided_by,
                });
            }

            let (project_id, trust_rules_raw, task_status_raw): (String, String, String) = conn
                .query_row(
                    "SELECT project_id, session_trust_rules_json, status FROM tasks WHERE task_id = ?1",
                    params![task_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .map_err(map_rusqlite_error)?;

            let remaining_pending: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM approvals WHERE task_id = ?1 AND status = 'pending'",
                    params![task_id],
                    |r| r.get(0),
                )
                .map_err(map_rusqlite_error)?;

            if remaining_pending == 0 && task_status_raw == "awaiting_approval" {
                conn.execute(
                    "UPDATE tasks SET status = 'running', updated_at_ms = ?2 WHERE task_id = ?1",
                    params![task_id, resolved_at_ms],
                )
                .map_err(map_rusqlite_error)?;
            }

            let resolved_event = DomainEvent::ApprovalResolved {
                approval_id,
                decision,
                decided_by,
                updated_input_json,
            };
            let resolved_env = insert_event_row(
                conn,
                host_id,
                Some(project_id.clone()),
                Some(task_id.clone()),
                Some(session_id.clone()),
                resolved_at_ms,
                Some(cmd_id),
                resolved_event,
            )?;

            if decision == ApprovalResolution::AllowSession
                && let Some(rule) = trust_rule
            {
                let mut rules: Vec<SessionTrustRule> =
                    serde_json::from_str(&trust_rules_raw).unwrap_or_default();
                let already_exists = rules
                    .iter()
                    .any(|r| r.kind == rule.kind && r.pattern == rule.pattern);
                if !already_exists {
                    rules.push(rule);
                    let encoded = serde_json::to_string(&rules)
                        .map_err(|e| DbError::WriteFailed(format!("encode trust rules: {e}")))?;
                    conn.execute(
                        "UPDATE tasks SET session_trust_rules_json = ?2, updated_at_ms = ?3 WHERE task_id = ?1",
                        params![task_id, encoded, resolved_at_ms],
                    )
                    .map_err(map_rusqlite_error)?;
                    insert_event_row(
                        conn,
                        host_id,
                        Some(project_id),
                        Some(task_id),
                        Some(session_id),
                        resolved_at_ms,
                        Some(cmd_id),
                        DomainEvent::SessionTrustUpdated { rules },
                    )?;
                }
            }

            Ok(resolved_env)
        }
        HostMutation::RevokeSessionTrustRule {
            task_id,
            rule_id,
            updated_at_ms,
        } => {
            let (project_id, trust_rules_raw): (String, String) = match conn.query_row(
                "SELECT project_id, session_trust_rules_json FROM tasks WHERE task_id = ?1",
                params![task_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            ) {
                Ok(row) => row,
                Err(rusqlite::Error::QueryReturnedNoRows) => {
                    return Err(DbError::TaskNotFound(task_id));
                }
                Err(e) => return Err(map_rusqlite_error(e)),
            };
            let mut rules: Vec<SessionTrustRule> =
                serde_json::from_str(&trust_rules_raw).unwrap_or_default();
            match rule_id {
                Some(rid) => rules.retain(|r| r.rule_id != rid),
                None => rules.clear(),
            }
            let encoded = serde_json::to_string(&rules)
                .map_err(|e| DbError::WriteFailed(format!("encode trust rules: {e}")))?;
            conn.execute(
                "UPDATE tasks SET session_trust_rules_json = ?2, updated_at_ms = ?3 WHERE task_id = ?1",
                params![task_id, encoded, updated_at_ms],
            )
            .map_err(map_rusqlite_error)?;

            insert_event_row(
                conn,
                host_id,
                Some(project_id),
                Some(task_id),
                None,
                updated_at_ms,
                Some(cmd_id),
                DomainEvent::SessionTrustUpdated { rules },
            )
        }
        HostMutation::AddDiffComment {
            project_id,
            comment,
        } => {
            let resolved_project: String = match conn.query_row(
                "SELECT project_id FROM tasks WHERE task_id = ?1",
                params![comment.task_id],
                |r| r.get(0),
            ) {
                Ok(pid) => pid,
                Err(rusqlite::Error::QueryReturnedNoRows) => {
                    return Err(DbError::TaskNotFound(comment.task_id));
                }
                Err(e) => return Err(map_rusqlite_error(e)),
            };
            conn.execute(
                "INSERT INTO diff_comments(comment_id, task_id, rel_path, line_no, side, body, status, created_at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(comment_id) DO UPDATE SET
                   body = excluded.body,
                   status = excluded.status",
                params![
                    comment.comment_id,
                    comment.task_id,
                    comment.rel_path,
                    i64::from(comment.line_no),
                    diff_side_str(comment.side),
                    comment.body,
                    comment.status,
                    comment.created_at_ms
                ],
            )
            .map_err(map_rusqlite_error)?;
            let comments = load_task_diff_comments_tx(conn, &comment.task_id)?;
            insert_event_row(
                conn,
                host_id,
                project_id.or(Some(resolved_project)),
                Some(comment.task_id),
                None,
                comment.created_at_ms,
                Some(cmd_id),
                DomainEvent::DiffCommentsUpdated { comments },
            )
        }
        HostMutation::UpdateDiffComment {
            project_id,
            task_id,
            comment_id,
            body,
            updated_at_ms,
        } => {
            let resolved_project: Option<String> = conn
                .query_row(
                    "SELECT project_id FROM tasks WHERE task_id = ?1",
                    params![task_id],
                    |r| r.get(0),
                )
                .ok();
            conn.execute(
                "UPDATE diff_comments SET body = ?1
                 WHERE comment_id = ?2 AND task_id = ?3 AND status = 'draft'",
                params![body, comment_id, task_id],
            )
            .map_err(map_rusqlite_error)?;
            let comments = load_task_diff_comments_tx(conn, &task_id)?;
            insert_event_row(
                conn,
                host_id,
                project_id.or(resolved_project),
                Some(task_id),
                None,
                updated_at_ms,
                Some(cmd_id),
                DomainEvent::DiffCommentsUpdated { comments },
            )
        }
        HostMutation::DeleteDiffComment {
            project_id,
            task_id,
            comment_id,
            deleted_at_ms,
        } => {
            let resolved_project: Option<String> = conn
                .query_row(
                    "SELECT project_id FROM tasks WHERE task_id = ?1",
                    params![task_id],
                    |r| r.get(0),
                )
                .ok();
            conn.execute(
                "DELETE FROM diff_comments WHERE comment_id = ?1 AND task_id = ?2 AND status = 'draft'",
                params![comment_id, task_id],
            )
            .map_err(map_rusqlite_error)?;
            let comments = load_task_diff_comments_tx(conn, &task_id)?;
            insert_event_row(
                conn,
                host_id,
                project_id.or(resolved_project),
                Some(task_id),
                None,
                deleted_at_ms,
                Some(cmd_id),
                DomainEvent::DiffCommentsUpdated { comments },
            )
        }
        HostMutation::SubmitDiffCommentsBatch {
            project_id,
            task_id,
            comment_ids,
            submitted_at_ms,
        } => {
            let (envelope, _) = apply_submit_diff_comments_batch_inner(
                conn,
                host_id,
                cmd_id,
                project_id,
                task_id,
                comment_ids,
                submitted_at_ms,
            )?;
            Ok(envelope)
        }
        HostMutation::RollbackTurn {
            project_id,
            task_id,
            session_id,
            target_turn_seq,
            strategy,
            restored_files,
            kept_external_files,
            restored_prompt,
            restored_mentions,
            restored_asset_hashes,
            rolled_back_at_ms,
        } => {
            let resolved_project: Option<String> = conn
                .query_row(
                    "SELECT project_id FROM tasks WHERE task_id = ?1",
                    params![task_id],
                    |r| r.get(0),
                )
                .ok();
            // Remove rolled-back turn checkpoints (`K..=N`) while NEVER deleting rows from `event_log` (`FD-4` §4.3).
            conn.execute(
                "DELETE FROM turn_checkpoints WHERE task_id = ?1 AND turn_seq >= ?2",
                params![task_id, i64::from(target_turn_seq)],
            )
            .map_err(map_rusqlite_error)?;
            // Advance `last_turn_seq` by +1 as a monotonic causal barrier so concurrent stale `SendTurn` fails safely (`S-16` §4.2).
            conn.execute(
                "UPDATE tasks
                 SET last_turn_seq = MAX(last_turn_seq, ?2) + 1,
                     status = CASE WHEN status = 'failed' THEN 'paused_standby' ELSE status END,
                     updated_at_ms = ?3
                 WHERE task_id = ?1",
                params![task_id, i64::from(target_turn_seq), rolled_back_at_ms],
            )
            .map_err(map_rusqlite_error)?;
            insert_event_row(
                conn,
                host_id,
                project_id.or(resolved_project),
                Some(task_id),
                session_id,
                rolled_back_at_ms,
                Some(cmd_id),
                DomainEvent::TurnRolledBack {
                    target_turn_seq,
                    strategy,
                    restored_files,
                    kept_external_files,
                    restored_prompt,
                    restored_mentions,
                    restored_asset_hashes,
                },
            )
        }
        HostMutation::CompleteTaskDisposal {
            project_id,
            task_id,
            policy,
            mark_completed,
            pr_url,
            compare_url,
            conflict_files,
            deploy_output,
            error,
            disposed_at_ms,
        } => {
            let resolved_project: Option<String> = conn
                .query_row(
                    "SELECT project_id FROM tasks WHERE task_id = ?1",
                    params![task_id],
                    |r| r.get(0),
                )
                .ok();
            conn.execute(
                "UPDATE tasks
                 SET disposal_policy = ?2,
                     status = CASE WHEN ?3 != 0 THEN 'completed' ELSE status END,
                     updated_at_ms = ?4
                 WHERE task_id = ?1",
                params![
                    task_id,
                    disposal_policy_str(policy),
                    i64::from(mark_completed),
                    disposed_at_ms
                ],
            )
            .map_err(map_rusqlite_error)?;
            insert_event_row(
                conn,
                host_id,
                project_id.or(resolved_project),
                Some(task_id),
                None,
                disposed_at_ms,
                Some(cmd_id),
                DomainEvent::TaskDisposed {
                    policy,
                    pr_url,
                    compare_url,
                    conflict_files,
                    deploy_output,
                    error,
                },
            )
        }
        HostMutation::SwitchSessionChannel {
            task_id,
            target,
            channel_id,
            updated_at_ms,
        } => {
            let task_row: Option<(String, String, String)> = match conn.query_row(
                "SELECT project_id, status, permission_level FROM tasks WHERE task_id = ?1",
                params![task_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            ) {
                Ok(v) => Some(v),
                Err(rusqlite::Error::QueryReturnedNoRows) => None,
                Err(e) => return Err(map_rusqlite_error(e)),
            };
            let Some((project_id, status_s, perm_s)) = task_row else {
                return Err(DbError::TaskNotFound(task_id));
            };
            if matches!(status_s.as_str(), "completed" | "cancelled") {
                return Err(DbError::InvalidArgument(
                    "终态任务不可切换订阅通道".to_owned(),
                ));
            }
            let resolved_channel = {
                let trimmed = channel_id.trim();
                if trimmed.is_empty() {
                    "default".to_owned()
                } else {
                    trimmed.to_owned()
                }
            };
            let triple_json = serde_json::to_string(&target)
                .map_err(|e| DbError::WriteFailed(e.to_string()))?;
            conn.execute(
                "UPDATE tasks SET default_triple_json = ?2, updated_at_ms = ?3 WHERE task_id = ?1",
                params![task_id, triple_json, updated_at_ms],
            )
            .map_err(map_rusqlite_error)?;

            let existing_sid: Option<String> = match conn.query_row(
                "SELECT session_id FROM sessions
                 WHERE task_id = ?1 AND role_slot = 'implementer' AND status != 'switched_out'
                 ORDER BY updated_at_ms DESC, session_id DESC
                 LIMIT 1",
                params![task_id],
                |r| r.get(0),
            ) {
                Ok(s) => Some(s),
                Err(rusqlite::Error::QueryReturnedNoRows) => None,
                Err(e) => return Err(map_rusqlite_error(e)),
            };

            let sid = if let Some(sid) = existing_sid {
                conn.execute(
                    "UPDATE sessions
                     SET harness = ?2, model_id = ?3, effort_level = ?4, channel_id = ?5, updated_at_ms = ?6
                     WHERE session_id = ?1",
                    params![
                        sid,
                        harness_kind_str(target.harness),
                        target.model_id,
                        effort_level_str(target.effort),
                        resolved_channel,
                        updated_at_ms
                    ],
                )
                .map_err(map_rusqlite_error)?;
                sid
            } else {
                let new_sid = format!("sess-{}", Uuid::now_v7());
                conn.execute(
                    "INSERT INTO sessions(
                        session_id, task_id, role_slot, session_kind, harness, model_id, effort_level,
                        channel_id, permission_level, external_thread_id, context_usage_pct, status, updated_at_ms
                     ) VALUES (?1, ?2, 'implementer', 'managed', ?3, ?4, ?5, ?6, ?7, NULL, 0.0, 'active', ?8)",
                    params![
                        new_sid,
                        task_id,
                        harness_kind_str(target.harness),
                        target.model_id,
                        effort_level_str(target.effort),
                        resolved_channel,
                        perm_s,
                        updated_at_ms
                    ],
                )
                .map_err(map_rusqlite_error)?;
                new_sid
            };

            insert_event_row(
                conn,
                host_id,
                Some(project_id),
                Some(task_id),
                Some(sid.clone()),
                updated_at_ms,
                Some(cmd_id),
                DomainEvent::ExecutorSwitched {
                    from_session_id: sid.clone(),
                    to_session_id: sid,
                    to: target,
                    channel_id: Some(resolved_channel),
                    lineage_count: 0,
                },
            )
        }
        HostMutation::SwitchSessionTarget {
            task_id,
            target,
            channel_id,
            updated_at_ms,
        } => {
            let task_row: Option<(String, String, String)> = match conn.query_row(
                "SELECT project_id, status, permission_level FROM tasks WHERE task_id = ?1",
                params![task_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            ) {
                Ok(v) => Some(v),
                Err(rusqlite::Error::QueryReturnedNoRows) => None,
                Err(e) => return Err(map_rusqlite_error(e)),
            };
            let Some((project_id, status_s, perm_s)) = task_row else {
                return Err(DbError::TaskNotFound(task_id));
            };
            if matches!(status_s.as_str(), "completed" | "cancelled") {
                return Err(DbError::InvalidArgument(
                    "终态任务不可切换执行器".to_owned(),
                ));
            }
            let resolved_channel = {
                let trimmed = channel_id.trim();
                if trimmed.is_empty() {
                    "default".to_owned()
                } else {
                    trimmed.to_owned()
                }
            };
            let triple_json = serde_json::to_string(&target)
                .map_err(|e| DbError::WriteFailed(e.to_string()))?;
            conn.execute(
                "UPDATE tasks
                 SET default_triple_json = ?2,
                     status = CASE WHEN status = 'failed' THEN 'paused_standby' ELSE status END,
                     updated_at_ms = ?3
                 WHERE task_id = ?1",
                params![task_id, triple_json, updated_at_ms],
            )
            .map_err(map_rusqlite_error)?;

            let existing_sid: Option<String> = match conn.query_row(
                "SELECT session_id FROM sessions
                 WHERE task_id = ?1 AND role_slot = 'implementer' AND status != 'switched_out'
                 ORDER BY updated_at_ms DESC, session_id DESC
                 LIMIT 1",
                params![task_id],
                |r| r.get(0),
            ) {
                Ok(s) => Some(s),
                Err(rusqlite::Error::QueryReturnedNoRows) => None,
                Err(e) => return Err(map_rusqlite_error(e)),
            };

            let new_sid = format!("sess-{}", Uuid::now_v7());
            conn.execute(
                "INSERT INTO sessions(
                    session_id, task_id, role_slot, session_kind, harness, model_id, effort_level,
                    channel_id, permission_level, external_thread_id, context_usage_pct,
                    switched_from_id, status, updated_at_ms
                 ) VALUES (?1, ?2, 'implementer', 'managed', ?3, ?4, ?5, ?6, ?7, NULL, 0.0, ?8, 'idle', ?9)",
                params![
                    new_sid,
                    task_id,
                    harness_kind_str(target.harness),
                    target.model_id,
                    effort_level_str(target.effort),
                    resolved_channel,
                    perm_s,
                    existing_sid.as_deref(),
                    updated_at_ms
                ],
            )
            .map_err(map_rusqlite_error)?;

            if let Some(ref prev_sid) = existing_sid {
                conn.execute(
                    "UPDATE sessions
                     SET status = 'switched_out', switched_to_id = ?2, updated_at_ms = ?3
                     WHERE session_id = ?1",
                    params![prev_sid, new_sid, updated_at_ms],
                )
                .map_err(map_rusqlite_error)?;
            }

            let switched_hops: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sessions
                     WHERE task_id = ?1 AND role_slot = 'implementer' AND status = 'switched_out'",
                    params![task_id],
                    |r| r.get(0),
                )
                .map_err(map_rusqlite_error)?;

            insert_event_row(
                conn,
                host_id,
                Some(project_id),
                Some(task_id),
                Some(new_sid.clone()),
                updated_at_ms,
                Some(cmd_id),
                DomainEvent::ExecutorSwitched {
                    from_session_id: existing_sid.unwrap_or_else(|| new_sid.clone()),
                    to_session_id: new_sid,
                    to: target,
                    channel_id: Some(resolved_channel),
                    lineage_count: u32::try_from(switched_hops).unwrap_or(0),
                },
            )
        }
    }
}

/// Canonical 9-state task lifecycle transition guard (`domain-spec.md` §1.3, single source of truth).
pub fn is_valid_task_status_transition(from: TaskStatus, to: TaskStatus) -> bool {
    if from == to {
        return false;
    }
    match from {
        TaskStatus::Queued => matches!(
            to,
            TaskStatus::Planning
                | TaskStatus::Running
                | TaskStatus::PausedStandby
                | TaskStatus::Failed
                | TaskStatus::Cancelled
        ),
        TaskStatus::Planning => matches!(
            to,
            TaskStatus::Running
                | TaskStatus::AwaitingApproval
                | TaskStatus::PausedStandby
                | TaskStatus::Failed
                | TaskStatus::Cancelled
        ),
        TaskStatus::Running => matches!(
            to,
            TaskStatus::Planning
                | TaskStatus::AwaitingApproval
                | TaskStatus::PausedStandby
                | TaskStatus::UnderReview
                | TaskStatus::Completed
                | TaskStatus::Failed
                | TaskStatus::Cancelled
        ),
        TaskStatus::AwaitingApproval => matches!(
            to,
            TaskStatus::Running
                | TaskStatus::Planning
                | TaskStatus::PausedStandby
                | TaskStatus::Failed
                | TaskStatus::Cancelled
        ),
        TaskStatus::PausedStandby => matches!(
            to,
            TaskStatus::Planning
                | TaskStatus::Running
                | TaskStatus::UnderReview
                | TaskStatus::Completed
                | TaskStatus::Failed
                | TaskStatus::Cancelled
        ),
        TaskStatus::UnderReview => matches!(
            to,
            TaskStatus::Running
                | TaskStatus::PausedStandby
                | TaskStatus::Completed
                | TaskStatus::Failed
                | TaskStatus::Cancelled
        ),
        TaskStatus::Failed => matches!(
            to,
            TaskStatus::Queued | TaskStatus::Running | TaskStatus::Cancelled
        ),
        TaskStatus::Completed | TaskStatus::Cancelled => false,
    }
}

fn append_system_events_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    events: Vec<NewHostEvent>,
) -> Result<Vec<EventEnvelope>, DbError> {
    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let mut out = Vec::with_capacity(events.len());
    for ev in events {
        out.push(insert_event_row(
            &sp,
            host_id,
            ev.project_id,
            ev.task_id,
            ev.session_id,
            ev.ts_ms,
            ev.causality_cmd_id,
            ev.event,
        )?);
    }
    sp.commit().map_err(map_rusqlite_error)?;
    Ok(out)
}

fn upsert_session_tx(
    tx: &mut rusqlite::Transaction<'_>,
    session: &StoredSessionRecord,
) -> Result<bool, DbError> {
    // Respect `PRAGMA foreign_keys = ON`: standalone S-06 synthetic task IDs without a `tasks` row
    // return `Ok(false)` cleanly rather than raising a foreign-key constraint violation.
    let task_exists: bool = match tx.query_row(
        "SELECT 1 FROM tasks WHERE task_id = ?1",
        params![session.task_id],
        |_| Ok(true),
    ) {
        Ok(exists) => exists,
        Err(rusqlite::Error::QueryReturnedNoRows) => false,
        Err(e) => return Err(map_rusqlite_error(e)),
    };
    if !task_exists {
        return Ok(false);
    }

    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    sp.execute(
        "INSERT INTO sessions(
            session_id, task_id, role_slot, session_kind, harness, model_id, effort_level,
            channel_id, permission_level, external_thread_id, context_usage_pct, status, updated_at_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
         ON CONFLICT(session_id) DO UPDATE SET
            harness = excluded.harness,
            model_id = excluded.model_id,
            effort_level = excluded.effort_level,
            channel_id = excluded.channel_id,
            permission_level = excluded.permission_level,
            external_thread_id = COALESCE(excluded.external_thread_id, sessions.external_thread_id),
            context_usage_pct = excluded.context_usage_pct,
            status = excluded.status,
            updated_at_ms = excluded.updated_at_ms",
        params![
            session.session_id,
            session.task_id,
            role_slot_str(&session.role_slot).as_ref(),
            session.session_kind,
            harness_kind_str(session.triple.harness),
            session.triple.model_id,
            effort_level_str(session.triple.effort),
            session.channel_id,
            permission_level_str(session.permission_level),
            session.external_thread_id,
            f64::from(session.context_usage_pct),
            session.status,
            session.updated_at_ms,
        ],
    )
    .map_err(map_rusqlite_error)?;
    sp.commit().map_err(map_rusqlite_error)?;
    Ok(true)
}

fn update_session_lineage_bridge_tx(
    tx: &mut rusqlite::Transaction<'_>,
    session_id: &str,
    lineage_bridge_json: &str,
    updated_at_ms: i64,
) -> Result<bool, DbError> {
    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let changed = sp
        .execute(
            "UPDATE sessions
             SET lineage_bridge_json = ?2, updated_at_ms = ?3
             WHERE session_id = ?1",
            params![session_id, lineage_bridge_json, updated_at_ms],
        )
        .map_err(map_rusqlite_error)?;
    sp.commit().map_err(map_rusqlite_error)?;
    Ok(changed > 0)
}

fn mark_session_handoff_consumed_tx(
    tx: &mut rusqlite::Transaction<'_>,
    session_id: &str,
    updated_at_ms: i64,
) -> Result<bool, DbError> {
    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let current_json: Option<String> = sp
        .query_row(
            "SELECT lineage_bridge_json
             FROM sessions
             WHERE session_id = ?1 AND status != 'switched_out'",
            params![session_id],
            |r| r.get(0),
        )
        .ok();
    let Some(existing_json) = current_json else {
        return Ok(false);
    };
    let patched = patch_lineage_json_field(
        &existing_json,
        "handoffConsumed",
        Some(serde_json::Value::Bool(true)),
    );
    let changed = sp
        .execute(
            "UPDATE sessions
             SET lineage_bridge_json = ?2, updated_at_ms = ?3
             WHERE session_id = ?1 AND status != 'switched_out'",
            params![session_id, patched, updated_at_ms],
        )
        .map_err(map_rusqlite_error)?;
    sp.commit().map_err(map_rusqlite_error)?;
    Ok(changed > 0)
}

fn execute_cross_harness_handoff_idempotent_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    req: CrossHarnessHandoffCommit,
) -> Result<(CommitOutcome, Vec<EventEnvelope>), DbError> {
    let cmd_id_str = cmd_id.to_string();
    {
        let mut stmt = tx
            .prepare_cached("SELECT result_seq FROM cmd_dedup_log WHERE client_cmd_id = ?1")
            .map_err(map_rusqlite_error)?;
        match stmt.query_row(params![cmd_id_str], |r| r.get::<_, i64>(0)) {
            Ok(seq) => {
                return Ok((
                    CommitOutcome::Duplicate {
                        result_seq: seq.max(0) as u64,
                    },
                    Vec::new(),
                ));
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }
    }

    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let task_row: Option<(String, String, String)> = match sp.query_row(
        "SELECT project_id, status, permission_level FROM tasks WHERE task_id = ?1",
        params![req.task_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    ) {
        Ok(v) => Some(v),
        Err(rusqlite::Error::QueryReturnedNoRows) => None,
        Err(e) => return Err(map_rusqlite_error(e)),
    };
    let Some((project_id, status_s, perm_s)) = task_row else {
        return Err(DbError::TaskNotFound(req.task_id));
    };
    if matches!(status_s.as_str(), "completed" | "cancelled") {
        return Err(DbError::InvalidArgument(
            "已完结任务不可切换执行器".to_owned(),
        ));
    }

    let resolved_channel = {
        let trimmed = req.channel_id.trim();
        if trimmed.is_empty() {
            "default".to_owned()
        } else {
            trimmed.to_owned()
        }
    };
    let triple_json =
        serde_json::to_string(&req.target).map_err(|e| DbError::WriteFailed(e.to_string()))?;
    sp.execute(
        "UPDATE tasks
         SET default_triple_json = ?2,
             status = CASE WHEN status = 'failed' THEN 'paused_standby' ELSE status END,
             updated_at_ms = ?3
         WHERE task_id = ?1",
        params![req.task_id, triple_json, req.updated_at_ms],
    )
    .map_err(map_rusqlite_error)?;

    let existing_sid: Option<String> = match sp.query_row(
        "SELECT session_id FROM sessions
         WHERE task_id = ?1 AND role_slot = 'implementer' AND status != 'switched_out'
         ORDER BY updated_at_ms DESC, session_id DESC
         LIMIT 1",
        params![req.task_id],
        |r| r.get(0),
    ) {
        Ok(s) => Some(s),
        Err(rusqlite::Error::QueryReturnedNoRows) => None,
        Err(e) => return Err(map_rusqlite_error(e)),
    };

    // Carry forward `externalTakeover` metadata if the outgoing session was an external takeover
    // so `S-22` taken-over tasks stay 100% compatible with `S-21` cross-harness `/handoff` (`S-22` §一 #3).
    let carried_lineage_json = if let Some(ref prev_sid) = existing_sid {
        let prev_lineage: Option<String> = sp
            .query_row(
                "SELECT lineage_bridge_json FROM sessions WHERE session_id = ?1",
                params![prev_sid],
                |r| r.get(0),
            )
            .ok();
        if let Some(ext_meta) = prev_lineage
            .as_deref()
            .and_then(parse_external_takeover_meta_from_lineage)
        {
            patch_lineage_json_field(
                &req.lineage_bridge_json,
                "externalTakeover",
                Some(ext_meta.to_json_value()),
            )
        } else {
            req.lineage_bridge_json.clone()
        }
    } else {
        req.lineage_bridge_json.clone()
    };

    let new_sid = format!("sess-{}", Uuid::now_v7());
    sp.execute(
        "INSERT INTO sessions(
            session_id, task_id, role_slot, session_kind, harness, model_id, effort_level,
            channel_id, permission_level, external_thread_id, context_usage_pct,
            lineage_bridge_json, switched_from_id, status, updated_at_ms
         ) VALUES (?1, ?2, 'implementer', 'managed', ?3, ?4, ?5, ?6, ?7, NULL, 0.0, ?8, ?9, 'idle', ?10)",
        params![
            new_sid,
            req.task_id,
            harness_kind_str(req.target.harness),
            req.target.model_id,
            effort_level_str(req.target.effort),
            resolved_channel,
            perm_s,
            carried_lineage_json,
            existing_sid.as_deref(),
            req.updated_at_ms
        ],
    )
    .map_err(map_rusqlite_error)?;

    if let Some(ref prev_sid) = existing_sid {
        sp.execute(
            "UPDATE sessions
             SET status = 'switched_out', switched_to_id = ?2, updated_at_ms = ?3
             WHERE session_id = ?1",
            params![prev_sid, new_sid, req.updated_at_ms],
        )
        .map_err(map_rusqlite_error)?;
    }

    let mut envelopes = Vec::with_capacity(3);
    let handoff_env = insert_event_row(
        &sp,
        host_id,
        Some(project_id.clone()),
        Some(req.task_id.clone()),
        existing_sid.clone().or_else(|| Some(new_sid.clone())),
        req.updated_at_ms,
        Some(cmd_id),
        DomainEvent::HandoffPrepared {
            from: req.from_triple,
            authoritative_verbatim: req.authoritative_verbatim,
            artifact_path: req.artifact_path,
            preview_markdown: req.preview_markdown,
        },
    )?;
    envelopes.push(handoff_env);

    let switched_env = insert_event_row(
        &sp,
        host_id,
        Some(project_id.clone()),
        Some(req.task_id.clone()),
        Some(new_sid.clone()),
        req.updated_at_ms,
        Some(cmd_id),
        DomainEvent::ExecutorSwitched {
            from_session_id: existing_sid.unwrap_or_else(|| new_sid.clone()),
            to_session_id: new_sid.clone(),
            to: req.target,
            channel_id: Some(resolved_channel),
            lineage_count: req.lineage_count,
        },
    )?;
    envelopes.push(switched_env.clone());

    let mut final_seq = switched_env.event_seq;
    if let Some(next_sb) = req.emit_safe_switchback {
        let sb_env = insert_event_row(
            &sp,
            host_id,
            Some(project_id),
            Some(req.task_id),
            Some(new_sid),
            req.updated_at_ms,
            Some(cmd_id),
            DomainEvent::SafeSwitchbackUpdated { state: next_sb },
        )?;
        final_seq = sb_env.event_seq;
        envelopes.push(sb_env);
    }

    let seq_i64 = i64::try_from(final_seq)
        .map_err(|_| DbError::InvalidArgument("event_seq exceeded i64::MAX".into()))?;
    sp.execute(
        "INSERT INTO cmd_dedup_log(client_cmd_id, client_pubkey_hex, result_seq, applied_at_ms)
         VALUES (?1, ?2, ?3, ?4)",
        params![cmd_id_str, client_pubkey, seq_i64, req.updated_at_ms],
    )
    .map_err(map_rusqlite_error)?;
    sp.commit().map_err(map_rusqlite_error)?;
    Ok((
        CommitOutcome::Applied {
            envelope: Box::new(switched_env),
        },
        envelopes,
    ))
}

#[allow(clippy::too_many_arguments)]
fn execute_safe_switchback_update_idempotent_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    task_id: String,
    session_id: Option<String>,
    lineage_bridge_json: Option<String>,
    state: Option<SafeSwitchbackState>,
    updated_at_ms: i64,
) -> Result<CommitOutcome, DbError> {
    let cmd_id_str = cmd_id.to_string();
    {
        let mut stmt = tx
            .prepare_cached("SELECT result_seq FROM cmd_dedup_log WHERE client_cmd_id = ?1")
            .map_err(map_rusqlite_error)?;
        match stmt.query_row(params![cmd_id_str], |r| r.get::<_, i64>(0)) {
            Ok(seq) => {
                return Ok(CommitOutcome::Duplicate {
                    result_seq: seq.max(0) as u64,
                });
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }
    }

    let sp = tx.savepoint().map_err(map_rusqlite_error)?;

    // Atomic SQLite single-writer guard (`S-21` §三 row 4 / §4.2):
    // 1. When promoting `pending_safe_point = true`, require a non-`switched_out` session row
    //    whose live `safeSwitchback` is still armed (`Some`) and not already pending, preventing
    //    both post-`CancelSafeSwitchback` resurrection AND ghost promotion of archived sessions.
    // 2. Patch ONLY the `safeSwitchback` key onto the live in-transaction `lineage_bridge_json`
    //    row so concurrent `mark_session_handoff_consumed` updates are never clobbered.
    let is_pending_promotion = state.as_ref().is_some_and(|s| s.pending_safe_point);
    if is_pending_promotion {
        let Some(sid) = session_id.as_deref() else {
            return Ok(CommitOutcome::Duplicate { result_seq: 0 });
        };
        let current_json: Option<String> = sp
            .query_row(
                "SELECT lineage_bridge_json
                 FROM sessions
                 WHERE session_id = ?1 AND status != 'switched_out'",
                params![sid],
                |r| r.get(0),
            )
            .ok();
        let Some(existing_json) = current_json else {
            return Ok(CommitOutcome::Duplicate { result_seq: 0 });
        };
        let current_sb = parse_safe_switchback_from_lineage(&existing_json);
        if current_sb.is_none() || current_sb.as_ref().is_some_and(|s| s.pending_safe_point) {
            return Ok(CommitOutcome::Duplicate { result_seq: 0 });
        }
        let patched_val = serde_json::to_value(&state)
            .map_err(|e| DbError::WriteFailed(format!("serialize safeSwitchback: {e}")))?;
        let patched_json =
            patch_lineage_json_field(&existing_json, "safeSwitchback", Some(patched_val));
        sp.execute(
            "UPDATE sessions
             SET lineage_bridge_json = ?2, updated_at_ms = ?3
             WHERE session_id = ?1 AND status != 'switched_out'",
            params![sid, patched_json, updated_at_ms],
        )
        .map_err(map_rusqlite_error)?;
    } else if let Some(sid) = session_id.as_deref() {
        let current_json: Option<String> = sp
            .query_row(
                "SELECT lineage_bridge_json
                 FROM sessions
                 WHERE session_id = ?1 AND status != 'switched_out'",
                params![sid],
                |r| r.get(0),
            )
            .ok();
        if let Some(existing_json) = current_json {
            let patch_val = match &state {
                Some(sb) => Some(
                    serde_json::to_value(sb).map_err(|e| {
                        DbError::WriteFailed(format!("serialize safeSwitchback: {e}"))
                    })?,
                ),
                None => None,
            };
            let patched_json = patch_lineage_json_field(&existing_json, "safeSwitchback", patch_val);
            sp.execute(
                "UPDATE sessions
                 SET lineage_bridge_json = ?2, updated_at_ms = ?3
                 WHERE session_id = ?1 AND status != 'switched_out'",
                params![sid, patched_json, updated_at_ms],
            )
            .map_err(map_rusqlite_error)?;
        } else if let Some(json) = &lineage_bridge_json {
            // Fallback if session_id was concurrently switched out during CancelSafeSwitchback:
            // clear `safeSwitchback` on the currently active implementer session if any.
            let active_row: Option<(String, String)> = sp
                .query_row(
                    "SELECT session_id, lineage_bridge_json
                     FROM sessions
                     WHERE task_id = ?1 AND role_slot = 'implementer' AND status != 'switched_out'
                     ORDER BY updated_at_ms DESC, session_id DESC
                     LIMIT 1",
                    params![task_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .ok();
            if let Some((active_sid, active_json)) = active_row {
                let patch_val = match &state {
                    Some(sb) => Some(
                        serde_json::to_value(sb).map_err(|e| {
                            DbError::WriteFailed(format!("serialize safeSwitchback: {e}"))
                        })?,
                    ),
                    None => None,
                };
                let patched = patch_lineage_json_field(&active_json, "safeSwitchback", patch_val);
                sp.execute(
                    "UPDATE sessions
                     SET lineage_bridge_json = ?2, updated_at_ms = ?3
                     WHERE session_id = ?1 AND status != 'switched_out'",
                    params![active_sid, patched, updated_at_ms],
                )
                .map_err(map_rusqlite_error)?;
            } else {
                let _ = json;
            }
        }
    }

    let project_id: Option<String> = sp
        .query_row(
            "SELECT project_id FROM tasks WHERE task_id = ?1",
            params![task_id],
            |r| r.get(0),
        )
        .ok();

    let envelope = insert_event_row(
        &sp,
        host_id,
        project_id,
        Some(task_id),
        session_id,
        updated_at_ms,
        Some(cmd_id),
        DomainEvent::SafeSwitchbackUpdated { state },
    )?;
    let seq_i64 = i64::try_from(envelope.event_seq)
        .map_err(|_| DbError::InvalidArgument("event_seq exceeded i64::MAX".into()))?;
    sp.execute(
        "INSERT INTO cmd_dedup_log(client_cmd_id, client_pubkey_hex, result_seq, applied_at_ms)
         VALUES (?1, ?2, ?3, ?4)",
        params![cmd_id_str, client_pubkey, seq_i64, updated_at_ms],
    )
    .map_err(map_rusqlite_error)?;
    sp.commit().map_err(map_rusqlite_error)?;
    Ok(CommitOutcome::Applied {
        envelope: Box::new(envelope),
    })
}

fn execute_external_takeover_idempotent_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    req: ExternalTakeoverCommit,
) -> Result<(CommitOutcome, String, Vec<EventEnvelope>), DbError> {
    let cmd_id_str = cmd_id.to_string();
    {
        let mut stmt = tx
            .prepare_cached("SELECT result_seq FROM cmd_dedup_log WHERE client_cmd_id = ?1")
            .map_err(map_rusqlite_error)?;
        match stmt.query_row(params![cmd_id_str], |r| r.get::<_, i64>(0)) {
            Ok(seq) => {
                let existing_task_id: String = tx
                    .query_row(
                        "SELECT COALESCE(task_id, '') FROM event_log WHERE event_seq = ?1",
                        params![seq],
                        |r| r.get(0),
                    )
                    .unwrap_or_else(|_| req.task.task_id.clone());
                return Ok((
                    CommitOutcome::Duplicate {
                        result_seq: seq.max(0) as u64,
                    },
                    existing_task_id,
                    Vec::new(),
                ));
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }
    }

    let sp = tx.savepoint().map_err(map_rusqlite_error)?;

    // Single-writer dedup across concurrent desktop + mobile takeovers (`S-22` §4.2 row 2):
    // scan active non-terminal implementer sessions for matching `(harness, external_id)`.
    let existing_active: Option<(String, String, String, String)> = {
        let mut stmt = sp
            .prepare_cached(
                "SELECT t.task_id, t.project_id, s.session_id, s.lineage_bridge_json
                 FROM tasks t
                 JOIN sessions s ON s.task_id = t.task_id
                 WHERE t.status NOT IN ('completed', 'cancelled')
                   AND s.role_slot = 'implementer'
                   AND s.status != 'switched_out'
                 ORDER BY t.updated_at_ms DESC",
            )
            .map_err(map_rusqlite_error)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })
            .map_err(map_rusqlite_error)?;
        let mut matched = None;
        for row in rows.flatten() {
            if let Some(meta) = parse_external_takeover_meta_from_lineage(&row.3)
                && meta.harness == req.meta.harness
                && meta.external_id == req.meta.external_id
            {
                matched = Some(row);
                break;
            }
        }
        matched
    };

    if let Some((existing_tid, existing_pid, existing_sid, existing_lineage)) = existing_active {
        let prev_meta = parse_external_takeover_meta_from_lineage(&existing_lineage);
        if prev_meta.as_ref().is_some_and(|m| !m.released) {
            // Concurrent takeover on an already actively taken-over session -> single-winner convergence!
            let latest_seq: i64 = sp
                .query_row(
                    "SELECT COALESCE(MAX(event_seq), 0) FROM event_log WHERE task_id = ?1",
                    params![existing_tid],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            sp.execute(
                "INSERT INTO cmd_dedup_log(client_cmd_id, client_pubkey_hex, result_seq, applied_at_ms)
                 VALUES (?1, ?2, ?3, ?4)",
                params![cmd_id_str, client_pubkey, latest_seq, req.updated_at_ms],
            )
            .map_err(map_rusqlite_error)?;
            sp.commit().map_err(map_rusqlite_error)?;
            return Ok((
                CommitOutcome::Duplicate {
                    result_seq: latest_seq.max(0) as u64,
                },
                existing_tid,
                Vec::new(),
            ));
        }

        // Previously released -> re-takeover with byte-cursor delta catch-up (`released: false`)!
        let mut next_meta = req.meta.clone();
        next_meta.released = false;
        let patched_lineage = patch_lineage_json_field(
            &existing_lineage,
            "externalTakeover",
            Some(next_meta.to_json_value()),
        );
        sp.execute(
            "UPDATE sessions
             SET lineage_bridge_json = ?2, updated_at_ms = ?3
             WHERE session_id = ?1 AND status != 'switched_out'",
            params![existing_sid, patched_lineage, req.updated_at_ms],
        )
        .map_err(map_rusqlite_error)?;
        sp.execute(
            "UPDATE tasks SET updated_at_ms = ?2 WHERE task_id = ?1",
            params![existing_tid, req.updated_at_ms],
        )
        .map_err(map_rusqlite_error)?;

        let delta_items = u32::try_from(req.initial_entries.len()).unwrap_or(u32::MAX);
        let sync_env = insert_event_row(
            &sp,
            host_id,
            Some(existing_pid),
            Some(existing_tid.clone()),
            Some(existing_sid),
            req.updated_at_ms,
            Some(cmd_id),
            DomainEvent::ExternalSessionSynced {
                external_id: next_meta.external_id,
                harness: next_meta.harness,
                locked_by_external: false,
                delta_items,
                released: false,
                resume_command: Some(next_meta.resume_command),
                appended_entries: req.initial_entries,
            },
        )?;
        let seq_i64 = i64::try_from(sync_env.event_seq)
            .map_err(|_| DbError::InvalidArgument("event_seq exceeded i64::MAX".into()))?;
        sp.execute(
            "INSERT INTO cmd_dedup_log(client_cmd_id, client_pubkey_hex, result_seq, applied_at_ms)
             VALUES (?1, ?2, ?3, ?4)",
            params![cmd_id_str, client_pubkey, seq_i64, req.updated_at_ms],
        )
        .map_err(map_rusqlite_error)?;
        sp.commit().map_err(map_rusqlite_error)?;
        return Ok((
            CommitOutcome::Applied {
                envelope: Box::new(sync_env.clone()),
            },
            existing_tid,
            vec![sync_env],
        ));
    }

    // Brand-new takeover: optionally register local repo if not already present, create Task + Session.
    let mut envelopes = Vec::with_capacity(3);
    let mut task = req.task;
    if let Some(proj) = req.auto_register_project {
        let existing_proj_id: Option<String> = sp
            .query_row(
                "SELECT project_id FROM projects WHERE repo_path = ?1 LIMIT 1",
                params![proj.repo_path],
                |r| r.get(0),
            )
            .ok();
        if let Some(pid) = existing_proj_id {
            task.project_id = pid;
        } else {
            let safe_json = serde_json::to_string(&proj.safe_commands)
                .unwrap_or_else(|_| "[]".to_owned());
            let fallback_json = serde_json::to_string(&proj.fallback_chain)
                .unwrap_or_else(|_| "[]".to_owned());
            sp.execute(
                "INSERT INTO projects(
                    project_id, name, repo_path, github_repo, default_branch,
                    safe_commands_json, deploy_command, max_concurrent, fallback_chain_json, created_at_ms
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    proj.project_id,
                    proj.name,
                    proj.repo_path,
                    proj.github_repo,
                    proj.default_branch,
                    safe_json,
                    proj.deploy_command,
                    i64::from(proj.max_concurrent),
                    fallback_json,
                    proj.created_at_ms
                ],
            )
            .map_err(map_rusqlite_error)?;
            task.project_id = proj.project_id.clone();
            let proj_env = insert_event_row(
                &sp,
                host_id,
                Some(proj.project_id.clone()),
                None,
                None,
                req.updated_at_ms,
                Some(cmd_id),
                DomainEvent::ProjectRegistered { project: proj },
            )?;
            envelopes.push(proj_env);
        }
    }

    let mut meta = req.meta;
    meta.released = false;
    task.external_takeover = Some(Box::new(meta.to_public_info()));
    let triple_json = serde_json::to_string(&task.default_triple)
        .map_err(|e| DbError::WriteFailed(format!("serialize triple: {e}")))?;
    let trust_json = serde_json::to_string(&task.session_trust_rules)
        .unwrap_or_else(|_| "[]".to_owned());
    sp.execute(
        "INSERT INTO tasks(
            task_id, project_id, title, work_mode, branch_name, base_branch, worktree_path,
            status, last_turn_seq, permission_level, default_triple_json, disposal_policy,
            session_trust_rules_json, created_at_ms, updated_at_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        params![
            task.task_id,
            task.project_id,
            task.title,
            work_mode_str(task.work_mode),
            task.branch_name,
            task.base_branch,
            task.worktree_path,
            task_status_str(task.status),
            i64::from(task.last_turn_seq),
            permission_level_str(task.permission_level),
            triple_json,
            disposal_policy_str(task.disposal_policy),
            trust_json,
            task.created_at_ms,
            task.updated_at_ms
        ],
    )
    .map_err(map_rusqlite_error)?;

    let session_id = format!("sess-{}", Uuid::now_v7());
    let lineage_json = patch_lineage_json_field("{}", "externalTakeover", Some(meta.to_json_value()));
    sp.execute(
        "INSERT INTO sessions(
            session_id, task_id, role_slot, session_kind, harness, model_id, effort_level,
            channel_id, permission_level, external_thread_id, context_usage_pct,
            lineage_bridge_json, status, updated_at_ms
         ) VALUES (?1, ?2, 'implementer', 'external_takeover', ?3, ?4, ?5, ?6, ?7, ?8, 0.0, ?9, 'idle', ?10)",
        params![
            session_id,
            task.task_id,
            harness_kind_str(task.default_triple.harness),
            task.default_triple.model_id,
            effort_level_str(task.default_triple.effort),
            task.channel_id.as_deref().unwrap_or("default"),
            permission_level_str(task.permission_level),
            meta.external_id,
            lineage_json,
            req.updated_at_ms
        ],
    )
    .map_err(map_rusqlite_error)?;

    let created_env = insert_event_row(
        &sp,
        host_id,
        Some(task.project_id.clone()),
        Some(task.task_id.clone()),
        Some(session_id.clone()),
        req.updated_at_ms,
        Some(cmd_id),
        DomainEvent::TaskCreated { task: task.clone() },
    )?;
    envelopes.push(created_env);

    let delta_items = u32::try_from(req.initial_entries.len()).unwrap_or(u32::MAX);
    let sync_env = insert_event_row(
        &sp,
        host_id,
        Some(task.project_id.clone()),
        Some(task.task_id.clone()),
        Some(session_id),
        req.updated_at_ms,
        Some(cmd_id),
        DomainEvent::ExternalSessionSynced {
            external_id: meta.external_id,
            harness: meta.harness,
            locked_by_external: false,
            delta_items,
            released: false,
            resume_command: Some(meta.resume_command),
            appended_entries: req.initial_entries,
        },
    )?;
    envelopes.push(sync_env.clone());

    let seq_i64 = i64::try_from(sync_env.event_seq)
        .map_err(|_| DbError::InvalidArgument("event_seq exceeded i64::MAX".into()))?;
    sp.execute(
        "INSERT INTO cmd_dedup_log(client_cmd_id, client_pubkey_hex, result_seq, applied_at_ms)
         VALUES (?1, ?2, ?3, ?4)",
        params![cmd_id_str, client_pubkey, seq_i64, req.updated_at_ms],
    )
    .map_err(map_rusqlite_error)?;
    sp.commit().map_err(map_rusqlite_error)?;
    Ok((
        CommitOutcome::Applied {
            envelope: Box::new(sync_env),
        },
        task.task_id,
        envelopes,
    ))
}

fn execute_external_session_sync_idempotent_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    req: ExternalSessionSyncCommit,
) -> Result<CommitOutcome, DbError> {
    let cmd_id_str = cmd_id.to_string();
    {
        let mut stmt = tx
            .prepare_cached("SELECT result_seq FROM cmd_dedup_log WHERE client_cmd_id = ?1")
            .map_err(map_rusqlite_error)?;
        match stmt.query_row(params![cmd_id_str], |r| r.get::<_, i64>(0)) {
            Ok(seq) => {
                return Ok(CommitOutcome::Duplicate {
                    result_seq: seq.max(0) as u64,
                });
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }
    }

    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let project_id: Option<String> = sp
        .query_row(
            "SELECT project_id FROM tasks WHERE task_id = ?1",
            params![req.task_id],
            |r| r.get(0),
        )
        .ok();
    let active_row: Option<(String, String)> = sp
        .query_row(
            "SELECT session_id, lineage_bridge_json
             FROM sessions
             WHERE task_id = ?1 AND role_slot = 'implementer' AND status != 'switched_out'
             ORDER BY updated_at_ms DESC, session_id DESC
             LIMIT 1",
            params![req.task_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();

    let session_id = if let Some((sid, existing_json)) = active_row {
        let patched = patch_lineage_json_field(
            &existing_json,
            "externalTakeover",
            Some(req.meta.to_json_value()),
        );
        sp.execute(
            "UPDATE sessions
             SET lineage_bridge_json = ?2, updated_at_ms = ?3
             WHERE session_id = ?1 AND status != 'switched_out'",
            params![sid, patched, req.updated_at_ms],
        )
        .map_err(map_rusqlite_error)?;
        Some(sid)
    } else {
        None
    };

    sp.execute(
        "UPDATE tasks SET updated_at_ms = ?2 WHERE task_id = ?1",
        params![req.task_id, req.updated_at_ms],
    )
    .map_err(map_rusqlite_error)?;

    let delta_items = u32::try_from(req.appended_entries.len()).unwrap_or(u32::MAX);
    let envelope = insert_event_row(
        &sp,
        host_id,
        project_id,
        Some(req.task_id),
        session_id,
        req.updated_at_ms,
        Some(cmd_id),
        DomainEvent::ExternalSessionSynced {
            external_id: req.meta.external_id,
            harness: req.meta.harness,
            locked_by_external: req.locked_by_external,
            delta_items,
            released: req.meta.released,
            resume_command: Some(req.meta.resume_command),
            appended_entries: req.appended_entries,
        },
    )?;
    let seq_i64 = i64::try_from(envelope.event_seq)
        .map_err(|_| DbError::InvalidArgument("event_seq exceeded i64::MAX".into()))?;
    sp.execute(
        "INSERT INTO cmd_dedup_log(client_cmd_id, client_pubkey_hex, result_seq, applied_at_ms)
         VALUES (?1, ?2, ?3, ?4)",
        params![cmd_id_str, client_pubkey, seq_i64, req.updated_at_ms],
    )
    .map_err(map_rusqlite_error)?;
    sp.commit().map_err(map_rusqlite_error)?;
    Ok(CommitOutcome::Applied {
        envelope: Box::new(envelope),
    })
}

fn persist_goal_state_and_events_in_sp(
    sp: &rusqlite::Savepoint<'_>,
    host_id: &str,
    causality_cmd_id: Option<Uuid>,
    req: GoalControlCommit,
) -> Result<Vec<EventEnvelope>, DbError> {
    let task_meta: Option<(String, String)> = sp
        .query_row(
            "SELECT project_id, status FROM tasks WHERE task_id = ?1",
            params![req.task_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();
    let Some((project_id, prev_status_s)) = task_meta else {
        return Err(DbError::InvalidArgument(format!(
            "goal control target task '{}' not found",
            req.task_id
        )));
    };
    let prev_status = parse_task_status(&prev_status_s);
    if matches!(prev_status, TaskStatus::Completed | TaskStatus::Cancelled) {
        return Err(DbError::InvalidArgument(format!(
            "cannot mutate goal state on terminal task '{}'",
            req.task_id
        )));
    }
    let serialized_goal = serde_json::to_string(&req.goal_state)
        .map_err(|e| DbError::InvalidArgument(format!("serialize GoalStateSnapshot: {e}")))?;

    let mut envelopes = Vec::with_capacity(2);
    if let Some(next_status) = req.next_task_status
        && next_status != prev_status
    {
        sp.execute(
            "UPDATE tasks
             SET goal_contract_json = ?2, status = ?3, updated_at_ms = ?4
             WHERE task_id = ?1",
            params![
                req.task_id,
                serialized_goal,
                task_status_str(next_status),
                req.updated_at_ms
            ],
        )
        .map_err(map_rusqlite_error)?;
        let status_env = insert_event_row(
            sp,
            host_id,
            Some(project_id.clone()),
            Some(req.task_id.clone()),
            req.session_id.clone(),
            req.updated_at_ms,
            causality_cmd_id,
            DomainEvent::TaskStatusChanged {
                status: next_status,
                reason: req.status_change_reason.clone(),
            },
        )?;
        envelopes.push(status_env);
    } else {
        sp.execute(
            "UPDATE tasks
             SET goal_contract_json = ?2, updated_at_ms = ?3
             WHERE task_id = ?1",
            params![req.task_id, serialized_goal, req.updated_at_ms],
        )
        .map_err(map_rusqlite_error)?;
    }

    let locked_ac_count = u32::try_from(
        req.goal_state
            .contract
            .acceptance_criteria
            .iter()
            .filter(|ac| ac.locked)
            .count(),
    )
    .unwrap_or(u32::MAX);
    let total_ac_count =
        u32::try_from(req.goal_state.contract.acceptance_criteria.len()).unwrap_or(u32::MAX);

    let goal_env = insert_event_row(
        sp,
        host_id,
        Some(project_id),
        Some(req.task_id),
        req.session_id,
        req.updated_at_ms,
        causality_cmd_id,
        DomainEvent::GoalIterated {
            iteration: req.goal_state.current_iteration,
            verify_exit_code: req.goal_state.last_verify_exit_code,
            locked_ac_count,
            total_ac_count,
            rotated: req.rotated,
            verify_output_excerpt: req.goal_state.last_verify_output_excerpt.clone(),
            goal_state: Some(Box::new(req.goal_state)),
            circuit_broken: req.circuit_broken,
        },
    )?;
    envelopes.push(goal_env);
    Ok(envelopes)
}

fn execute_goal_control_idempotent_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    req: GoalControlCommit,
) -> Result<(CommitOutcome, Vec<EventEnvelope>), DbError> {
    let cmd_id_str = cmd_id.to_string();
    {
        let mut stmt = tx
            .prepare_cached("SELECT result_seq FROM cmd_dedup_log WHERE client_cmd_id = ?1")
            .map_err(map_rusqlite_error)?;
        match stmt.query_row(params![cmd_id_str], |r| r.get::<_, i64>(0)) {
            Ok(seq) => {
                return Ok((
                    CommitOutcome::Duplicate {
                        result_seq: seq.max(0) as u64,
                    },
                    Vec::new(),
                ));
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }
    }

    let updated_at_ms = req.updated_at_ms;
    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let envelopes = persist_goal_state_and_events_in_sp(&sp, host_id, Some(cmd_id), req)?;
    let Some(last_env) = envelopes.last().cloned() else {
        return Err(DbError::WriteFailed(
            "goal control commit produced no events".to_owned(),
        ));
    };
    let seq_i64 = i64::try_from(last_env.event_seq)
        .map_err(|_| DbError::InvalidArgument("event_seq exceeded i64::MAX".into()))?;
    sp.execute(
        "INSERT INTO cmd_dedup_log(client_cmd_id, client_pubkey_hex, result_seq, applied_at_ms)
         VALUES (?1, ?2, ?3, ?4)",
        params![cmd_id_str, client_pubkey, seq_i64, updated_at_ms],
    )
    .map_err(map_rusqlite_error)?;
    sp.commit().map_err(map_rusqlite_error)?;
    Ok((
        CommitOutcome::Applied {
            envelope: Box::new(last_env),
        },
        envelopes,
    ))
}

fn execute_goal_settlement_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    req: GoalControlCommit,
) -> Result<Vec<EventEnvelope>, DbError> {
    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let envelopes = persist_goal_state_and_events_in_sp(&sp, host_id, None, req)?;
    sp.commit().map_err(map_rusqlite_error)?;
    Ok(envelopes)
}

fn execute_plan_submitted_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    req: PlanSubmitCommit,
) -> Result<Vec<EventEnvelope>, DbError> {
    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let task_meta: Option<(String, String, Option<String>)> = sp
        .query_row(
            "SELECT project_id, status, team_template_json FROM tasks WHERE task_id = ?1",
            params![req.task_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .ok();
    let Some((project_id, prev_status_s, raw_orch)) = task_meta else {
        return Err(DbError::InvalidArgument(format!(
            "submit_plan target task '{}' not found",
            req.task_id
        )));
    };
    let prev_status = parse_task_status(&prev_status_s);
    if matches!(prev_status, TaskStatus::Completed | TaskStatus::Cancelled) {
        return Err(DbError::InvalidArgument(format!(
            "cannot submit plan on terminal task '{}'",
            req.task_id
        )));
    }

    let mut orch = parse_orchestration_state(raw_orch.as_deref());
    if let Some(prev_plan) = orch.active_plan.take()
        && prev_plan.plan_id != req.plan.plan_id
    {
        orch.plan_history.push(prev_plan);
        if orch.plan_history.len() > 32 {
            let drain_count = orch.plan_history.len() - 32;
            orch.plan_history.drain(0..drain_count);
        }
    }
    orch.active_plan = Some(req.plan.clone());
    let serialized_orch = serde_json::to_string(&orch)
        .map_err(|e| DbError::InvalidArgument(format!("serialize StoredTaskOrchestrationState: {e}")))?;

    sp.execute(
        "UPDATE tasks
         SET team_template_json = ?2, status = ?3, updated_at_ms = ?4
         WHERE task_id = ?1",
        params![
            req.task_id,
            serialized_orch,
            task_status_str(TaskStatus::AwaitingApproval),
            req.updated_at_ms
        ],
    )
    .map_err(map_rusqlite_error)?;

    let mut envelopes = Vec::with_capacity(2);
    let plan_env = insert_event_row(
        &sp,
        host_id,
        Some(project_id.clone()),
        Some(req.task_id.clone()),
        req.session_id.clone(),
        req.updated_at_ms,
        None,
        DomainEvent::PlanSubmitted {
            plan_id: req.plan.plan_id.clone(),
            steps_json: req.steps_json,
            summary: req.plan.summary.clone(),
            plan: Some(Box::new(req.plan)),
        },
    )?;
    envelopes.push(plan_env);

    if prev_status != TaskStatus::AwaitingApproval {
        let status_env = insert_event_row(
            &sp,
            host_id,
            Some(project_id),
            Some(req.task_id),
            req.session_id,
            req.updated_at_ms,
            None,
            DomainEvent::TaskStatusChanged {
                status: TaskStatus::AwaitingApproval,
                reason: Some("编排者已提交 DAG 执行计划，等待人工确认".to_owned()),
            },
        )?;
        envelopes.push(status_env);
    }
    sp.commit().map_err(map_rusqlite_error)?;
    Ok(envelopes)
}

fn execute_plan_decision_idempotent_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    req: PlanDecisionCommit,
) -> Result<PlanDecisionOutcome, DbError> {
    let cmd_id_str = cmd_id.to_string();
    {
        let mut stmt = tx
            .prepare_cached("SELECT result_seq FROM cmd_dedup_log WHERE client_cmd_id = ?1")
            .map_err(map_rusqlite_error)?;
        match stmt.query_row(params![cmd_id_str], |r| r.get::<_, i64>(0)) {
            Ok(seq) => {
                return Ok(PlanDecisionOutcome::Duplicate {
                    result_seq: seq.max(0) as u64,
                });
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }
    }

    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let found_row: Option<(String, String, String, StoredTaskOrchestrationState, bool)> = {
        let mut stmt = sp
            .prepare_cached(
                "SELECT task_id, project_id, status, team_template_json
                 FROM tasks
                 WHERE team_template_json IS NOT NULL",
            )
            .map_err(map_rusqlite_error)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            })
            .map_err(map_rusqlite_error)?;
        let mut matched = None;
        for row in rows {
            let (tid, pid, st, raw) = row.map_err(map_rusqlite_error)?;
            let orch = parse_orchestration_state(raw.as_deref());
            if orch
                .active_plan
                .as_ref()
                .is_some_and(|p| p.plan_id == req.plan_id)
            {
                matched = Some((tid, pid, st, orch, true));
                break;
            }
            if orch.plan_history.iter().any(|p| p.plan_id == req.plan_id) {
                matched = Some((tid, pid, st, orch, false));
                break;
            }
        }
        matched
    };

    let Some((task_id, project_id, prev_status_s, mut orch, is_active_plan)) = found_row else {
        return Ok(PlanDecisionOutcome::NotFound);
    };
    let prev_status = parse_task_status(&prev_status_s);
    if matches!(prev_status, TaskStatus::Completed | TaskStatus::Cancelled) {
        return Ok(PlanDecisionOutcome::TaskTerminal { task_id });
    }

    if !is_active_plan {
        if let Some(past) = orch
            .plan_history
            .into_iter()
            .find(|p| p.plan_id == req.plan_id)
        {
            return Ok(PlanDecisionOutcome::AlreadyDecided {
                task_id,
                plan: Box::new(past),
            });
        }
        return Ok(PlanDecisionOutcome::NotFound);
    }

    let Some(mut plan) = orch.active_plan.take() else {
        return Ok(PlanDecisionOutcome::NotFound);
    };
    if plan.status != PlanDecisionStatus::PendingApproval {
        return Ok(PlanDecisionOutcome::AlreadyDecided {
            task_id,
            plan: Box::new(plan),
        });
    }

    plan.status = if req.approved {
        PlanDecisionStatus::Approved
    } else {
        PlanDecisionStatus::RevisionRequested
    };
    plan.feedback = req.feedback.clone();
    plan.decided_by = Some(req.decided_by.clone());
    plan.decided_at_ms = Some(req.decided_at_ms);
    orch.active_plan = Some(plan.clone());

    let serialized_orch = serde_json::to_string(&orch)
        .map_err(|e| DbError::InvalidArgument(format!("serialize StoredTaskOrchestrationState: {e}")))?;
    let next_status = if req.approved {
        TaskStatus::Running
    } else {
        TaskStatus::Planning
    };
    let status_reason = if req.approved {
        format!("已由 {} 批准执行计划并恢复推进", req.decided_by)
    } else {
        format!("已由 {} 附修改意见退回编排者重排计划", req.decided_by)
    };

    sp.execute(
        "UPDATE tasks
         SET team_template_json = ?2, status = ?3, updated_at_ms = ?4
         WHERE task_id = ?1",
        params![
            task_id,
            serialized_orch,
            task_status_str(next_status),
            req.decided_at_ms
        ],
    )
    .map_err(map_rusqlite_error)?;

    let mut envelopes = Vec::with_capacity(2);
    let decided_env = insert_event_row(
        &sp,
        host_id,
        Some(project_id.clone()),
        Some(task_id.clone()),
        None,
        req.decided_at_ms,
        Some(cmd_id),
        DomainEvent::PlanDecided {
            plan_id: plan.plan_id.clone(),
            approved: req.approved,
            feedback: req.feedback,
            decided_by: Some(req.decided_by),
        },
    )?;
    envelopes.push(decided_env);

    if prev_status != next_status {
        let status_env = insert_event_row(
            &sp,
            host_id,
            Some(project_id),
            Some(task_id.clone()),
            None,
            req.decided_at_ms,
            Some(cmd_id),
            DomainEvent::TaskStatusChanged {
                status: next_status,
                reason: Some(status_reason),
            },
        )?;
        envelopes.push(status_env);
    }

    let Some(last_env) = envelopes.last() else {
        return Err(DbError::WriteFailed(
            "plan decision commit produced no events".to_owned(),
        ));
    };
    let seq_i64 = i64::try_from(last_env.event_seq)
        .map_err(|_| DbError::InvalidArgument("event_seq exceeded i64::MAX".into()))?;
    sp.execute(
        "INSERT INTO cmd_dedup_log(client_cmd_id, client_pubkey_hex, result_seq, applied_at_ms)
         VALUES (?1, ?2, ?3, ?4)",
        params![cmd_id_str, client_pubkey, seq_i64, req.decided_at_ms],
    )
    .map_err(map_rusqlite_error)?;
    sp.commit().map_err(map_rusqlite_error)?;

    Ok(PlanDecisionOutcome::Applied {
        task_id,
        plan: Box::new(plan),
        envelopes,
    })
}

fn parse_team_template_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<TeamTemplateDto> {
    let bindings_raw: String = row.get(2)?;
    let bindings: Vec<RoleSlotBinding> = serde_json::from_str(&bindings_raw).unwrap_or_default();
    let is_builtin_i64: i64 = row.get(3)?;
    Ok(TeamTemplateDto {
        template_id: row.get(0)?,
        name: row.get(1)?,
        bindings,
        is_builtin: is_builtin_i64 != 0,
        updated_at_ms: row.get(4)?,
    })
}

fn load_all_team_templates_conn(conn: &Connection) -> Result<Vec<TeamTemplateDto>, DbError> {
    let mut stmt = conn
        .prepare_cached(
            "SELECT template_id, name, bindings_json, is_builtin, updated_at_ms
             FROM team_templates
             ORDER BY is_builtin DESC, updated_at_ms DESC, template_id ASC",
        )
        .map_err(map_rusqlite_error)?;
    let rows = stmt
        .query_map([], parse_team_template_row)
        .map_err(map_rusqlite_error)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(map_rusqlite_error)?);
    }
    Ok(out)
}

fn execute_upsert_team_template_idempotent_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    mut template: TeamTemplateDto,
    now_ms: i64,
) -> Result<(CommitOutcome, Vec<TeamTemplateDto>), DbError> {
    let cmd_id_str = cmd_id.to_string();
    {
        let mut stmt = tx
            .prepare_cached("SELECT result_seq FROM cmd_dedup_log WHERE client_cmd_id = ?1")
            .map_err(map_rusqlite_error)?;
        match stmt.query_row(params![cmd_id_str], |r| r.get::<_, i64>(0)) {
            Ok(seq) => {
                let templates = load_all_team_templates_conn(tx)?;
                return Ok((
                    CommitOutcome::Duplicate {
                        result_seq: seq.max(0) as u64,
                    },
                    templates,
                ));
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }
    }

    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let existing_builtin: Option<i64> = match sp.query_row(
        "SELECT is_builtin FROM team_templates WHERE template_id = ?1",
        params![template.template_id],
        |r| r.get(0),
    ) {
        Ok(v) => Some(v),
        Err(rusqlite::Error::QueryReturnedNoRows) => None,
        Err(e) => return Err(map_rusqlite_error(e)),
    };
    if existing_builtin.is_some_and(|v| v != 0) {
        return Err(DbError::InvalidArgument(
            "BUILTIN_TEMPLATE_IMMUTABLE".to_owned(),
        ));
    }

    template.is_builtin = false;
    template.updated_at_ms = now_ms;
    let bindings_json = serde_json::to_string(&template.bindings)
        .map_err(|e| DbError::InvalidArgument(format!("serialize template bindings: {e}")))?;

    sp.execute(
        "INSERT INTO team_templates(template_id, name, bindings_json, is_builtin, updated_at_ms)
         VALUES (?1, ?2, ?3, 0, ?4)
         ON CONFLICT(template_id) DO UPDATE SET
           name = excluded.name,
           bindings_json = excluded.bindings_json,
           updated_at_ms = excluded.updated_at_ms
         WHERE team_templates.is_builtin = 0",
        params![template.template_id, template.name, bindings_json, now_ms],
    )
    .map_err(map_rusqlite_error)?;

    let templates = load_all_team_templates_conn(&sp)?;
    let envelope = insert_event_row(
        &sp,
        host_id,
        None,
        None,
        None,
        now_ms,
        Some(cmd_id),
        DomainEvent::TeamTemplatesUpdated {
            templates: templates.clone(),
        },
    )?;
    let seq_i64 = i64::try_from(envelope.event_seq)
        .map_err(|_| DbError::InvalidArgument("event_seq exceeded i64::MAX".into()))?;
    sp.execute(
        "INSERT INTO cmd_dedup_log(client_cmd_id, client_pubkey_hex, result_seq, applied_at_ms)
         VALUES (?1, ?2, ?3, ?4)",
        params![cmd_id_str, client_pubkey, seq_i64, now_ms],
    )
    .map_err(map_rusqlite_error)?;
    sp.commit().map_err(map_rusqlite_error)?;
    Ok((
        CommitOutcome::Applied {
            envelope: Box::new(envelope),
        },
        templates,
    ))
}

fn execute_delete_team_template_idempotent_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    template_id: String,
    now_ms: i64,
) -> Result<DeleteTeamTemplateOutcome, DbError> {
    let cmd_id_str = cmd_id.to_string();
    {
        let mut stmt = tx
            .prepare_cached("SELECT result_seq FROM cmd_dedup_log WHERE client_cmd_id = ?1")
            .map_err(map_rusqlite_error)?;
        match stmt.query_row(params![cmd_id_str], |r| r.get::<_, i64>(0)) {
            Ok(seq) => {
                return Ok(DeleteTeamTemplateOutcome::Duplicate {
                    result_seq: seq.max(0) as u64,
                });
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }
    }

    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let existing_builtin: Option<i64> = match sp.query_row(
        "SELECT is_builtin FROM team_templates WHERE template_id = ?1",
        params![template_id],
        |r| r.get(0),
    ) {
        Ok(v) => Some(v),
        Err(rusqlite::Error::QueryReturnedNoRows) => None,
        Err(e) => return Err(map_rusqlite_error(e)),
    };
    let Some(is_builtin) = existing_builtin else {
        return Ok(DeleteTeamTemplateOutcome::NotFound);
    };
    if is_builtin != 0 {
        return Ok(DeleteTeamTemplateOutcome::BuiltinImmutable);
    }

    sp.execute(
        "DELETE FROM team_templates WHERE template_id = ?1 AND is_builtin = 0",
        params![template_id],
    )
    .map_err(map_rusqlite_error)?;

    let templates = load_all_team_templates_conn(&sp)?;
    let envelope = insert_event_row(
        &sp,
        host_id,
        None,
        None,
        None,
        now_ms,
        Some(cmd_id),
        DomainEvent::TeamTemplatesUpdated {
            templates: templates.clone(),
        },
    )?;
    let seq_i64 = i64::try_from(envelope.event_seq)
        .map_err(|_| DbError::InvalidArgument("event_seq exceeded i64::MAX".into()))?;
    sp.execute(
        "INSERT INTO cmd_dedup_log(client_cmd_id, client_pubkey_hex, result_seq, applied_at_ms)
         VALUES (?1, ?2, ?3, ?4)",
        params![cmd_id_str, client_pubkey, seq_i64, now_ms],
    )
    .map_err(map_rusqlite_error)?;
    sp.commit().map_err(map_rusqlite_error)?;

    Ok(DeleteTeamTemplateOutcome::Applied {
        envelope: Box::new(envelope),
        templates,
    })
}

fn execute_team_topology_update_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    req: TeamTopologyCommit,
) -> Result<(TaskTeamTopologySnapshot, Vec<EventEnvelope>), DbError> {
    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let task_meta: Option<(String, String, Option<String>)> = sp
        .query_row(
            "SELECT project_id, status, team_template_json FROM tasks WHERE task_id = ?1",
            params![req.task_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .ok();
    let Some((project_id, prev_status_s, raw_orch)) = task_meta else {
        return Err(DbError::InvalidArgument(format!(
            "team topology target task '{}' not found",
            req.task_id
        )));
    };
    let prev_status = parse_task_status(&prev_status_s);
    let mut orch = parse_orchestration_state(raw_orch.as_deref());
    if orch.template.is_none()
        && let Some(tpl) = req.template_fallback
    {
        orch.template_id = Some(tpl.template_id.clone());
        orch.template = Some(tpl);
    }
    if let Some(roles) = req.roles {
        orch.roles = roles;
    }
    for sub in req.upsert_subtasks {
        if let Some(slot) = orch
            .subtasks
            .iter_mut()
            .find(|existing| existing.subtask_id == sub.subtask_id)
        {
            *slot = sub;
        } else {
            orch.subtasks.push(sub);
        }
    }
    if !req.step_status_updates.is_empty()
        && let Some(ref mut plan) = orch.active_plan
    {
        for (step_no, next_step_status) in req.step_status_updates {
            if let Some(step) = plan.steps.iter_mut().find(|s| s.step_no == step_no) {
                step.status = next_step_status;
            }
        }
    }

    if let Some(supervisor) = req.supervisor {
        orch.supervisor = Some(supervisor);
    }

    let topology = orch.to_topology_snapshot().unwrap_or_else(|| {
        TaskTeamTopologySnapshot {
            template_id: orch
                .template_id
                .clone()
                .unwrap_or_else(|| "custom".to_owned()),
            template_name: "Team".to_owned(),
            roles: orch.roles.clone(),
            subtasks: orch.subtasks.clone(),
            agents_md_proposals: orch.agents_md_proposals.clone(),
            supervisor: orch.supervisor.clone(),
        }
    });
    let serialized_orch = serde_json::to_string(&orch).map_err(|e| {
        DbError::InvalidArgument(format!("serialize StoredTaskOrchestrationState: {e}"))
    })?;

    let mut envelopes = Vec::with_capacity(2);
    if let Some((next_status, reason)) = req.next_task_status {
        sp.execute(
            "UPDATE tasks
             SET team_template_json = ?2, status = ?3, updated_at_ms = ?4
             WHERE task_id = ?1",
            params![
                req.task_id,
                serialized_orch,
                task_status_str(next_status),
                req.updated_at_ms
            ],
        )
        .map_err(map_rusqlite_error)?;
        let topo_env = insert_event_row(
            &sp,
            host_id,
            Some(project_id.clone()),
            Some(req.task_id.clone()),
            req.session_id.clone(),
            req.updated_at_ms,
            None,
            DomainEvent::TeamTopologyUpdated {
                topology: Box::new(topology.clone()),
            },
        )?;
        envelopes.push(topo_env);
        if prev_status != next_status {
            let st_env = insert_event_row(
                &sp,
                host_id,
                Some(project_id),
                Some(req.task_id),
                req.session_id,
                req.updated_at_ms,
                None,
                DomainEvent::TaskStatusChanged {
                    status: next_status,
                    reason: Some(reason),
                },
            )?;
            envelopes.push(st_env);
        }
    } else {
        sp.execute(
            "UPDATE tasks
             SET team_template_json = ?2, updated_at_ms = ?3
             WHERE task_id = ?1",
            params![req.task_id, serialized_orch, req.updated_at_ms],
        )
        .map_err(map_rusqlite_error)?;
        let topo_env = insert_event_row(
            &sp,
            host_id,
            Some(project_id),
            Some(req.task_id),
            req.session_id,
            req.updated_at_ms,
            None,
            DomainEvent::TeamTopologyUpdated {
                topology: Box::new(topology.clone()),
            },
        )?;
        envelopes.push(topo_env);
    }
    sp.commit().map_err(map_rusqlite_error)?;
    Ok((topology, envelopes))
}

fn execute_agents_md_proposal_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    task_id: String,
    session_id: Option<String>,
    proposal: AgentsMdSyncProposalDto,
    now_ms: i64,
) -> Result<Vec<EventEnvelope>, DbError> {
    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let task_meta: Option<(String, String, Option<String>)> = sp
        .query_row(
            "SELECT project_id, status, team_template_json FROM tasks WHERE task_id = ?1",
            params![task_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .ok();
    let Some((project_id, prev_status_s, raw_orch)) = task_meta else {
        return Err(DbError::InvalidArgument(format!(
            "propose_agents_md_sync target task '{task_id}' not found"
        )));
    };
    let prev_status = parse_task_status(&prev_status_s);
    if matches!(prev_status, TaskStatus::Completed | TaskStatus::Cancelled) {
        return Err(DbError::InvalidArgument(format!(
            "cannot propose AGENTS.md sync on terminal task '{task_id}'"
        )));
    }
    let mut orch = parse_orchestration_state(raw_orch.as_deref());
    if let Some(existing) = orch
        .agents_md_proposals
        .iter_mut()
        .find(|p| p.proposal_id == proposal.proposal_id)
    {
        *existing = proposal.clone();
    } else {
        orch.agents_md_proposals.push(proposal.clone());
    }
    let serialized_orch = serde_json::to_string(&orch).map_err(|e| {
        DbError::InvalidArgument(format!("serialize StoredTaskOrchestrationState: {e}"))
    })?;
    sp.execute(
        "UPDATE tasks SET team_template_json = ?2, updated_at_ms = ?3 WHERE task_id = ?1",
        params![task_id, serialized_orch, now_ms],
    )
    .map_err(map_rusqlite_error)?;
    let env = insert_event_row(
        &sp,
        host_id,
        Some(project_id),
        Some(task_id),
        session_id,
        now_ms,
        None,
        DomainEvent::AgentsMdSyncProposed {
            proposal: Box::new(proposal),
        },
    )?;
    sp.commit().map_err(map_rusqlite_error)?;
    Ok(vec![env])
}

fn execute_agents_md_decision_idempotent_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    req: AgentsMdDecisionCommit,
) -> Result<AgentsMdDecisionOutcome, DbError> {
    let cmd_id_str = cmd_id.to_string();
    {
        let mut stmt = tx
            .prepare_cached("SELECT result_seq FROM cmd_dedup_log WHERE client_cmd_id = ?1")
            .map_err(map_rusqlite_error)?;
        match stmt.query_row(params![cmd_id_str], |r| r.get::<_, i64>(0)) {
            Ok(seq) => {
                return Ok(AgentsMdDecisionOutcome::Duplicate {
                    result_seq: seq.max(0) as u64,
                });
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }
    }

    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let task_meta: Option<(String, String, Option<String>)> = sp
        .query_row(
            "SELECT project_id, status, team_template_json FROM tasks WHERE task_id = ?1",
            params![req.task_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .ok();
    let Some((project_id, prev_status_s, raw_orch)) = task_meta else {
        return Ok(AgentsMdDecisionOutcome::NotFound);
    };
    let prev_status = parse_task_status(&prev_status_s);
    if matches!(prev_status, TaskStatus::Completed | TaskStatus::Cancelled) {
        return Ok(AgentsMdDecisionOutcome::TaskTerminal);
    }

    let mut orch = parse_orchestration_state(raw_orch.as_deref());
    let Some(pos) = orch
        .agents_md_proposals
        .iter()
        .position(|p| p.proposal_id == req.proposal_id)
    else {
        return Ok(AgentsMdDecisionOutcome::NotFound);
    };
    if orch.agents_md_proposals[pos].status != PlanDecisionStatus::PendingApproval {
        return Ok(AgentsMdDecisionOutcome::AlreadyDecided {
            proposal: Box::new(orch.agents_md_proposals[pos].clone()),
        });
    }

    orch.agents_md_proposals[pos].status = if req.approved {
        PlanDecisionStatus::Approved
    } else {
        PlanDecisionStatus::RevisionRequested
    };
    orch.agents_md_proposals[pos].decided_by = Some(req.decided_by.clone());
    let updated_proposal = orch.agents_md_proposals[pos].clone();
    let topology = orch.to_topology_snapshot().map(Box::new);

    let serialized_orch = serde_json::to_string(&orch).map_err(|e| {
        DbError::InvalidArgument(format!("serialize StoredTaskOrchestrationState: {e}"))
    })?;
    sp.execute(
        "UPDATE tasks SET team_template_json = ?2, updated_at_ms = ?3 WHERE task_id = ?1",
        params![req.task_id, serialized_orch, req.decided_at_ms],
    )
    .map_err(map_rusqlite_error)?;

    let env = insert_event_row(
        &sp,
        host_id,
        Some(project_id),
        Some(req.task_id),
        None,
        req.decided_at_ms,
        Some(cmd_id),
        DomainEvent::AgentsMdSyncDecided {
            proposal_id: req.proposal_id,
            approved: req.approved,
            decided_by: Some(req.decided_by),
        },
    )?;
    let seq_i64 = i64::try_from(env.event_seq)
        .map_err(|_| DbError::InvalidArgument("event_seq exceeded i64::MAX".into()))?;
    sp.execute(
        "INSERT INTO cmd_dedup_log(client_cmd_id, client_pubkey_hex, result_seq, applied_at_ms)
         VALUES (?1, ?2, ?3, ?4)",
        params![cmd_id_str, client_pubkey, seq_i64, req.decided_at_ms],
    )
    .map_err(map_rusqlite_error)?;
    sp.commit().map_err(map_rusqlite_error)?;

    Ok(AgentsMdDecisionOutcome::Applied {
        proposal: Box::new(updated_proposal),
        topology,
        envelopes: vec![env],
    })
}

const MAX_SUPERVISOR_NOTES_WINDOW: usize = 200;
const MAX_ESCALATION_HISTORY_WINDOW: usize = 64;

fn execute_supervisor_patrol_event_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    mut req: SupervisorPatrolCommit,
) -> Result<
    (
        SupervisorStatusSnapshot,
        TaskTeamTopologySnapshot,
        Vec<EventEnvelope>,
    ),
    DbError,
> {
    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let task_meta: Option<(String, Option<String>)> = sp
        .query_row(
            "SELECT project_id, team_template_json FROM tasks WHERE task_id = ?1",
            params![req.task_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();
    let Some((project_id, raw_orch)) = task_meta else {
        return Err(DbError::InvalidArgument(format!(
            "supervisor patrol target task '{}' not found",
            req.task_id
        )));
    };

    let mut orch = parse_orchestration_state(raw_orch.as_deref());
    if orch.template.is_none()
        && let Some(tpl) = req.template_fallback
    {
        orch.template_id = Some(tpl.template_id.clone());
        orch.template = Some(tpl);
    }
    if let Some(role_row) = req.role_update {
        if let Some(existing) = orch.roles.iter_mut().find(|r| r.role == role_row.role) {
            *existing = role_row;
        } else {
            orch.roles.push(role_row);
        }
    }

    // Cap `recent_notes` to the latest 200 entries (`S-26` §五).
    if req.supervisor.recent_notes.len() > MAX_SUPERVISOR_NOTES_WINDOW {
        let excess = req.supervisor.recent_notes.len() - MAX_SUPERVISOR_NOTES_WINDOW;
        req.supervisor.recent_notes.drain(0..excess);
    }

    // Track escalations in bounded `escalation_history` for `FD-6` offline causality guard.
    if let Some(ref active_esc) = req.supervisor.active_escalation {
        if let Some(slot) = orch
            .escalation_history
            .iter_mut()
            .find(|e| e.escalation_id == active_esc.escalation_id)
        {
            *slot = active_esc.clone();
        } else {
            orch.escalation_history.push(active_esc.clone());
            if orch.escalation_history.len() > MAX_ESCALATION_HISTORY_WINDOW {
                let excess = orch.escalation_history.len() - MAX_ESCALATION_HISTORY_WINDOW;
                orch.escalation_history.drain(0..excess);
            }
        }
    }

    let mut envelopes = Vec::with_capacity(2);
    if let Some((trigger, note, escalated, escalation)) = req.emit_note {
        let note_env = insert_event_row(
            &sp,
            host_id,
            Some(project_id.clone()),
            Some(req.task_id.clone()),
            req.session_id.clone(),
            req.updated_at_ms,
            None,
            DomainEvent::SupervisorNoted {
                trigger,
                note,
                escalated,
                escalation,
            },
        )?;
        envelopes.push(note_env);
    }

    orch.supervisor = Some(req.supervisor.clone());
    let topology = orch.to_topology_snapshot().unwrap_or_else(|| {
        TaskTeamTopologySnapshot {
            template_id: orch
                .template_id
                .clone()
                .unwrap_or_else(|| cc_protocol::BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID.to_owned()),
            template_name: "旗舰 5 角色团队".to_owned(),
            roles: orch.roles.clone(),
            subtasks: orch.subtasks.clone(),
            agents_md_proposals: orch.agents_md_proposals.clone(),
            supervisor: orch.supervisor.clone(),
        }
    });

    let serialized_orch = serde_json::to_string(&orch).map_err(|e| {
        DbError::InvalidArgument(format!("serialize StoredTaskOrchestrationState: {e}"))
    })?;
    sp.execute(
        "UPDATE tasks SET team_template_json = ?2, updated_at_ms = ?3 WHERE task_id = ?1",
        params![req.task_id, serialized_orch, req.updated_at_ms],
    )
    .map_err(map_rusqlite_error)?;

    let topo_env = insert_event_row(
        &sp,
        host_id,
        Some(project_id),
        Some(req.task_id),
        req.session_id,
        req.updated_at_ms,
        None,
        DomainEvent::TeamTopologyUpdated {
            topology: Box::new(topology.clone()),
        },
    )?;
    envelopes.push(topo_env);

    sp.commit().map_err(map_rusqlite_error)?;
    Ok((req.supervisor, topology, envelopes))
}

fn execute_resolve_supervisor_escalation_idempotent_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    req: ResolveSupervisorEscalationCommit,
) -> Result<ResolveSupervisorEscalationOutcome, DbError> {
    let cmd_id_str = cmd_id.to_string();
    {
        let mut stmt = tx
            .prepare_cached("SELECT result_seq FROM cmd_dedup_log WHERE client_cmd_id = ?1")
            .map_err(map_rusqlite_error)?;
        match stmt.query_row(params![cmd_id_str], |r| r.get::<_, i64>(0)) {
            Ok(seq) => {
                return Ok(ResolveSupervisorEscalationOutcome::Duplicate {
                    result_seq: seq.max(0) as u64,
                });
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }
    }

    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let task_meta: Option<(String, String, Option<String>)> = sp
        .query_row(
            "SELECT project_id, status, team_template_json FROM tasks WHERE task_id = ?1",
            params![req.task_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .ok();
    let Some((project_id, prev_status_s, raw_orch)) = task_meta else {
        return Ok(ResolveSupervisorEscalationOutcome::NotFound);
    };
    let prev_status = parse_task_status(&prev_status_s);
    if matches!(prev_status, TaskStatus::Completed | TaskStatus::Cancelled) {
        return Ok(ResolveSupervisorEscalationOutcome::TaskTerminal);
    }

    let mut orch = parse_orchestration_state(raw_orch.as_deref());
    let active_matches = orch
        .supervisor
        .as_ref()
        .and_then(|s| s.active_escalation.as_ref())
        .is_some_and(|e| e.escalation_id == req.escalation_id);

    if active_matches {
        let already_ack = orch
            .supervisor
            .as_ref()
            .and_then(|s| s.active_escalation.as_ref())
            .is_some_and(|e| e.acknowledged);
        if already_ack {
            let esc = orch
                .supervisor
                .as_ref()
                .and_then(|s| s.active_escalation.clone())
                .ok_or_else(|| DbError::Corrupted("missing active escalation".into()))?;
            let topology = orch.to_topology_snapshot().map(Box::new);
            return Ok(ResolveSupervisorEscalationOutcome::AlreadyResolved {
                escalation: Box::new(esc),
                topology,
            });
        }
    } else if let Some(hist) = orch
        .escalation_history
        .iter()
        .find(|e| e.escalation_id == req.escalation_id)
        .cloned()
    {
        if hist.acknowledged {
            let topology = orch.to_topology_snapshot().map(Box::new);
            return Ok(ResolveSupervisorEscalationOutcome::AlreadyResolved {
                escalation: Box::new(hist),
                topology,
            });
        }
    } else {
        return Ok(ResolveSupervisorEscalationOutcome::NotFound);
    }

    let mut updated_esc: Option<SupervisorEscalationDto> = None;
    if let Some(sup) = orch.supervisor.as_mut()
        && let Some(active) = sup.active_escalation.as_mut()
        && active.escalation_id == req.escalation_id
    {
        active.acknowledged = true;
        updated_esc = Some(active.clone());
    }
    if let Some(hist) = orch
        .escalation_history
        .iter_mut()
        .find(|e| e.escalation_id == req.escalation_id)
    {
        hist.acknowledged = true;
        if updated_esc.is_none() {
            updated_esc = Some(hist.clone());
        }
    }
    let Some(resolved_esc) = updated_esc else {
        return Ok(ResolveSupervisorEscalationOutcome::NotFound);
    };

    let topology = orch.to_topology_snapshot().unwrap_or_else(|| {
        TaskTeamTopologySnapshot {
            template_id: orch
                .template_id
                .clone()
                .unwrap_or_else(|| cc_protocol::BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID.to_owned()),
            template_name: "旗舰 5 角色团队".to_owned(),
            roles: orch.roles.clone(),
            subtasks: orch.subtasks.clone(),
            agents_md_proposals: orch.agents_md_proposals.clone(),
            supervisor: orch.supervisor.clone(),
        }
    });
    let serialized_orch = serde_json::to_string(&orch).map_err(|e| {
        DbError::InvalidArgument(format!("serialize StoredTaskOrchestrationState: {e}"))
    })?;

    let mut envelopes = Vec::with_capacity(2);
    if req.pause_task {
        sp.execute(
            "UPDATE tasks SET team_template_json = ?2, status = 'paused_standby', updated_at_ms = ?3 WHERE task_id = ?1",
            params![req.task_id, serialized_orch, req.resolved_at_ms],
        )
        .map_err(map_rusqlite_error)?;
    } else {
        sp.execute(
            "UPDATE tasks SET team_template_json = ?2, updated_at_ms = ?3 WHERE task_id = ?1",
            params![req.task_id, serialized_orch, req.resolved_at_ms],
        )
        .map_err(map_rusqlite_error)?;
    }

    let topo_env = insert_event_row(
        &sp,
        host_id,
        Some(project_id.clone()),
        Some(req.task_id.clone()),
        None,
        req.resolved_at_ms,
        Some(cmd_id),
        DomainEvent::TeamTopologyUpdated {
            topology: Box::new(topology.clone()),
        },
    )?;
    let dedup_seq = i64::try_from(topo_env.event_seq)
        .map_err(|_| DbError::InvalidArgument("event_seq exceeded i64::MAX".into()))?;
    envelopes.push(topo_env);

    if req.pause_task && prev_status != TaskStatus::PausedStandby {
        let status_env = insert_event_row(
            &sp,
            host_id,
            Some(project_id),
            Some(req.task_id),
            None,
            req.resolved_at_ms,
            Some(cmd_id),
            DomainEvent::TaskStatusChanged {
                status: TaskStatus::PausedStandby,
                reason: Some("已响应监督升级告警并暂停任务等待人工介入".to_owned()),
            },
        )?;
        envelopes.push(status_env);
    }

    sp.execute(
        "INSERT INTO cmd_dedup_log(client_cmd_id, client_pubkey_hex, result_seq, applied_at_ms)
         VALUES (?1, ?2, ?3, ?4)",
        params![cmd_id_str, client_pubkey, dedup_seq, req.resolved_at_ms],
    )
    .map_err(map_rusqlite_error)?;
    sp.commit().map_err(map_rusqlite_error)?;

    Ok(ResolveSupervisorEscalationOutcome::Applied {
        escalation: Box::new(resolved_esc),
        topology: Box::new(topology),
        envelopes,
    })
}

fn reset_active_session_tx(
    tx: &mut rusqlite::Transaction<'_>,
    task_id: &str,
    role_slot: &RoleSlot,
    updated_at_ms: i64,
) -> Result<usize, DbError> {
    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let changed = sp
        .execute(
            "UPDATE sessions
             SET status = 'switched_out', updated_at_ms = ?1
             WHERE task_id = ?2 AND role_slot = ?3 AND status != 'switched_out'",
            params![updated_at_ms, task_id, role_slot_str(role_slot).as_ref()],
        )
        .map_err(map_rusqlite_error)?;
    sp.commit().map_err(map_rusqlite_error)?;
    Ok(changed)
}

fn upsert_task_asset_tx(
    tx: &mut rusqlite::Transaction<'_>,
    asset: &StoredTaskAssetRecord,
) -> Result<bool, DbError> {
    let task_exists: bool = match tx.query_row(
        "SELECT 1 FROM tasks WHERE task_id = ?1",
        params![asset.task_id],
        |_| Ok(true),
    ) {
        Ok(exists) => exists,
        Err(rusqlite::Error::QueryReturnedNoRows) => false,
        Err(e) => return Err(map_rusqlite_error(e)),
    };
    if !task_exists {
        return Ok(false);
    }

    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    sp.execute(
        "INSERT INTO task_assets(
            task_id, blake3_hex, kind, mime, rel_path, byte_len, width, height, state, created_at_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT(task_id, blake3_hex) DO UPDATE SET
            kind = CASE WHEN task_assets.kind = 'design_mockup' OR excluded.kind = 'design_mockup' THEN 'design_mockup' ELSE excluded.kind END,
            mime = excluded.mime,
            rel_path = CASE WHEN task_assets.kind = 'design_mockup' AND excluded.kind != 'design_mockup' THEN task_assets.rel_path ELSE excluded.rel_path END,
            byte_len = excluded.byte_len,
            width = COALESCE(excluded.width, task_assets.width),
            height = COALESCE(excluded.height, task_assets.height),
            state = CASE WHEN task_assets.kind = 'design_mockup' AND excluded.kind != 'design_mockup' THEN task_assets.state ELSE excluded.state END",
        params![
            asset.task_id,
            asset.blake3_hex,
            asset.kind,
            asset.mime,
            asset.rel_path,
            i64::try_from(asset.byte_len).unwrap_or(i64::MAX),
            asset.width.map(i64::from),
            asset.height.map(i64::from),
            asset_state_str(asset.state),
            asset.created_at_ms,
        ],
    )
    .map_err(map_rusqlite_error)?;
    sp.commit().map_err(map_rusqlite_error)?;
    Ok(true)
}

fn create_pending_approval_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    approval: &StoredApprovalRecord,
    project_id_hint: Option<String>,
) -> Result<EventEnvelope, DbError> {
    let (project_id, perm_raw, triple_json): (String, String, String) = match tx.query_row(
        "SELECT project_id, permission_level, default_triple_json FROM tasks WHERE task_id = ?1",
        params![approval.task_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    ) {
        Ok(row) => row,
        Err(rusqlite::Error::QueryReturnedNoRows) => {
            return Err(DbError::TaskNotFound(approval.task_id.clone()));
        }
        Err(e) => return Err(map_rusqlite_error(e)),
    };
    let effective_project_id = project_id_hint.unwrap_or(project_id);
    let triple: ExecutorTriple =
        serde_json::from_str(&triple_json).unwrap_or(ExecutorTriple {
            harness: HarnessKind::Claude,
            model_id: "claude-sonnet-4-6".to_owned(),
            effort: EffortLevel::High,
        });

    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    // Ensure parent session row exists to satisfy `approvals.session_id REFERENCES sessions(session_id)`.
    sp.execute(
        "INSERT OR IGNORE INTO sessions(
            session_id, task_id, role_slot, session_kind, harness, model_id, effort_level,
            channel_id, permission_level, external_thread_id, context_usage_pct, status, updated_at_ms
         ) VALUES (?1, ?2, 'implementer', 'primary', ?3, ?4, ?5, 'default', ?6, NULL, 0.0, 'active', ?7)",
        params![
            approval.session_id,
            approval.task_id,
            harness_kind_str(triple.harness),
            triple.model_id,
            effort_level_str(triple.effort),
            perm_raw,
            approval.created_at_ms,
        ],
    )
    .map_err(map_rusqlite_error)?;

    sp.execute(
        "INSERT INTO approvals(
            approval_id, task_id, session_id, risk_level, tool_name, input_json,
            supports_rewrite, session_trust_prefix, hibernated, status,
            updated_input_json, decided_by_client, created_at_ms, resolved_at_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'pending', NULL, NULL, ?10, NULL)",
        params![
            approval.approval_id,
            approval.task_id,
            approval.session_id,
            risk_level_str(approval.risk_level),
            approval.tool_name,
            approval.input_json,
            i64::from(approval.supports_rewrite),
            approval.session_trust_prefix,
            i64::from(approval.hibernated),
            approval.created_at_ms,
        ],
    )
    .map_err(map_rusqlite_error)?;

    sp.execute(
        "UPDATE tasks
         SET status = 'awaiting_approval', updated_at_ms = ?2
         WHERE task_id = ?1 AND status NOT IN ('completed', 'cancelled')",
        params![approval.task_id, approval.created_at_ms],
    )
    .map_err(map_rusqlite_error)?;

    let env = insert_event_row(
        &sp,
        host_id,
        Some(effective_project_id),
        Some(approval.task_id.clone()),
        Some(approval.session_id.clone()),
        approval.created_at_ms,
        None,
        DomainEvent::ApprovalRequested {
            approval_id: approval.approval_id.clone(),
            risk: approval.risk_level,
            tool_name: approval.tool_name.clone(),
            input_json: approval.input_json.clone(),
            supports_updated_input: approval.supports_rewrite,
            session_trust_prefix: approval.session_trust_prefix.clone(),
            hibernated: approval.hibernated,
        },
    )?;
    sp.commit().map_err(map_rusqlite_error)?;
    Ok(env)
}

fn hibernate_pending_approval_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    approval_id: &str,
    updated_at_ms: i64,
) -> Result<Option<EventEnvelope>, DbError> {
    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let changed = sp
        .execute(
            "UPDATE approvals
             SET hibernated = 1
             WHERE approval_id = ?1 AND status = 'pending' AND hibernated = 0",
            params![approval_id],
        )
        .map_err(map_rusqlite_error)?;
    if changed == 0 {
        sp.commit().map_err(map_rusqlite_error)?;
        return Ok(None);
    }

    let (task_id, session_id, project_id): (String, String, Option<String>) = sp
        .query_row(
            "SELECT a.task_id, a.session_id, t.project_id
             FROM approvals a
             LEFT JOIN tasks t ON t.task_id = a.task_id
             WHERE a.approval_id = ?1",
            params![approval_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(map_rusqlite_error)?;

    let env = insert_event_row(
        &sp,
        host_id,
        project_id,
        Some(task_id),
        Some(session_id),
        updated_at_ms,
        None,
        DomainEvent::ApprovalHibernated {
            approval_id: approval_id.to_owned(),
        },
    )?;
    sp.commit().map_err(map_rusqlite_error)?;
    Ok(Some(env))
}

fn upsert_turn_checkpoint_tx(
    tx: &mut rusqlite::Transaction<'_>,
    record: &StoredTurnCheckpointRecord,
) -> Result<bool, DbError> {
    let task_exists: bool = match tx.query_row(
        "SELECT 1 FROM tasks WHERE task_id = ?1",
        params![record.task_id],
        |_| Ok(true),
    ) {
        Ok(exists) => exists,
        Err(rusqlite::Error::QueryReturnedNoRows) => false,
        Err(e) => return Err(map_rusqlite_error(e)),
    };
    if !task_exists {
        return Ok(false);
    }

    let blake3_json = serde_json::to_string(&record.post_files_blake3)
        .map_err(|e| DbError::WriteFailed(format!("encode checkpoint blake3: {e}")))?;
    let oversized_json = serde_json::to_string(&record.oversized_untracked)
        .map_err(|e| DbError::WriteFailed(format!("encode checkpoint oversized: {e}")))?;
    let attachments_json = serde_json::to_string(&(&record.mentions, &record.asset_hashes))
        .map_err(|e| DbError::WriteFailed(format!("encode checkpoint attachments: {e}")))?;

    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    sp.execute(
        "INSERT INTO turn_checkpoints(
            task_id, turn_seq, pre_tree_oid, post_tree_oid, post_files_blake3_json,
            oversized_untracked_json, user_prompt, attachments_json, created_at_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(task_id, turn_seq) DO UPDATE SET
            pre_tree_oid = excluded.pre_tree_oid,
            post_tree_oid = COALESCE(excluded.post_tree_oid, turn_checkpoints.post_tree_oid),
            post_files_blake3_json = excluded.post_files_blake3_json,
            oversized_untracked_json = excluded.oversized_untracked_json,
            user_prompt = excluded.user_prompt,
            attachments_json = excluded.attachments_json,
            created_at_ms = excluded.created_at_ms",
        params![
            record.task_id,
            i64::from(record.turn_seq),
            record.pre_tree_oid,
            record.post_tree_oid,
            blake3_json,
            oversized_json,
            record.user_prompt,
            attachments_json,
            record.created_at_ms
        ],
    )
    .map_err(map_rusqlite_error)?;
    sp.commit().map_err(map_rusqlite_error)?;
    Ok(true)
}

fn prune_turn_checkpoints_keep_latest_tx(
    tx: &mut rusqlite::Transaction<'_>,
    task_id: &str,
    keep: usize,
) -> Result<Vec<u32>, DbError> {
    let mut all_seqs: Vec<u32> = Vec::new();
    {
        let mut stmt = tx
            .prepare_cached(
                "SELECT turn_seq FROM turn_checkpoints WHERE task_id = ?1 ORDER BY turn_seq DESC",
            )
            .map_err(map_rusqlite_error)?;
        let rows = stmt
            .query_map(params![task_id], |r| r.get::<_, i64>(0))
            .map_err(map_rusqlite_error)?;
        for row in rows {
            let v = row.map_err(map_rusqlite_error)?;
            all_seqs.push(u32::try_from(v).unwrap_or(0));
        }
    }
    if all_seqs.len() <= keep {
        return Ok(Vec::new());
    }
    let pruned: Vec<u32> = all_seqs.into_iter().skip(keep).collect();
    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    {
        let mut del = sp
            .prepare_cached("DELETE FROM turn_checkpoints WHERE task_id = ?1 AND turn_seq = ?2")
            .map_err(map_rusqlite_error)?;
        for seq in &pruned {
            del.execute(params![task_id, i64::from(*seq)])
                .map_err(map_rusqlite_error)?;
        }
    }
    sp.commit().map_err(map_rusqlite_error)?;
    Ok(pruned)
}

#[allow(clippy::too_many_arguments)]
fn insert_event_row(
    conn: &Connection,
    host_id: &str,
    project_id: Option<String>,
    task_id: Option<String>,
    session_id: Option<String>,
    ts_ms: i64,
    causality_cmd_id: Option<Uuid>,
    event: DomainEvent,
) -> Result<EventEnvelope, DbError> {
    let kind = event.kind_name();
    let searchable = event.searchable_text();
    let payload_rmp = rmp_serde::to_vec_named(&event)
        .map_err(|e| DbError::WriteFailed(format!("encode event payload: {e}")))?;
    let causality_str = causality_cmd_id.map(|id| id.to_string());

    {
        let mut stmt = conn
            .prepare_cached(
                "INSERT INTO event_log(project_id, task_id, session_id, ts_ms, kind, causality_cmd_id, payload_rmp, searchable_text)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )
            .map_err(map_rusqlite_error)?;
        stmt.execute(params![
            project_id,
            task_id,
            session_id,
            ts_ms,
            kind,
            causality_str,
            payload_rmp,
            searchable
        ])
        .map_err(map_rusqlite_error)?;
    }

    let event_seq_i64 = conn.last_insert_rowid();
    let event_seq = u64::try_from(event_seq_i64)
        .map_err(|_| DbError::Corrupted("negative event_seq rowid".into()))?;
    if let (Some(tid), DomainEvent::TurnStarted { turn_seq, .. }) = (task_id.as_deref(), &event) {
        let _ = conn.execute(
            "UPDATE tasks
             SET last_turn_seq = MAX(last_turn_seq, ?2),
                 status = CASE WHEN status NOT IN ('completed', 'cancelled') THEN 'running' ELSE status END,
                 updated_at_ms = ?3
             WHERE task_id = ?1",
            params![tid, i64::from(*turn_seq), ts_ms],
        );
    } else if let (Some(tid), DomainEvent::TurnCompleted { .. }) = (task_id.as_deref(), &event) {
        let _ = conn.execute(
            "UPDATE tasks
             SET status = CASE WHEN status = 'running' THEN 'paused_standby' ELSE status END,
                 updated_at_ms = ?2
             WHERE task_id = ?1",
            params![tid, ts_ms],
        );
    } else if let (Some(tid), DomainEvent::TurnFailed { category, .. }) = (task_id.as_deref(), &event) {
        let next_status = if matches!(
            category,
            cc_protocol::TurnErrorCategory::AuthExpired
                | cc_protocol::TurnErrorCategory::BootTimeout
                | cc_protocol::TurnErrorCategory::RateLimitExhausted
        ) {
            "paused_standby"
        } else {
            "failed"
        };
        let _ = conn.execute(
            "UPDATE tasks
             SET status = CASE WHEN status NOT IN ('completed', 'cancelled') THEN ?2 ELSE status END,
                 updated_at_ms = ?3
             WHERE task_id = ?1",
            params![tid, next_status, ts_ms],
        );
    } else if let DomainEvent::QuotaUpdated {
        harness,
        channel_id,
        usage_pct,
        health,
        resets_at_ms,
    } = &event
    {
        let clamped_pct = f64::from(sanitize_usage_pct(*usage_pct));
        conn.execute(
            "INSERT INTO quota_snapshots(harness, channel_id, usage_pct, health, resets_at_ms, raw_meta_json, updated_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, '{}', ?6)
             ON CONFLICT(harness, channel_id) DO UPDATE SET
               usage_pct = excluded.usage_pct,
               health = excluded.health,
               resets_at_ms = excluded.resets_at_ms,
               updated_at_ms = excluded.updated_at_ms",
            params![
                harness_kind_str(*harness),
                channel_id,
                clamped_pct,
                quota_health_str(*health),
                resets_at_ms,
                ts_ms
            ],
        )
        .map_err(map_rusqlite_error)?;
    }
    {
        let mut meta_stmt = conn
            .prepare_cached(
                "UPDATE host_meta SET last_event_seq = ?1, updated_at_ms = ?2 WHERE host_id = ?3",
            )
            .map_err(map_rusqlite_error)?;
        meta_stmt
            .execute(params![event_seq_i64, ts_ms, host_id])
            .map_err(map_rusqlite_error)?;
    }

    Ok(EventEnvelope {
        host_id: host_id.to_owned(),
        event_seq,
        project_id,
        task_id,
        session_id,
        ts_ms,
        causality_cmd_id,
        event,
    })
}

fn index_fts_batch(
    conn: &mut Connection,
    max_rows: i64,
    busy_count: &AtomicUsize,
) -> Result<u64, DbError> {
    let tx = match conn.transaction_with_behavior(TransactionBehavior::Immediate) {
        Ok(tx) => tx,
        Err(e) => {
            record_if_busy(&e, busy_count);
            return Err(map_rusqlite_error(e));
        }
    };

    let last_indexed: i64 = tx
        .query_row(
            "SELECT last_indexed_seq FROM fts_index_state WHERE id = 1",
            [],
            |r| r.get(0),
        )
        .map_err(map_rusqlite_error)?;

    let mut rows_to_index: Vec<(i64, Option<String>)> = Vec::new();
    {
        let mut stmt = tx
            .prepare_cached(
                "SELECT event_seq, searchable_text
                 FROM event_log
                 WHERE event_seq > ?1
                 ORDER BY event_seq ASC
                 LIMIT ?2",
            )
            .map_err(map_rusqlite_error)?;
        let iter = stmt
            .query_map(params![last_indexed, max_rows], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?))
            })
            .map_err(map_rusqlite_error)?;
        for item in iter {
            rows_to_index.push(item.map_err(map_rusqlite_error)?);
        }
    }

    if rows_to_index.is_empty() {
        tx.commit().map_err(map_rusqlite_error)?;
        return Ok(0);
    }

    let mut new_watermark = last_indexed;
    {
        let mut ins = tx
            .prepare_cached("INSERT INTO events_fts(rowid, searchable_text) VALUES (?1, ?2)")
            .map_err(map_rusqlite_error)?;
        for (seq, text_opt) in &rows_to_index {
            if let Some(text) = text_opt
                && !text.is_empty()
            {
                ins.execute(params![seq, text])
                    .map_err(map_rusqlite_error)?;
            }
            new_watermark = *seq;
        }
    }

    tx.execute(
        "UPDATE fts_index_state SET last_indexed_seq = ?1 WHERE id = 1",
        params![new_watermark],
    )
    .map_err(map_rusqlite_error)?;

    tx.commit().map_err(|e| {
        record_if_busy(&e, busy_count);
        map_rusqlite_error(e)
    })?;
    Ok(rows_to_index.len() as u64)
}

fn run_fts_worker(
    tx: mpsc::Sender<WriterCommand>,
    fts_notify: Arc<(Mutex<bool>, Condvar)>,
    shutdown: Arc<AtomicBool>,
) {
    loop {
        {
            let (lock, cvar) = &*fts_notify;
            let mut pending = lock.lock().unwrap_or_else(|e| e.into_inner());
            while !*pending && !shutdown.load(Ordering::Acquire) {
                pending = cvar.wait(pending).unwrap_or_else(|e| e.into_inner());
            }
            *pending = false;
        }
        if shutdown.load(Ordering::Acquire) {
            break;
        }

        // Catch up continuously in small chunks (256 rows) until drained, then sleep cleanly
        // with zero idle polling.
        loop {
            if shutdown.load(Ordering::Acquire) {
                return;
            }
            let (reply_tx, reply_rx) = oneshot::channel();
            if tx
                .blocking_send(WriterCommand::IndexFtsBatch {
                    max_rows: FTS_INDEX_BATCH_SIZE,
                    reply: Some(reply_tx),
                })
                .is_err()
            {
                return;
            }
            match reply_rx.blocking_recv() {
                Ok(Ok(indexed)) if indexed >= FTS_INDEX_BATCH_SIZE as u64 => continue,
                Ok(Ok(_)) | Ok(Err(_)) | Err(_) => break,
            }
        }
    }
}

fn parse_event_row(host_id: &str, row: &rusqlite::Row<'_>) -> rusqlite::Result<EventEnvelope> {
    let seq: i64 = row.get(0)?;
    let project_id: Option<String> = row.get(1)?;
    let task_id: Option<String> = row.get(2)?;
    let session_id: Option<String> = row.get(3)?;
    let ts_ms: i64 = row.get(4)?;
    let causality_str: Option<String> = row.get(5)?;
    let payload_rmp: Vec<u8> = row.get(6)?;

    let causality_cmd_id = causality_str.and_then(|s| Uuid::parse_str(&s).ok());
    let event: DomainEvent = rmp_serde::from_slice(&payload_rmp).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(6, rusqlite::types::Type::Blob, Box::new(e))
    })?;

    Ok(EventEnvelope {
        host_id: host_id.to_owned(),
        event_seq: seq.max(0) as u64,
        project_id,
        task_id,
        session_id,
        ts_ms,
        causality_cmd_id,
        event,
    })
}

fn record_converged_dedup_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    task_id: &str,
    applied_at_ms: i64,
) -> Result<u64, DbError> {
    let cmd_id_str = cmd_id.to_string();
    {
        let mut stmt = tx
            .prepare_cached("SELECT result_seq FROM cmd_dedup_log WHERE client_cmd_id = ?1")
            .map_err(map_rusqlite_error)?;
        match stmt.query_row(params![cmd_id_str], |r| r.get::<_, i64>(0)) {
            Ok(seq) => return Ok(seq.max(0) as u64),
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }
    }

    let task_seq: Option<i64> = tx
        .query_row(
            "SELECT MAX(event_seq) FROM event_log WHERE task_id = ?1",
            params![task_id],
            |r| r.get(0),
        )
        .map_err(map_rusqlite_error)?;
    let seq_i64 = match task_seq {
        Some(seq) => seq,
        None => tx
            .query_row(
                "SELECT last_event_seq FROM host_meta WHERE host_id = ?1",
                params![host_id],
                |r| r.get(0),
            )
            .map_err(map_rusqlite_error)?,
    };

    tx.execute(
        "INSERT OR IGNORE INTO cmd_dedup_log(client_cmd_id, client_pubkey_hex, result_seq, applied_at_ms)
         VALUES (?1, ?2, ?3, ?4)",
        params![cmd_id_str, client_pubkey, seq_i64, applied_at_ms],
    )
    .map_err(map_rusqlite_error)?;
    Ok(seq_i64.max(0) as u64)
}

fn load_asset_event_metadata_conn(
    conn: &Connection,
    task_id: &str,
) -> Result<std::collections::HashMap<String, (RoleSlot, Option<String>)>, DbError> {
    let mut meta: std::collections::HashMap<String, (RoleSlot, Option<String>)> =
        std::collections::HashMap::new();
    let mut stmt = conn
        .prepare_cached(
            "SELECT payload_rmp
             FROM event_log
             WHERE task_id = ?1 AND kind = 'asset_produced'
             ORDER BY event_seq ASC",
        )
        .map_err(map_rusqlite_error)?;
    let rows = stmt
        .query_map(params![task_id], |r| r.get::<_, Vec<u8>>(0))
        .map_err(map_rusqlite_error)?;
    for row in rows {
        let blob = row.map_err(map_rusqlite_error)?;
        if let Ok(DomainEvent::AssetProduced {
            blake3_hex,
            role,
            prompt,
            ..
        }) = rmp_serde::from_slice::<DomainEvent>(&blob)
        {
            let entry = meta
                .entry(blake3_hex)
                .or_insert_with(|| (role.clone(), None));
            entry.0 = role;
            if let Some(p) = prompt
                && !p.trim().is_empty()
            {
                entry.1 = Some(p);
            }
        }
    }
    Ok(meta)
}

fn load_task_asset_summaries_conn(
    conn: &Connection,
    task_id: &str,
) -> Result<Vec<TaskAssetSummary>, DbError> {
    let event_meta = load_asset_event_metadata_conn(conn, task_id)?;
    let mut stmt = conn
        .prepare_cached(
            "SELECT task_id, blake3_hex, kind, mime, rel_path, byte_len, width, height, state, created_at_ms
             FROM task_assets
             WHERE task_id = ?1
             ORDER BY created_at_ms DESC, blake3_hex ASC",
        )
        .map_err(map_rusqlite_error)?;
    let rows = stmt
        .query_map(params![task_id], parse_task_asset_row)
        .map_err(map_rusqlite_error)?;
    let mut out = Vec::new();
    for row in rows {
        let rec = row.map_err(map_rusqlite_error)?;
        let (role, prompt) = event_meta.get(&rec.blake3_hex).cloned().unwrap_or_else(|| {
            let fallback_role = if rec.kind == "design_mockup" {
                RoleSlot::Designer
            } else {
                RoleSlot::Custom("user".to_owned())
            };
            (fallback_role, None)
        });
        out.push(TaskAssetSummary {
            task_id: rec.task_id,
            blake3_hex: rec.blake3_hex,
            kind: rec.kind,
            mime: rec.mime,
            rel_path: rec.rel_path,
            byte_len: rec.byte_len,
            width: rec.width.unwrap_or(0),
            height: rec.height.unwrap_or(0),
            role,
            state: rec.state,
            prompt,
            created_at_ms: rec.created_at_ms,
        });
    }
    Ok(out)
}

fn execute_design_asset_produced_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    commit: DesignAssetCommit,
) -> Result<DesignAssetCommitOutcome, DbError> {
    if let Some(cmd_id) = commit.cmd_id {
        let cmd_id_str = cmd_id.to_string();
        let mut stmt = tx
            .prepare_cached("SELECT result_seq FROM cmd_dedup_log WHERE client_cmd_id = ?1")
            .map_err(map_rusqlite_error)?;
        match stmt.query_row(params![cmd_id_str], |r| r.get::<_, i64>(0)) {
            Ok(seq) => {
                return Ok(DesignAssetCommitOutcome::Duplicate {
                    result_seq: seq.max(0) as u64,
                });
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }
    }

    let project_id: Option<String> = match tx.query_row(
        "SELECT project_id FROM tasks WHERE task_id = ?1",
        params![commit.asset.task_id],
        |r| r.get::<_, String>(0),
    ) {
        Ok(pid) => Some(pid),
        Err(rusqlite::Error::QueryReturnedNoRows) => {
            return Ok(DesignAssetCommitOutcome::TaskNotFound);
        }
        Err(e) => return Err(map_rusqlite_error(e)),
    };

    let inserted = upsert_task_asset_tx(tx, &commit.asset)?;
    if !inserted {
        return Ok(DesignAssetCommitOutcome::TaskNotFound);
    }

    let summary = TaskAssetSummary {
        task_id: commit.asset.task_id.clone(),
        blake3_hex: commit.asset.blake3_hex.clone(),
        kind: commit.asset.kind.clone(),
        mime: commit.asset.mime.clone(),
        rel_path: commit.asset.rel_path.clone(),
        byte_len: commit.asset.byte_len,
        width: commit.asset.width.unwrap_or(0),
        height: commit.asset.height.unwrap_or(0),
        role: commit.role.clone(),
        state: commit.asset.state,
        prompt: commit.prompt.clone(),
        created_at_ms: commit.asset.created_at_ms,
    };

    let envelope = insert_event_row(
        tx,
        host_id,
        commit.project_id.or(project_id),
        Some(commit.asset.task_id.clone()),
        commit.session_id,
        commit.ts_ms,
        commit.cmd_id,
        DomainEvent::AssetProduced {
            blake3_hex: summary.blake3_hex.clone(),
            mime: summary.mime.clone(),
            width: summary.width,
            height: summary.height,
            role: summary.role.clone(),
            state: summary.state,
            rel_path: Some(summary.rel_path.clone()),
            byte_len: summary.byte_len,
            prompt: summary.prompt.clone(),
        },
    )?;

    if let (Some(cmd_id), Some(client_pk)) = (commit.cmd_id, commit.client_pubkey.as_deref()) {
        tx.execute(
            "INSERT OR IGNORE INTO cmd_dedup_log(client_cmd_id, client_pubkey_hex, result_seq, applied_at_ms)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                cmd_id.to_string(),
                client_pk,
                envelope.event_seq as i64,
                commit.ts_ms,
            ],
        )
        .map_err(map_rusqlite_error)?;
    }

    Ok(DesignAssetCommitOutcome::Produced {
        asset: Box::new(summary),
        envelope: Box::new(envelope),
    })
}

#[allow(clippy::too_many_arguments)]
fn execute_adopt_asset_idempotent_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    task_id: &str,
    blake3_hex: &str,
    adopt: bool,
    ts_ms: i64,
) -> Result<AdoptAssetCommitOutcome, DbError> {
    {
        let cmd_id_str = cmd_id.to_string();
        let mut stmt = tx
            .prepare_cached("SELECT result_seq FROM cmd_dedup_log WHERE client_cmd_id = ?1")
            .map_err(map_rusqlite_error)?;
        match stmt.query_row(params![cmd_id_str], |r| r.get::<_, i64>(0)) {
            Ok(seq) => {
                return Ok(AdoptAssetCommitOutcome::Duplicate {
                    result_seq: seq.max(0) as u64,
                });
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }
    }

    let (project_id, status_str): (String, String) = match tx.query_row(
        "SELECT project_id, status FROM tasks WHERE task_id = ?1",
        params![task_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    ) {
        Ok(row) => row,
        Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(AdoptAssetCommitOutcome::NotFound),
        Err(e) => return Err(map_rusqlite_error(e)),
    };
    let status = parse_task_status(&status_str);
    if matches!(status, TaskStatus::Completed | TaskStatus::Cancelled) {
        return Ok(AdoptAssetCommitOutcome::TaskTerminal {
            task_id: task_id.to_owned(),
        });
    }

    let existing: StoredTaskAssetRecord = match tx.query_row(
        "SELECT task_id, blake3_hex, kind, mime, rel_path, byte_len, width, height, state, created_at_ms
         FROM task_assets
         WHERE task_id = ?1 AND blake3_hex = ?2
         LIMIT 1",
        params![task_id, blake3_hex],
        parse_task_asset_row,
    ) {
        Ok(rec) => rec,
        Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(AdoptAssetCommitOutcome::NotFound),
        Err(e) => return Err(map_rusqlite_error(e)),
    };

    let event_meta = load_asset_event_metadata_conn(tx, task_id)?;
    let (role, prompt) = event_meta
        .get(blake3_hex)
        .cloned()
        .unwrap_or((RoleSlot::Designer, None));

    let target_state = if adopt {
        AssetState::Adopted
    } else {
        AssetState::Rejected
    };

    if existing.state == target_state && existing.kind == "design_mockup" {
        let result_seq =
            record_converged_dedup_tx(tx, host_id, cmd_id, client_pubkey, task_id, ts_ms)?;
        let summary = TaskAssetSummary {
            task_id: existing.task_id,
            blake3_hex: existing.blake3_hex,
            kind: existing.kind,
            mime: existing.mime,
            rel_path: existing.rel_path,
            byte_len: existing.byte_len,
            width: existing.width.unwrap_or(0),
            height: existing.height.unwrap_or(0),
            role,
            state: existing.state,
            prompt,
            created_at_ms: existing.created_at_ms,
        };
        return Ok(AdoptAssetCommitOutcome::AlreadyConverged {
            asset: Box::new(summary),
            result_seq,
        });
    }

    tx.execute(
        "UPDATE task_assets
         SET kind = 'design_mockup', state = ?3
         WHERE task_id = ?1 AND blake3_hex = ?2",
        params![task_id, blake3_hex, asset_state_str(target_state)],
    )
    .map_err(map_rusqlite_error)?;

    let summary = TaskAssetSummary {
        task_id: existing.task_id,
        blake3_hex: existing.blake3_hex,
        kind: "design_mockup".to_owned(),
        mime: existing.mime,
        rel_path: existing.rel_path,
        byte_len: existing.byte_len,
        width: existing.width.unwrap_or(0),
        height: existing.height.unwrap_or(0),
        role: role.clone(),
        state: target_state,
        prompt: prompt.clone(),
        created_at_ms: existing.created_at_ms,
    };

    let envelope = insert_event_row(
        tx,
        host_id,
        Some(project_id),
        Some(task_id.to_owned()),
        None,
        ts_ms,
        Some(cmd_id),
        DomainEvent::AssetProduced {
            blake3_hex: summary.blake3_hex.clone(),
            mime: summary.mime.clone(),
            width: summary.width,
            height: summary.height,
            role,
            state: target_state,
            rel_path: Some(summary.rel_path.clone()),
            byte_len: summary.byte_len,
            prompt,
        },
    )?;

    tx.execute(
        "INSERT OR IGNORE INTO cmd_dedup_log(client_cmd_id, client_pubkey_hex, result_seq, applied_at_ms)
         VALUES (?1, ?2, ?3, ?4)",
        params![
            cmd_id.to_string(),
            client_pubkey,
            envelope.event_seq as i64,
            ts_ms,
        ],
    )
    .map_err(map_rusqlite_error)?;

    Ok(AdoptAssetCommitOutcome::Updated {
        asset: Box::new(summary),
        envelope: Box::new(envelope),
    })
}

fn cron_missed_policy_str(policy: CronMissedPolicy) -> &'static str {
    match policy {
        CronMissedPolicy::Queue => "queue",
        CronMissedPolicy::Skip => "skip",
        CronMissedPolicy::RunOnce => "run_once",
    }
}

fn parse_cron_missed_policy(raw: &str) -> CronMissedPolicy {
    match raw {
        "skip" => CronMissedPolicy::Skip,
        "run_once" => CronMissedPolicy::RunOnce,
        _ => CronMissedPolicy::Queue,
    }
}

fn parse_cron_job_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<CronJobSummary> {
    let cron_id: String = row.get(0)?;
    let project_id: String = row.get(1)?;
    let schedule_expr: Option<String> = row.get(2)?;
    let run_at_ms: Option<i64> = row.get(3)?;
    let missed_policy_s: String = row.get(4)?;
    let max_runs_i64: Option<i64> = row.get(5)?;
    let run_count_i64: i64 = row.get(6)?;
    let enabled_i64: i64 = row.get(7)?;
    let payload_json: String = row.get(8)?;
    let last_fired_at_ms: Option<i64> = row.get(9)?;
    let next_fire_at_ms: Option<i64> = row.get(10)?;

    let payload: CronJobPayload = serde_json::from_str(&payload_json).unwrap_or(CronJobPayload {
        title: cron_id.clone(),
        prompt: String::new(),
        work_mode: WorkMode::Worktree,
        triple: None,
        permission_level: None,
        team_template_id: None,
        grace_window_ms: None,
        recent_runs: Vec::new(),
    });

    Ok(CronJobSummary {
        cron_id,
        project_id,
        schedule_expr,
        run_at_ms,
        missed_policy: parse_cron_missed_policy(&missed_policy_s),
        max_runs: max_runs_i64.and_then(|v| u32::try_from(v).ok()),
        run_count: u32::try_from(run_count_i64).unwrap_or(0),
        enabled: enabled_i64 != 0,
        payload,
        last_fired_at_ms,
        next_fire_at_ms,
    })
}

fn load_cron_job_by_id_conn(
    conn: &Connection,
    cron_id: &str,
) -> Result<Option<CronJobSummary>, DbError> {
    let mut stmt = conn
        .prepare_cached(
            "SELECT cron_id, project_id, schedule_expr, run_at_ms, missed_policy,
                    max_runs, run_count, enabled, payload_json, last_fired_at_ms, next_fire_at_ms
             FROM cron_jobs
             WHERE cron_id = ?1",
        )
        .map_err(map_rusqlite_error)?;
    match stmt.query_row(params![cron_id], parse_cron_job_row) {
        Ok(job) => Ok(Some(job)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(map_rusqlite_error(e)),
    }
}

fn load_cron_jobs_conn(
    conn: &Connection,
    project_id: Option<&str>,
) -> Result<Vec<CronJobSummary>, DbError> {
    let mut out = Vec::new();
    if let Some(pid) = project_id {
        let mut stmt = conn
            .prepare_cached(
                "SELECT cron_id, project_id, schedule_expr, run_at_ms, missed_policy,
                        max_runs, run_count, enabled, payload_json, last_fired_at_ms, next_fire_at_ms
                 FROM cron_jobs
                 WHERE project_id = ?1
                 ORDER BY enabled DESC, COALESCE(next_fire_at_ms, 9223372036854775807) ASC, cron_id ASC",
            )
            .map_err(map_rusqlite_error)?;
        let rows = stmt
            .query_map(params![pid], parse_cron_job_row)
            .map_err(map_rusqlite_error)?;
        for row in rows {
            out.push(row.map_err(map_rusqlite_error)?);
        }
    } else {
        let mut stmt = conn
            .prepare_cached(
                "SELECT cron_id, project_id, schedule_expr, run_at_ms, missed_policy,
                        max_runs, run_count, enabled, payload_json, last_fired_at_ms, next_fire_at_ms
                 FROM cron_jobs
                 ORDER BY enabled DESC, COALESCE(next_fire_at_ms, 9223372036854775807) ASC, cron_id ASC",
            )
            .map_err(map_rusqlite_error)?;
        let rows = stmt
            .query_map([], parse_cron_job_row)
            .map_err(map_rusqlite_error)?;
        for row in rows {
            out.push(row.map_err(map_rusqlite_error)?);
        }
    }
    Ok(out)
}

fn execute_upsert_cron_job_idempotent_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    mut job: CronJobSummary,
    ts_ms: i64,
) -> Result<UpsertCronJobOutcome, DbError> {
    {
        let cmd_id_str = cmd_id.to_string();
        let mut stmt = tx
            .prepare_cached("SELECT result_seq FROM cmd_dedup_log WHERE client_cmd_id = ?1")
            .map_err(map_rusqlite_error)?;
        match stmt.query_row(params![cmd_id_str], |r| r.get::<_, i64>(0)) {
            Ok(seq) => {
                return Ok(UpsertCronJobOutcome::Duplicate {
                    result_seq: seq.max(0) as u64,
                });
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }
    }

    let project_exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM projects WHERE project_id = ?1)",
            params![&job.project_id],
            |r| r.get::<_, i64>(0),
        )
        .map_err(map_rusqlite_error)?
        != 0;
    if !project_exists {
        return Ok(UpsertCronJobOutcome::ProjectNotFound);
    }

    // S-28 §五: On edit of an existing `cron_id`, Host strictly ignores client-supplied runtime
    // counters and preserves authoritative `run_count`, `last_fired_at_ms`, and `recent_runs`.
    if let Some(existing) = load_cron_job_by_id_conn(tx, &job.cron_id)? {
        job.run_count = existing.run_count;
        job.last_fired_at_ms = existing.last_fired_at_ms;
        job.payload.recent_runs = existing.payload.recent_runs;
        if job.max_runs.is_some_and(|max| job.run_count >= max) {
            job.enabled = false;
            job.next_fire_at_ms = None;
        }
    } else {
        job.run_count = 0;
        job.last_fired_at_ms = None;
        job.payload.recent_runs.clear();
    }
    if !job.enabled {
        job.next_fire_at_ms = None;
    }

    let payload_json = serde_json::to_string(&job.payload)
        .map_err(|e| DbError::WriteFailed(format!("serialize cron payload: {e}")))?;

    tx.execute(
        "INSERT INTO cron_jobs(
            cron_id, project_id, schedule_expr, run_at_ms, missed_policy,
            max_runs, run_count, enabled, payload_json, last_fired_at_ms, next_fire_at_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
         ON CONFLICT(cron_id) DO UPDATE SET
            project_id = excluded.project_id,
            schedule_expr = excluded.schedule_expr,
            run_at_ms = excluded.run_at_ms,
            missed_policy = excluded.missed_policy,
            max_runs = excluded.max_runs,
            run_count = excluded.run_count,
            enabled = excluded.enabled,
            payload_json = excluded.payload_json,
            last_fired_at_ms = excluded.last_fired_at_ms,
            next_fire_at_ms = excluded.next_fire_at_ms",
        params![
            &job.cron_id,
            &job.project_id,
            &job.schedule_expr,
            job.run_at_ms,
            cron_missed_policy_str(job.missed_policy),
            job.max_runs.map(i64::from),
            i64::from(job.run_count),
            if job.enabled { 1i64 } else { 0i64 },
            payload_json,
            job.last_fired_at_ms,
            job.next_fire_at_ms,
        ],
    )
    .map_err(map_rusqlite_error)?;

    let jobs = load_cron_jobs_conn(tx, None)?;
    let envelope = insert_event_row(
        tx,
        host_id,
        Some(job.project_id.clone()),
        None,
        None,
        ts_ms,
        Some(cmd_id),
        DomainEvent::CronJobsUpdated { jobs: jobs.clone() },
    )?;

    tx.execute(
        "INSERT OR IGNORE INTO cmd_dedup_log(client_cmd_id, client_pubkey_hex, result_seq, applied_at_ms)
         VALUES (?1, ?2, ?3, ?4)",
        params![
            cmd_id.to_string(),
            client_pubkey,
            envelope.event_seq as i64,
            ts_ms,
        ],
    )
    .map_err(map_rusqlite_error)?;

    Ok(UpsertCronJobOutcome::Applied {
        job: Box::new(job),
        jobs,
        envelope: Box::new(envelope),
    })
}

#[allow(clippy::too_many_arguments)]
fn execute_set_cron_job_enabled_idempotent_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    cron_id: &str,
    enabled: bool,
    next_fire_at_ms_when_enabled: Option<i64>,
    ts_ms: i64,
) -> Result<SetCronEnabledOutcome, DbError> {
    {
        let cmd_id_str = cmd_id.to_string();
        let mut stmt = tx
            .prepare_cached("SELECT result_seq FROM cmd_dedup_log WHERE client_cmd_id = ?1")
            .map_err(map_rusqlite_error)?;
        match stmt.query_row(params![cmd_id_str], |r| r.get::<_, i64>(0)) {
            Ok(seq) => {
                return Ok(SetCronEnabledOutcome::Duplicate {
                    result_seq: seq.max(0) as u64,
                });
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }
    }

    let Some(mut existing) = load_cron_job_by_id_conn(tx, cron_id)? else {
        return Ok(SetCronEnabledOutcome::NotFound);
    };

    if enabled {
        if existing.max_runs.is_some_and(|max| existing.run_count >= max) {
            return Ok(SetCronEnabledOutcome::MaxRunsReached);
        }
        if existing.schedule_expr.is_none()
            && existing.run_at_ms.is_some_and(|at| at <= ts_ms)
            && existing.run_count >= 1
        {
            return Ok(SetCronEnabledOutcome::ExpiredOneShot);
        }
    }

    if existing.enabled == enabled {
        let latest_seq: i64 = tx
            .query_row(
                "SELECT COALESCE(MAX(event_seq), 0) FROM event_log",
                [],
                |r| r.get(0),
            )
            .map_err(map_rusqlite_error)?;
        tx.execute(
            "INSERT OR IGNORE INTO cmd_dedup_log(client_cmd_id, client_pubkey_hex, result_seq, applied_at_ms)
             VALUES (?1, ?2, ?3, ?4)",
            params![cmd_id.to_string(), client_pubkey, latest_seq, ts_ms],
        )
        .map_err(map_rusqlite_error)?;
        return Ok(SetCronEnabledOutcome::AlreadyConverged {
            job: Box::new(existing),
            result_seq: latest_seq.max(0) as u64,
        });
    }

    let next_fire = if enabled {
        next_fire_at_ms_when_enabled
    } else {
        None
    };
    existing.enabled = enabled;
    existing.next_fire_at_ms = next_fire;

    tx.execute(
        "UPDATE cron_jobs SET enabled = ?2, next_fire_at_ms = ?3 WHERE cron_id = ?1",
        params![cron_id, if enabled { 1i64 } else { 0i64 }, next_fire],
    )
    .map_err(map_rusqlite_error)?;

    let jobs = load_cron_jobs_conn(tx, None)?;
    let envelope = insert_event_row(
        tx,
        host_id,
        Some(existing.project_id.clone()),
        None,
        None,
        ts_ms,
        Some(cmd_id),
        DomainEvent::CronJobsUpdated { jobs: jobs.clone() },
    )?;

    tx.execute(
        "INSERT OR IGNORE INTO cmd_dedup_log(client_cmd_id, client_pubkey_hex, result_seq, applied_at_ms)
         VALUES (?1, ?2, ?3, ?4)",
        params![
            cmd_id.to_string(),
            client_pubkey,
            envelope.event_seq as i64,
            ts_ms,
        ],
    )
    .map_err(map_rusqlite_error)?;

    Ok(SetCronEnabledOutcome::Applied {
        job: Box::new(existing),
        jobs,
        envelope: Box::new(envelope),
    })
}

fn execute_delete_cron_job_idempotent_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    cron_id: &str,
    ts_ms: i64,
) -> Result<DeleteCronJobOutcome, DbError> {
    {
        let cmd_id_str = cmd_id.to_string();
        let mut stmt = tx
            .prepare_cached("SELECT result_seq FROM cmd_dedup_log WHERE client_cmd_id = ?1")
            .map_err(map_rusqlite_error)?;
        match stmt.query_row(params![cmd_id_str], |r| r.get::<_, i64>(0)) {
            Ok(seq) => {
                return Ok(DeleteCronJobOutcome::Duplicate {
                    result_seq: seq.max(0) as u64,
                });
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }
    }

    let project_id: String = match tx.query_row(
        "SELECT project_id FROM cron_jobs WHERE cron_id = ?1",
        params![cron_id],
        |r| r.get(0),
    ) {
        Ok(pid) => pid,
        Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(DeleteCronJobOutcome::NotFound),
        Err(e) => return Err(map_rusqlite_error(e)),
    };

    tx.execute("DELETE FROM cron_jobs WHERE cron_id = ?1", params![cron_id])
        .map_err(map_rusqlite_error)?;

    let jobs = load_cron_jobs_conn(tx, None)?;
    let envelope = insert_event_row(
        tx,
        host_id,
        Some(project_id),
        None,
        None,
        ts_ms,
        Some(cmd_id),
        DomainEvent::CronJobsUpdated { jobs: jobs.clone() },
    )?;

    tx.execute(
        "INSERT OR IGNORE INTO cmd_dedup_log(client_cmd_id, client_pubkey_hex, result_seq, applied_at_ms)
         VALUES (?1, ?2, ?3, ?4)",
        params![
            cmd_id.to_string(),
            client_pubkey,
            envelope.event_seq as i64,
            ts_ms,
        ],
    )
    .map_err(map_rusqlite_error)?;

    Ok(DeleteCronJobOutcome::Deleted {
        jobs,
        envelope: Box::new(envelope),
    })
}

fn execute_record_cron_job_fired_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    commit: RecordCronFiredCommit,
) -> Result<RecordCronFiredOutcome, DbError> {
    if let Some(cmd_id) = commit.cmd_id {
        let cmd_id_str = cmd_id.to_string();
        let mut stmt = tx
            .prepare_cached("SELECT result_seq FROM cmd_dedup_log WHERE client_cmd_id = ?1")
            .map_err(map_rusqlite_error)?;
        match stmt.query_row(params![cmd_id_str], |r| r.get::<_, i64>(0)) {
            Ok(seq) => {
                return Ok(RecordCronFiredOutcome::Duplicate {
                    result_seq: seq.max(0) as u64,
                });
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }
    }

    let Some(mut existing) = load_cron_job_by_id_conn(tx, &commit.cron_id)? else {
        return Ok(RecordCronFiredOutcome::NotFound);
    };

    let new_run_count = existing.run_count.saturating_add(1);
    existing.run_count = new_run_count;
    existing.last_fired_at_ms = Some(commit.run.fired_at_ms);
    existing.payload.recent_runs.insert(0, commit.run.clone());
    existing.payload.recent_runs.truncate(CRON_MAX_RECENT_RUNS);

    let hit_max_runs = existing.max_runs.is_some_and(|max| new_run_count >= max);
    let next_enabled = existing.enabled && !commit.force_disable && !hit_max_runs;
    existing.enabled = next_enabled;
    existing.next_fire_at_ms = if next_enabled {
        if commit.run.trigger_kind == CronTriggerKind::ManualTrial {
            existing
                .next_fire_at_ms
                .filter(|&n| n > commit.ts_ms)
                .or(commit.next_fire_at_ms_if_enabled)
        } else {
            commit.next_fire_at_ms_if_enabled
        }
    } else {
        None
    };

    let payload_json = serde_json::to_string(&existing.payload)
        .map_err(|e| DbError::WriteFailed(format!("serialize cron fired payload: {e}")))?;

    tx.execute(
        "UPDATE cron_jobs
         SET run_count = ?2, enabled = ?3, payload_json = ?4, last_fired_at_ms = ?5, next_fire_at_ms = ?6
         WHERE cron_id = ?1",
        params![
            &existing.cron_id,
            i64::from(existing.run_count),
            if existing.enabled { 1i64 } else { 0i64 },
            payload_json,
            existing.last_fired_at_ms,
            existing.next_fire_at_ms,
        ],
    )
    .map_err(map_rusqlite_error)?;

    let jobs = load_cron_jobs_conn(tx, None)?;
    let fired_envelope = insert_event_row(
        tx,
        host_id,
        Some(existing.project_id.clone()),
        Some(commit.run.task_id.clone()),
        None,
        commit.ts_ms,
        commit.cmd_id,
        DomainEvent::CronJobFired {
            cron_id: existing.cron_id.clone(),
            run: commit.run,
        },
    )?;

    let updated_envelope = insert_event_row(
        tx,
        host_id,
        Some(existing.project_id.clone()),
        None,
        None,
        commit.ts_ms,
        commit.cmd_id,
        DomainEvent::CronJobsUpdated { jobs: jobs.clone() },
    )?;

    if let (Some(cmd_id), Some(client_pk)) = (commit.cmd_id, commit.client_pubkey.as_deref()) {
        tx.execute(
            "INSERT OR IGNORE INTO cmd_dedup_log(client_cmd_id, client_pubkey_hex, result_seq, applied_at_ms)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                cmd_id.to_string(),
                client_pk,
                updated_envelope.event_seq as i64,
                commit.ts_ms,
            ],
        )
        .map_err(map_rusqlite_error)?;
    }

    Ok(RecordCronFiredOutcome::Recorded {
        job: Box::new(existing),
        jobs,
        fired_envelope: Box::new(fired_envelope),
        updated_envelope: Box::new(updated_envelope),
    })
}

fn execute_advance_cron_job_schedule_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    cron_id: &str,
    enabled: bool,
    next_fire_at_ms: Option<i64>,
    ts_ms: i64,
) -> Result<Option<EventEnvelope>, DbError> {
    let project_id: String = match tx.query_row(
        "SELECT project_id FROM cron_jobs WHERE cron_id = ?1",
        params![cron_id],
        |r| r.get(0),
    ) {
        Ok(pid) => pid,
        Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(None),
        Err(e) => return Err(map_rusqlite_error(e)),
    };

    tx.execute(
        "UPDATE cron_jobs SET enabled = ?2, next_fire_at_ms = ?3 WHERE cron_id = ?1",
        params![cron_id, if enabled { 1i64 } else { 0i64 }, next_fire_at_ms],
    )
    .map_err(map_rusqlite_error)?;

    let jobs = load_cron_jobs_conn(tx, None)?;
    let envelope = insert_event_row(
        tx,
        host_id,
        Some(project_id),
        None,
        None,
        ts_ms,
        None,
        DomainEvent::CronJobsUpdated { jobs },
    )?;
    Ok(Some(envelope))
}

fn execute_set_task_mute_idempotent_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    task_id: &str,
    muted_until_ms: Option<i64>,
    ts_ms: i64,
) -> Result<SetTaskMuteOutcome, DbError> {
    let cmd_id_str = cmd_id.to_string();
    {
        let mut stmt = tx
            .prepare_cached("SELECT result_seq FROM cmd_dedup_log WHERE client_cmd_id = ?1")
            .map_err(map_rusqlite_error)?;
        match stmt.query_row(params![&cmd_id_str], |r| r.get::<_, i64>(0)) {
            Ok(seq) => {
                return Ok(SetTaskMuteOutcome::Duplicate {
                    result_seq: seq.max(0) as u64,
                });
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }
    }

    let (project_id, status_s): (String, String) = match tx.query_row(
        "SELECT project_id, status FROM tasks WHERE task_id = ?1",
        params![task_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    ) {
        Ok(row) => row,
        Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(SetTaskMuteOutcome::TaskNotFound),
        Err(e) => return Err(map_rusqlite_error(e)),
    };

    let status = parse_task_status(&status_s);
    if matches!(status, TaskStatus::Completed | TaskStatus::Cancelled) {
        return Ok(SetTaskMuteOutcome::TaskTerminal);
    }

    let normalized_mute = match muted_until_ms {
        Some(-1) => Some(-1),
        Some(until) if until > 0 => Some(until),
        _ => None,
    };

    tx.execute(
        "UPDATE tasks SET muted_until_ms = ?2, updated_at_ms = ?3 WHERE task_id = ?1",
        params![task_id, normalized_mute, ts_ms],
    )
    .map_err(map_rusqlite_error)?;

    let envelope = insert_event_row(
        tx,
        host_id,
        Some(project_id),
        Some(task_id.to_owned()),
        None,
        ts_ms,
        Some(cmd_id),
        DomainEvent::TaskMuteUpdated {
            muted_until_ms: normalized_mute,
        },
    )?;

    let seq_i64 = i64::try_from(envelope.event_seq)
        .map_err(|_| DbError::InvalidArgument("event_seq exceeded i64::MAX".into()))?;
    tx.execute(
        "INSERT INTO cmd_dedup_log(client_cmd_id, client_pubkey_hex, result_seq, applied_at_ms)
         VALUES (?1, ?2, ?3, ?4)",
        params![cmd_id_str, client_pubkey, seq_i64, ts_ms],
    )
    .map_err(map_rusqlite_error)?;

    Ok(SetTaskMuteOutcome::Applied {
        envelope: Box::new(envelope),
        muted_until_ms: normalized_mute,
    })
}

fn execute_set_task_archived_idempotent_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    task_id: &str,
    archive: bool,
    ts_ms: i64,
) -> Result<SetTaskArchivedOutcome, DbError> {
    let cmd_id_str = cmd_id.to_string();
    {
        let mut stmt = tx
            .prepare_cached("SELECT result_seq FROM cmd_dedup_log WHERE client_cmd_id = ?1")
            .map_err(map_rusqlite_error)?;
        match stmt.query_row(params![&cmd_id_str], |r| r.get::<_, i64>(0)) {
            Ok(seq) => {
                return Ok(SetTaskArchivedOutcome::Duplicate {
                    result_seq: seq.max(0) as u64,
                });
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }
    }

    let (project_id, status_s, existing_archived_at_ms): (String, String, Option<i64>) =
        match tx.query_row(
            "SELECT project_id, status, archived_at_ms FROM tasks WHERE task_id = ?1",
            params![task_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ) {
            Ok(row) => row,
            Err(rusqlite::Error::QueryReturnedNoRows) => {
                return Ok(SetTaskArchivedOutcome::TaskNotFound);
            }
            Err(e) => return Err(map_rusqlite_error(e)),
        };

    let status = parse_task_status(&status_s);
    if (archive || existing_archived_at_ms.is_none()) && !is_archivable_terminal_status(status) {
        return Ok(SetTaskArchivedOutcome::TaskNotTerminal);
    }

    let new_archived_at_ms = if archive {
        Some(existing_archived_at_ms.unwrap_or(ts_ms))
    } else {
        None
    };

    // Never execute `DELETE FROM event_log` (`S-30` Non-Goals / `CS-10`).
    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    sp.execute(
        "UPDATE tasks SET archived_at_ms = ?2, updated_at_ms = ?3 WHERE task_id = ?1",
        params![task_id, new_archived_at_ms, ts_ms],
    )
    .map_err(map_rusqlite_error)?;

    let envelope = insert_event_row(
        &sp,
        host_id,
        Some(project_id),
        Some(task_id.to_owned()),
        None,
        ts_ms,
        Some(cmd_id),
        DomainEvent::TaskArchived {
            archived: archive,
            archived_at_ms: new_archived_at_ms,
        },
    )?;

    let seq_i64 = i64::try_from(envelope.event_seq)
        .map_err(|_| DbError::InvalidArgument("event_seq exceeded i64::MAX".into()))?;
    sp.execute(
        "INSERT INTO cmd_dedup_log(client_cmd_id, client_pubkey_hex, result_seq, applied_at_ms)
         VALUES (?1, ?2, ?3, ?4)",
        params![cmd_id_str, client_pubkey, seq_i64, ts_ms],
    )
    .map_err(map_rusqlite_error)?;
    sp.commit().map_err(map_rusqlite_error)?;

    Ok(SetTaskArchivedOutcome::Applied {
        envelope: Box::new(envelope),
        archived: archive,
        archived_at_ms: new_archived_at_ms,
    })
}

#[allow(clippy::too_many_arguments)]
fn execute_record_worktree_gc_executed_idempotent_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    cleaned_task_ids: Vec<String>,
    skipped_dirty_task_ids: Vec<String>,
    freed_bytes: u64,
    ts_ms: i64,
) -> Result<RecordWorktreeGcOutcome, DbError> {
    let cmd_id_str = cmd_id.to_string();
    {
        let mut stmt = tx
            .prepare_cached("SELECT result_seq FROM cmd_dedup_log WHERE client_cmd_id = ?1")
            .map_err(map_rusqlite_error)?;
        match stmt.query_row(params![&cmd_id_str], |r| r.get::<_, i64>(0)) {
            Ok(seq) => {
                return Ok(RecordWorktreeGcOutcome::Duplicate {
                    result_seq: seq.max(0) as u64,
                });
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }
    }

    // Never delete from `tasks` or `event_log`; only clear reclaimed `worktree_path`,
    // `turn_checkpoints`, and `task_assets` metadata (`S-30` §一 #3 / `FD-4` §4.1).
    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    for tid in &cleaned_task_ids {
        sp.execute(
            "UPDATE tasks SET worktree_path = NULL, updated_at_ms = ?2 WHERE task_id = ?1",
            params![tid, ts_ms],
        )
        .map_err(map_rusqlite_error)?;
        sp.execute(
            "DELETE FROM turn_checkpoints WHERE task_id = ?1",
            params![tid],
        )
        .map_err(map_rusqlite_error)?;
        sp.execute("DELETE FROM task_assets WHERE task_id = ?1", params![tid])
            .map_err(map_rusqlite_error)?;
    }

    let envelope = insert_event_row(
        &sp,
        host_id,
        None,
        None,
        None,
        ts_ms,
        Some(cmd_id),
        DomainEvent::WorktreeGcExecuted {
            cleaned_task_ids,
            skipped_dirty_task_ids,
            freed_bytes,
        },
    )?;

    let seq_i64 = i64::try_from(envelope.event_seq)
        .map_err(|_| DbError::InvalidArgument("event_seq exceeded i64::MAX".into()))?;
    sp.execute(
        "INSERT INTO cmd_dedup_log(client_cmd_id, client_pubkey_hex, result_seq, applied_at_ms)
         VALUES (?1, ?2, ?3, ?4)",
        params![cmd_id_str, client_pubkey, seq_i64, ts_ms],
    )
    .map_err(map_rusqlite_error)?;
    sp.commit().map_err(map_rusqlite_error)?;

    Ok(RecordWorktreeGcOutcome::Applied {
        envelope: Box::new(envelope),
    })
}

fn execute_import_v1_projects_idempotent_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    entries: Vec<V1ProjectImportCommitEntry>,
    pre_skipped_count: u32,
    ts_ms: i64,
) -> Result<ImportV1ProjectsOutcome, DbError> {
    let cmd_id_str = cmd_id.to_string();
    {
        let mut stmt = tx
            .prepare_cached("SELECT result_seq FROM cmd_dedup_log WHERE client_cmd_id = ?1")
            .map_err(map_rusqlite_error)?;
        match stmt.query_row(params![&cmd_id_str], |r| r.get::<_, i64>(0)) {
            Ok(seq) => {
                return Ok(ImportV1ProjectsOutcome::Duplicate {
                    result_seq: seq.max(0) as u64,
                });
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }
    }

    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let mut imported_projects = Vec::new();
    let mut envelopes = Vec::new();
    let mut skipped_count = pre_skipped_count;

    for entry in entries {
        let already_exists: bool = sp
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM projects WHERE repo_path = ?1)",
                params![&entry.repo_path],
                |r| r.get::<_, i64>(0),
            )
            .map_err(map_rusqlite_error)?
            != 0;
        if already_exists {
            skipped_count = skipped_count.saturating_add(1);
            continue;
        }

        let safe_json = serde_json::to_string(&entry.safe_commands)
            .map_err(|e| DbError::WriteFailed(format!("encode safe_commands: {e}")))?;
        let fallback_json = serde_json::to_string(&entry.fallback_chain)
            .map_err(|e| DbError::WriteFailed(format!("encode fallback_chain: {e}")))?;
        sp.execute(
            "INSERT INTO projects(project_id, name, repo_path, github_repo, default_branch, safe_commands_json, fallback_chain_json, created_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                &entry.project_id,
                &entry.name,
                &entry.repo_path,
                &entry.github_repo,
                &entry.default_branch,
                safe_json,
                fallback_json,
                ts_ms
            ],
        )
        .map_err(map_rusqlite_error)?;

        let summary = ProjectSummary {
            project_id: entry.project_id.clone(),
            name: entry.name,
            repo_path: entry.repo_path,
            github_repo: entry.github_repo,
            default_branch: entry.default_branch,
            safe_commands: entry.safe_commands,
            deploy_command: None,
            max_concurrent: 3,
            fallback_chain: entry.fallback_chain,
            created_at_ms: ts_ms,
        };
        let reg_env = insert_event_row(
            &sp,
            host_id,
            Some(summary.project_id.clone()),
            None,
            None,
            ts_ms,
            Some(cmd_id),
            DomainEvent::ProjectRegistered {
                project: summary.clone(),
            },
        )?;
        envelopes.push(reg_env);
        imported_projects.push(summary);
    }

    let imported_count = u32::try_from(imported_projects.len()).unwrap_or(u32::MAX);
    let summary_env = insert_event_row(
        &sp,
        host_id,
        None,
        None,
        None,
        ts_ms,
        Some(cmd_id),
        DomainEvent::V1ProjectsImported {
            imported_count,
            skipped_count,
        },
    )?;
    let seq_i64 = i64::try_from(summary_env.event_seq)
        .map_err(|_| DbError::InvalidArgument("event_seq exceeded i64::MAX".into()))?;
    envelopes.push(summary_env);

    sp.execute(
        "INSERT INTO cmd_dedup_log(client_cmd_id, client_pubkey_hex, result_seq, applied_at_ms)
         VALUES (?1, ?2, ?3, ?4)",
        params![cmd_id_str, client_pubkey, seq_i64, ts_ms],
    )
    .map_err(map_rusqlite_error)?;
    sp.commit().map_err(map_rusqlite_error)?;

    Ok(ImportV1ProjectsOutcome::Applied {
        imported_projects,
        imported_count,
        skipped_count,
        envelopes,
    })
}

fn execute_record_cutover_signoff_idempotent_tx(
    tx: &mut rusqlite::Transaction<'_>,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    checklist_digest_blake3: String,
    note: Option<String>,
    ts_ms: i64,
) -> Result<RecordCutoverSignOffOutcome, DbError> {
    let cmd_id_str = cmd_id.to_string();
    {
        let mut stmt = tx
            .prepare_cached("SELECT result_seq FROM cmd_dedup_log WHERE client_cmd_id = ?1")
            .map_err(map_rusqlite_error)?;
        match stmt.query_row(params![&cmd_id_str], |r| r.get::<_, i64>(0)) {
            Ok(seq) => {
                return Ok(RecordCutoverSignOffOutcome::Duplicate {
                    result_seq: seq.max(0) as u64,
                });
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }
    }

    let record = StoredCutoverSignOffRecord {
        signed_off_at_ms: ts_ms,
        checklist_digest_blake3: checklist_digest_blake3.clone(),
        note: note.clone(),
        signed_by_client_pubkey: Some(client_pubkey.to_owned()),
    };
    let encoded = serde_json::to_string(&record)
        .map_err(|e| DbError::WriteFailed(format!("encode cutover_signoff: {e}")))?;

    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    sp.execute(
        "INSERT INTO host_settings(key, value_json, updated_at_ms)
         VALUES ('cutover_signoff', ?1, ?2)
         ON CONFLICT(key) DO UPDATE SET
           value_json = excluded.value_json,
           updated_at_ms = excluded.updated_at_ms",
        params![encoded, ts_ms],
    )
    .map_err(map_rusqlite_error)?;

    let envelope = insert_event_row(
        &sp,
        host_id,
        None,
        None,
        None,
        ts_ms,
        Some(cmd_id),
        DomainEvent::CutoverSignOffUpdated {
            signed_off_at_ms: ts_ms,
            checklist_digest_blake3,
            note,
        },
    )?;

    let seq_i64 = i64::try_from(envelope.event_seq)
        .map_err(|_| DbError::InvalidArgument("event_seq exceeded i64::MAX".into()))?;
    sp.execute(
        "INSERT INTO cmd_dedup_log(client_cmd_id, client_pubkey_hex, result_seq, applied_at_ms)
         VALUES (?1, ?2, ?3, ?4)",
        params![cmd_id_str, client_pubkey, seq_i64, ts_ms],
    )
    .map_err(map_rusqlite_error)?;
    sp.commit().map_err(map_rusqlite_error)?;

    Ok(RecordCutoverSignOffOutcome::Applied {
        record,
        envelope: Box::new(envelope),
    })
}

fn fail_writer_cmd(cmd: WriterCommand, err: DbError) {
    match cmd {
        WriterCommand::CommitIdempotent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::AppendSystemEvents { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::UpsertSession { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::UpdateSessionLineageBridge { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::MarkSessionHandoffConsumed { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::ResetActiveSession { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::UpsertTaskAsset { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::CreatePendingApproval { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::HibernatePendingApproval { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::SubmitDiffCommentsBatchIdempotent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::RecordConvergedDedup { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::CommitCrossHarnessHandoffIdempotent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::CommitSafeSwitchbackUpdateIdempotent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::CommitExternalTakeoverIdempotent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::CommitExternalSessionSyncIdempotent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::CommitGoalControlIdempotent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::CommitGoalSettlement { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::CommitPlanSubmitted { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::CommitPlanDecisionIdempotent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::UpsertTeamTemplateIdempotent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::DeleteTeamTemplateIdempotent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::CommitTeamTopologyUpdate { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::CommitAgentsMdProposal { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::CommitAgentsMdDecisionIdempotent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::CommitSupervisorPatrolEvent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::CommitResolveSupervisorEscalationIdempotent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::CommitDesignAssetProduced { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::CommitAdoptAssetIdempotent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::UpsertCronJobIdempotent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::SetCronJobEnabledIdempotent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::DeleteCronJobIdempotent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::RecordCronJobFired { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::AdvanceCronJobSchedule { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::SetTaskMuteIdempotent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::SetTaskArchivedIdempotent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::RecordWorktreeGcExecutedIdempotent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::ImportV1ProjectsIdempotent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::RecordCutoverSignOffIdempotent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::PutRawHostSetting { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::SetTaskSystemHidden { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::AppendLearningEpisode { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::UpsertLearningItemIdempotent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::RollbackLearningRevisionIdempotent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::DeleteLearningItemIdempotent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::SyncGlobalMemoryBundleIdempotent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::RecordSessionLearningAttribution { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::RecordHarnessRoutingOutcome { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::PutSelfEvolutionConfig { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::UpdateSelfEvolutionConfigIdempotent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::MarkLearningEpisodesStatus { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::ReplaceProjectFeatureTreeIdempotent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::UpdateFeatureNodeScheduleOutcome { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::UpdateProjectOptimizationConfigIdempotent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::UpsertOptimizationFindingIdempotent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::ClaimFindingsForNode { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::SettleClaimedFindingsForRun { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::UpsertOptimizationRun { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::CommitOptimizationRunEventIdempotent { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::BackfillOptimizationRunDiffSnapshot { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::UpsertTurnCheckpoint { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::PruneTurnCheckpointsKeepLatest { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::IndexFtsBatch {
            reply: Some(reply), ..
        }
        | WriterCommand::FlushAllFts { reply } => {
            let _ = reply.send(Err(err));
        }
        WriterCommand::IndexFtsBatch { reply: None, .. } => {}
    }
}

fn record_if_busy(err: &rusqlite::Error, busy_count: &AtomicUsize) {
    if let rusqlite::Error::SqliteFailure(code, _) = err
        && (code.code == rusqlite::ErrorCode::DatabaseBusy
            || code.code == rusqlite::ErrorCode::DatabaseLocked)
    {
        busy_count.fetch_add(1, Ordering::Relaxed);
    }
}

pub(crate) fn client_form_str(form: ClientForm) -> &'static str {
    match form {
        ClientForm::DesktopNative => "desktop_native",
        ClientForm::MobilePwa => "mobile_pwa",
    }
}

pub(crate) fn parse_client_form(s: &str) -> ClientForm {
    match s {
        "mobile_pwa" => ClientForm::MobilePwa,
        _ => ClientForm::DesktopNative,
    }
}

pub(crate) fn work_mode_str(mode: WorkMode) -> &'static str {
    match mode {
        WorkMode::Worktree => "worktree",
        WorkMode::MainDir => "main_dir",
    }
}

pub(crate) fn parse_work_mode(s: &str) -> WorkMode {
    match s {
        "main_dir" => WorkMode::MainDir,
        _ => WorkMode::Worktree,
    }
}

pub(crate) fn task_status_str(status: TaskStatus) -> &'static str {
    match status {
        TaskStatus::Queued => "queued",
        TaskStatus::Planning => "planning",
        TaskStatus::Running => "running",
        TaskStatus::AwaitingApproval => "awaiting_approval",
        TaskStatus::PausedStandby => "paused_standby",
        TaskStatus::UnderReview => "under_review",
        TaskStatus::Completed => "completed",
        TaskStatus::Failed => "failed",
        TaskStatus::Cancelled => "cancelled",
    }
}

pub(crate) fn parse_task_status(s: &str) -> TaskStatus {
    match s {
        "planning" => TaskStatus::Planning,
        "running" => TaskStatus::Running,
        "awaiting_approval" => TaskStatus::AwaitingApproval,
        "paused_standby" => TaskStatus::PausedStandby,
        "under_review" => TaskStatus::UnderReview,
        "completed" => TaskStatus::Completed,
        "failed" => TaskStatus::Failed,
        "cancelled" => TaskStatus::Cancelled,
        _ => TaskStatus::Queued,
    }
}

pub(crate) fn permission_level_str(level: PermissionLevel) -> &'static str {
    match level {
        PermissionLevel::ReadOnly => "read_only",
        PermissionLevel::Supervised => "supervised",
        PermissionLevel::FullAuto => "full_auto",
    }
}

pub(crate) fn parse_permission_level(s: &str) -> PermissionLevel {
    match s {
        "read_only" => PermissionLevel::ReadOnly,
        "full_auto" => PermissionLevel::FullAuto,
        _ => PermissionLevel::Supervised,
    }
}

pub(crate) fn disposal_policy_str(policy: DisposalPolicy) -> &'static str {
    match policy {
        DisposalPolicy::CreatePr => "create_pr",
        DisposalPolicy::Merge => "merge",
        DisposalPolicy::MergeAndPush => "merge_and_push",
        DisposalPolicy::MergePushDeploy => "merge_push_deploy",
        DisposalPolicy::KeepWorktree => "keep_worktree",
    }
}

pub(crate) fn parse_disposal_policy(s: &str) -> DisposalPolicy {
    match s {
        "merge" => DisposalPolicy::Merge,
        "merge_and_push" => DisposalPolicy::MergeAndPush,
        "merge_push_deploy" => DisposalPolicy::MergePushDeploy,
        "keep_worktree" => DisposalPolicy::KeepWorktree,
        _ => DisposalPolicy::CreatePr,
    }
}

pub(crate) fn role_slot_str(role: &RoleSlot) -> std::borrow::Cow<'static, str> {
    match role {
        RoleSlot::Orchestrator => std::borrow::Cow::Borrowed("orchestrator"),
        RoleSlot::Designer => std::borrow::Cow::Borrowed("designer"),
        RoleSlot::Implementer => std::borrow::Cow::Borrowed("implementer"),
        RoleSlot::Reviewer => std::borrow::Cow::Borrowed("reviewer"),
        RoleSlot::Supervisor => std::borrow::Cow::Borrowed("supervisor"),
        RoleSlot::Custom(name) => std::borrow::Cow::Owned(format!("custom:{name}")),
    }
}

pub(crate) fn parse_role_slot(s: &str) -> RoleSlot {
    if let Some(custom) = s.strip_prefix("custom:") {
        return RoleSlot::Custom(custom.to_owned());
    }
    match s {
        "orchestrator" => RoleSlot::Orchestrator,
        "designer" => RoleSlot::Designer,
        "reviewer" => RoleSlot::Reviewer,
        "supervisor" => RoleSlot::Supervisor,
        _ => RoleSlot::Implementer,
    }
}

pub(crate) fn harness_kind_str(harness: HarnessKind) -> &'static str {
    match harness {
        HarnessKind::Codex => "codex",
        HarnessKind::Claude => "claude",
        HarnessKind::Droid => "droid",
        HarnessKind::Agy => "agy",
    }
}

pub(crate) fn parse_harness_kind(s: &str) -> HarnessKind {
    match s {
        "codex" => HarnessKind::Codex,
        "droid" => HarnessKind::Droid,
        "agy" => HarnessKind::Agy,
        _ => HarnessKind::Claude,
    }
}

pub(crate) fn effort_level_str(effort: EffortLevel) -> &'static str {
    match effort {
        EffortLevel::Low => "low",
        EffortLevel::Medium => "medium",
        EffortLevel::High => "high",
        EffortLevel::Xhigh => "xhigh",
        EffortLevel::Max => "max",
    }
}

pub(crate) fn parse_effort_level(s: &str) -> EffortLevel {
    match s {
        "low" => EffortLevel::Low,
        "medium" => EffortLevel::Medium,
        "xhigh" => EffortLevel::Xhigh,
        "max" => EffortLevel::Max,
        _ => EffortLevel::High,
    }
}

pub(crate) fn asset_state_str(state: AssetState) -> &'static str {
    match state {
        AssetState::Ready => "ready",
        AssetState::Pending => "pending",
        AssetState::Adopted => "adopted",
        AssetState::Rejected => "rejected",
    }
}

pub(crate) fn parse_asset_state(s: &str) -> AssetState {
    match s {
        "pending" => AssetState::Pending,
        "adopted" => AssetState::Adopted,
        "rejected" => AssetState::Rejected,
        _ => AssetState::Ready,
    }
}

pub(crate) fn risk_level_str(risk: RiskLevel) -> &'static str {
    match risk {
        RiskLevel::Low => "low",
        RiskLevel::Medium => "medium",
        RiskLevel::High => "high",
        RiskLevel::Critical => "critical",
    }
}

pub(crate) fn parse_risk_level(s: &str) -> RiskLevel {
    match s {
        "low" => RiskLevel::Low,
        "high" => RiskLevel::High,
        "critical" => RiskLevel::Critical,
        _ => RiskLevel::Medium,
    }
}

pub(crate) fn approval_resolution_status_str(res: ApprovalResolution) -> &'static str {
    match res {
        ApprovalResolution::AllowOnce | ApprovalResolution::AllowSession => "approved",
        ApprovalResolution::Reject => "rejected",
    }
}

pub(crate) fn quota_health_str(health: QuotaHealth) -> &'static str {
    match health {
        QuotaHealth::Healthy => "healthy",
        QuotaHealth::Warning => "warning",
        QuotaHealth::Exhausted => "exhausted",
    }
}

pub(crate) fn parse_quota_health(s: &str) -> QuotaHealth {
    match s {
        "warning" => QuotaHealth::Warning,
        "exhausted" => QuotaHealth::Exhausted,
        _ => QuotaHealth::Healthy,
    }
}

pub(crate) fn sanitize_usage_pct(raw: f32) -> f32 {
    if raw.is_finite() {
        raw.clamp(0.0, 100.0)
    } else {
        0.0
    }
}
