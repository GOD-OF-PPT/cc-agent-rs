//! L2 local SQLite WAL single-writer Actor, Host SSoT, Desktop Client multi-host replica,
//! and asynchronous FTS5 `trigram` indexer (`S-03` / `SR-04`).

pub mod error;
pub mod fts;
pub mod host_store;
pub mod memory_store;
pub mod optimizer_store;
pub mod replica_store;

pub use error::DbError;
pub use fts::{build_matched_snippet, build_snippet, escape_fts5_phrase, escape_like_contains};
pub use memory_store::{
    DeleteLearningItemOutcome, RollbackLearningRevisionOutcome, SyncGlobalMemoryBundleOutcome,
    UpdateSelfEvolutionConfigOutcome, UpsertLearningItemOutcome, compute_semantic_similarity,
    strip_project_specific_paths,
};
pub use optimizer_store::{
    CommitOptimizationRunOutcome, FeatureNodeScheduleOutcomeUpdate, ReplaceFeatureTreeOutcome,
    SettleFindingsOutcome, StoredOptimizationRunRecord, UpdateOptimizationConfigOutcome,
    UpsertOptimizationFindingOutcome, validate_feature_tree_nodes,
};
pub use host_store::{
    AdoptAssetCommitOutcome, AgentsMdDecisionCommit, AgentsMdDecisionOutcome, CommitOutcome,
    CompactRecentEventSummary, CompactTaskMcpStatus, CrossHarnessHandoffCommit,
    DeleteCronJobOutcome, DeleteTeamTemplateOutcome, DesignAssetCommit, DesignAssetCommitOutcome,
    ExternalSessionSyncCommit, ExternalTakeoverCommit, GoalControlCommit, HOST_SCHEMA_SQL,
    HostMutation, HostStore, ImportV1ProjectsOutcome, MAX_BEFORE_LIMIT, MAX_REPLAY_LIMIT,
    NewHostEvent, PlanDecisionCommit, PlanDecisionOutcome, PlanSubmitCommit,
    RecordCronFiredCommit, RecordCronFiredOutcome, RecordCutoverSignOffOutcome,
    RecordWorktreeGcOutcome, ResolveSupervisorEscalationCommit,
    ResolveSupervisorEscalationOutcome, SHORT_QUERY_SCAN_LIMIT, SUPPORTED_USER_VERSION,
    SetCronEnabledOutcome, SetTaskArchivedOutcome, SetTaskMuteOutcome, SqliteHostStore,
    StoredApprovalRecord, StoredCutoverSignOffRecord, StoredExternalTakeoverMeta,
    StoredQuotaSnapshotRecord, StoredSessionRecord, StoredTaskAssetRecord,
    StoredTaskOrchestrationState, StoredTurnCheckpointRecord, SupervisorPatrolCommit,
    TeamTopologyCommit, UpsertCronJobOutcome, V1ProjectImportCommitEntry,
    is_valid_task_status_transition, parse_external_takeover_meta_from_lineage,
    parse_orchestration_state,
};
pub use replica_store::{
    CLIENT_REPLICA_SCHEMA_SQL, ClientReplicaStore, SqliteClientReplicaStore,
};

use cc_protocol::WIRE_PROTOCOL_MAJOR;

/// Schema revision anchored to the v2.0 Host SSoT & Client Replica contract.
pub const SCHEMA_VERSION: u8 = WIRE_PROTOCOL_MAJOR;
