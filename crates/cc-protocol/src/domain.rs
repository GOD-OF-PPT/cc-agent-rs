use crate::error::{AppError, ErrorCode};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use ts_rs::TS;

/// Serde helper distinguishing omitted JSON keys (`None`) from explicit `null` (`Some(None)`)
/// and present values (`Some(Some(T))`) for partial patch payloads (`S-07` §五, `S-08` §五).
pub(crate) mod double_option {
    use super::*;

    pub fn deserialize<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
    where
        T: Deserialize<'de>,
        D: Deserializer<'de>,
    {
        Deserialize::deserialize(deserializer).map(Some)
    }

    pub fn serialize<T, S>(value: &Option<Option<T>>, serializer: S) -> Result<S::Ok, S::Error>
    where
        T: Serialize,
        S: Serializer,
    {
        match value {
            Some(inner) => inner.serialize(serializer),
            None => serializer.serialize_none(),
        }
    }
}

/// Supported local AI coding CLI runtimes (`CONTEXT.md` -> Harness).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum HarnessKind {
    Codex,
    Claude,
    Agy,
    Droid,
}

/// Reasoning effort tier paired with a harness and model id (`ExecutorTriple`, `domain-spec.md` §2.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum EffortLevel {
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

/// Canonical `(harness, model_id, effort)` tuple (`CONTEXT.md` -> Executor Triple).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ExecutorTriple {
    pub harness: HarnessKind,
    pub model_id: String,
    pub effort: EffortLevel,
}

/// Logical 5-role team slot decoupled from concrete CLI harnesses (`CONTEXT.md` -> Role Slot).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum RoleSlot {
    Orchestrator,
    Designer,
    Implementer,
    Reviewer,
    Supervisor,
    Custom(String),
}

/// Task execution permission level (`FD-3` / `FD-7`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum PermissionLevel {
    ReadOnly,
    Supervised,
    FullAuto,
}

/// Isolated Git worktree vs direct repository main directory (`FD-5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum WorkMode {
    Worktree,
    MainDir,
}

/// Canonical task lifecycle status (`domain-spec.md` §1.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Queued,
    Planning,
    Running,
    AwaitingApproval,
    PausedStandby,
    UnderReview,
    Completed,
    Failed,
    Cancelled,
}

/// Task completion delivery strategy (`UC-08` / `FD-7` §7.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum DisposalPolicy {
    CreatePr,
    Merge,
    MergeAndPush,
    MergePushDeploy,
    KeepWorktree,
}

/// Turn checkpoint file rollback resolution strategy (`FD-4` §4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum RollbackStrategy {
    Clean,
    KeepExternalEdits,
    ForceOverwriteAll,
}

/// Decision submitted for a pending tool approval card (`FD-3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalResolution {
    AllowOnce,
    AllowSession,
    Reject,
}

/// Risk classification for approval cards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    Low,
    Medium,
    High,
    Critical,
}

/// Tool call grouping category for timeline micro-capsules (`domain-spec.md` §1.4 / `FD-2` §2.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum ToolCategory {
    ReadOnly,
    FileEdit,
    ShellExec,
    McpCall,
}

/// Mid-turn steer mechanism selected per harness protocol capability (`FD-2` §2.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum SteerMode {
    NativeLive,
    SoftPreempt,
}

/// Normalized failure category emitted on `TurnFailed` (`domain-spec.md` §1.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum TurnErrorCategory {
    RateLimitExhausted,
    TransientNetwork,
    AuthExpired,
    GuardBlocked,
    ProcessCrashed,
    BootTimeout,
    ContextWindowExceeded,
    Cancelled,
    Other,
}

/// Three-level quota health state (`< 80%` / `>= 80%` / `100%`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum QuotaHealth {
    Healthy,
    Warning,
    Exhausted,
}

/// Stateless supervisor wake-up trigger (`M3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum SupervisorTrigger {
    Event,
    Periodic15m,
    Stall20m,
}

/// Multimodal asset lifecycle state (`FD-2` / `S-27`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum AssetState {
    Ready,
    Pending,
    Adopted,
    Rejected,
}

/// Causality guard reason for skipping a stale offline mailbox command (`FD-6` §6.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum OfflineSkipReason {
    ApprovalAlreadyResolved,
    PlanAlreadyDecided,
    AgentsMdSyncAlreadyDecided,
    EscalationAlreadyResolved,
    CronJobNotFound,
    TaskTerminal,
    TaskNotTerminal,
    TurnSeqStale,
}

/// Side of a unified diff hunk where an inline review comment is anchored (`S-14`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum DiffSide {
    Old,
    New,
}

/// `@file` or `@dir` context mention attached to a prompt (`FD-2` §2.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ContextMention {
    pub rel_path: String,
    pub is_dir: bool,
    #[serde(default)]
    pub start_line: Option<u32>,
    #[serde(default)]
    pub end_line: Option<u32>,
}

/// Six Goal Mode 2.0 control actions (`S-23`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum GoalControlAction {
    Arm { contract_json: String },
    Update { contract_json: String },
    Pause,
    Resume,
    Stop,
    VerifyNow,
}

/// Autonomous Goal Mode 2.0 lifecycle status (`S-23` §五).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum GoalRunStatus {
    ArmedRunning,
    Paused,
    CircuitBroken,
    Completed,
    Stopped,
}

/// Single acceptance criterion entry protected by the `Acceptance Ratchet` (`S-23` §五).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct GoalAcceptanceCriterion {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub passes: bool,
    #[serde(default)]
    pub evidence: String,
    #[serde(default)]
    pub locked: bool,
}

/// Default completion sentinel for `GoalContractDto` (`S-23` §一 / `domain-spec.md` §4.1).
pub fn default_goal_completion_promise() -> String {
    "GOAL_CONTRACT_SATISFIED".to_owned()
}

/// Authoritative Goal Mode 2.0 contract persisted in `tasks.goal_contract_json` (`S-23` §五).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct GoalContractDto {
    pub objective: String,
    #[serde(default)]
    pub acceptance_criteria: Vec<GoalAcceptanceCriterion>,
    #[serde(default)]
    pub verify_command: Option<String>,
    pub max_iterations: u32,
    #[serde(default)]
    pub auto_rotate_context: bool,
    pub context_rotate_percent: u8,
    #[serde(default = "default_goal_completion_promise")]
    pub completion_promise: String,
}

/// Runtime projection of a task's Goal Mode 2.0 contract and ratchet progress (`S-23` §五).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct GoalStateSnapshot {
    pub contract: GoalContractDto,
    pub status: GoalRunStatus,
    pub current_iteration: u32,
    #[serde(default)]
    pub context_usage_pct: f32,
    #[serde(default)]
    pub last_verify_exit_code: Option<i32>,
    #[serde(default)]
    pub last_verify_output_excerpt: Option<String>,
    #[serde(default)]
    pub consecutive_stalled_turns: u32,
    #[serde(default)]
    pub status_reason: Option<String>,
}

/// Execution status of a single DAG step inside a `PlanDagSnapshot` (`S-24` §五 / `S-25`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum PlanStepStatus {
    #[default]
    Pending,
    Dispatched,
    Running,
    Completed,
    ChangesRequested,
    Failed,
}

/// Human approval decision status for an orchestration execution plan (`S-24` §五).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum PlanDecisionStatus {
    #[default]
    PendingApproval,
    Approved,
    RevisionRequested,
}

/// Single step node in a validated topological DAG execution plan (`S-24` §五).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct PlanStepNode {
    pub step_no: u32,
    pub title: String,
    pub role: RoleSlot,
    pub goal: String,
    #[serde(default)]
    pub depends_on: Vec<u32>,
    #[serde(default)]
    pub design_artifact_id: Option<String>,
    #[serde(default)]
    pub status: PlanStepStatus,
}

/// Authoritative DAG plan snapshot persisted in `tasks.team_template_json` (`S-24` §五).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct PlanDagSnapshot {
    pub plan_id: String,
    pub task_id: String,
    #[serde(default)]
    pub summary: Option<String>,
    pub steps: Vec<PlanStepNode>,
    pub status: PlanDecisionStatus,
    #[serde(default)]
    pub feedback: Option<String>,
    #[serde(default)]
    pub decided_by: Option<String>,
    pub created_at_ms: i64,
    #[serde(default)]
    pub decided_at_ms: Option<i64>,
}

/// Built-in factory flagship 5-role team template identifier (`S-25` §一 & §五).
pub const BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID: &str = "builtin-flagship-5-role";

/// Role-to-executor binding decoupled from concrete CLI harnesses (`S-25` §五 / `domain-spec.md` §5.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct RoleSlotBinding {
    pub role: RoleSlot,
    pub primary_triple: ExecutorTriple,
    #[serde(default)]
    pub channel_id: Option<String>,
    #[serde(default)]
    pub fallback_triples: Vec<ExecutorTriple>,
    pub permission_level: PermissionLevel,
}

/// Reusable 5-role decoupled team template stored in `team_templates` (`S-25` §五).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct TeamTemplateDto {
    pub template_id: String,
    pub name: String,
    pub bindings: Vec<RoleSlotBinding>,
    #[serde(default)]
    pub is_builtin: bool,
    pub updated_at_ms: i64,
}

/// Factory default flagship 5-role decoupled team template (`S-25` §一 #1).
/// `Reviewer` and `Supervisor` are constitutionally locked to `PermissionLevel::ReadOnly`.
pub fn builtin_team_templates() -> Vec<TeamTemplateDto> {
    vec![TeamTemplateDto {
        template_id: BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID.to_owned(),
        name: "旗舰 5 角色全栈团队（默认）".to_owned(),
        bindings: vec![
            RoleSlotBinding {
                role: RoleSlot::Orchestrator,
                primary_triple: ExecutorTriple {
                    harness: HarnessKind::Claude,
                    model_id: "claude-opus-5-5".to_owned(),
                    effort: EffortLevel::High,
                },
                channel_id: Some("default".to_owned()),
                fallback_triples: vec![ExecutorTriple {
                    harness: HarnessKind::Agy,
                    model_id: "claude-opus-5-5-high".to_owned(),
                    effort: EffortLevel::High,
                }],
                permission_level: PermissionLevel::Supervised,
            },
            RoleSlotBinding {
                role: RoleSlot::Designer,
                primary_triple: ExecutorTriple {
                    harness: HarnessKind::Codex,
                    model_id: "gpt-6.2-sol".to_owned(),
                    effort: EffortLevel::High,
                },
                channel_id: Some("default".to_owned()),
                fallback_triples: vec![],
                permission_level: PermissionLevel::Supervised,
            },
            RoleSlotBinding {
                role: RoleSlot::Implementer,
                primary_triple: ExecutorTriple {
                    harness: HarnessKind::Agy,
                    model_id: "claude-opus-5-5-high".to_owned(),
                    effort: EffortLevel::High,
                },
                channel_id: Some("default".to_owned()),
                fallback_triples: vec![
                    ExecutorTriple {
                        harness: HarnessKind::Claude,
                        model_id: "claude-opus-5-5".to_owned(),
                        effort: EffortLevel::High,
                    },
                    ExecutorTriple {
                        harness: HarnessKind::Codex,
                        model_id: "gpt-6.2-sol".to_owned(),
                        effort: EffortLevel::Xhigh,
                    },
                ],
                permission_level: PermissionLevel::Supervised,
            },
            RoleSlotBinding {
                role: RoleSlot::Reviewer,
                primary_triple: ExecutorTriple {
                    harness: HarnessKind::Droid,
                    model_id: "claude-opus-5-5".to_owned(),
                    effort: EffortLevel::High,
                },
                channel_id: Some("default".to_owned()),
                fallback_triples: vec![ExecutorTriple {
                    harness: HarnessKind::Claude,
                    model_id: "claude-sonnet-4-6".to_owned(),
                    effort: EffortLevel::High,
                }],
                permission_level: PermissionLevel::ReadOnly,
            },
            RoleSlotBinding {
                role: RoleSlot::Supervisor,
                primary_triple: ExecutorTriple {
                    harness: HarnessKind::Claude,
                    model_id: "claude-sonnet-4-6".to_owned(),
                    effort: EffortLevel::Medium,
                },
                channel_id: Some("default".to_owned()),
                fallback_triples: vec![],
                permission_level: PermissionLevel::ReadOnly,
            },
        ],
        is_builtin: true,
        updated_at_ms: 0,
    }]
}

/// Live runtime state summary for a single `RoleSlot` inside a multi-role team task (`S-25` §五).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct RoleSessionRuntimeSummary {
    pub role: RoleSlot,
    pub resolved_triple: ExecutorTriple,
    pub permission_level: PermissionLevel,
    pub active_process: bool,
    pub waiting_write_lease: bool,
    #[serde(default)]
    pub context_usage_pct: f32,
    pub updated_at_ms: i64,
}

/// Dispatched subtask projection tracking single-Worktree `1W+NR` lease & rework counts (`S-25` §五).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct SubtaskDispatchSummary {
    pub subtask_id: String,
    #[serde(default)]
    pub step_no: Option<u32>,
    pub role: RoleSlot,
    pub resolved_triple: ExecutorTriple,
    pub lease_kind: String,
    pub status: PlanStepStatus,
    #[serde(default)]
    pub rework_count: u32,
    #[serde(default)]
    pub summary: Option<String>,
    pub updated_at_ms: i64,
}

/// Human-gated repository-root `AGENTS.md` Unified Diff sync proposal (`S-25` §五 / `B-04`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct AgentsMdSyncProposalDto {
    pub proposal_id: String,
    pub task_id: String,
    pub proposed_by: RoleSlot,
    pub rationale: String,
    pub baseline_blake3: String,
    pub unified_diff: String,
    pub proposed_content: String,
    pub status: PlanDecisionStatus,
    #[serde(default)]
    pub decided_by: Option<String>,
    pub created_at_ms: i64,
}

/// Severity level for a human-escalated supervisor alert (`S-26` §五).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum SupervisorEscalationSeverity {
    Warning,
    Critical,
}

/// Active or historical supervisor/orchestrator escalation alert (`S-26` §五).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct SupervisorEscalationDto {
    pub escalation_id: String,
    pub task_id: String,
    #[serde(default)]
    pub raised_by: Option<RoleSlot>,
    pub trigger: SupervisorTrigger,
    pub severity: SupervisorEscalationSeverity,
    pub summary: String,
    #[serde(default)]
    pub suggested_action: Option<String>,
    pub acknowledged: bool,
    pub created_at_ms: i64,
}

/// Structured note recorded in `.agents/task/supervisor.md` (`S-26` §五).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct SupervisorNoteEntry {
    pub note_id: String,
    pub trigger: SupervisorTrigger,
    pub summary: String,
    pub escalated: bool,
    pub created_at_ms: i64,
}

/// Real-time runtime status, watermarks, countdowns, and recent note window (max 200) for
/// the stateless read-only Supervisor (`S-26` §五).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct SupervisorStatusSnapshot {
    pub active_flight: bool,
    pub zero_resident_process: bool,
    pub last_inspected_event_seq: u64,
    #[serde(default)]
    pub last_wakeup_at_ms: Option<i64>,
    #[serde(default)]
    pub next_periodic_check_at_ms: Option<i64>,
    #[serde(default)]
    pub stall_deadline_at_ms: Option<i64>,
    pub shared_quota_throttled: bool,
    #[serde(default)]
    pub coalesced_pending_triggers: u32,
    #[serde(default)]
    pub active_escalation: Option<SupervisorEscalationDto>,
    #[serde(default)]
    pub recent_notes: Vec<SupervisorNoteEntry>,
}

/// Full multi-role team topology snapshot projected onto `TaskDetail.team_topology` (`S-25` / `S-26` §五).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct TaskTeamTopologySnapshot {
    pub template_id: String,
    pub template_name: String,
    pub roles: Vec<RoleSessionRuntimeSummary>,
    #[serde(default)]
    pub subtasks: Vec<SubtaskDispatchSummary>,
    #[serde(default)]
    pub agents_md_proposals: Vec<AgentsMdSyncProposalDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub supervisor: Option<SupervisorStatusSnapshot>,
}

/// Client device form factor registered in `authorized_clients`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum ClientForm {
    DesktopNative,
    MobilePwa,
}

/// Authorized client device summary shown in Device Management (`S-04`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct AuthorizedClientSummary {
    pub client_pubkey_hex: String,
    pub x25519_pubkey_hex: String,
    pub device_alias: String,
    pub client_form: ClientForm,
    pub paired_at_ms: i64,
    #[serde(default)]
    pub revoked_at_ms: Option<i64>,
    #[serde(default)]
    pub is_current_device: bool,
}

/// Full-network one-time pairing offer payload encoded in `cc-agent://pair?v=2&...` (`FD-6` §6.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct PairingOfferV2 {
    pub version: u8,
    pub host_id: String,
    pub host_alias: String,
    pub host_ed25519_pub_hex: String,
    pub host_x25519_pub_hex: String,
    #[serde(default)]
    pub iroh_node_id: Option<String>,
    #[serde(default)]
    pub lan_addrs: Vec<String>,
    #[serde(default)]
    pub relay_url: Option<String>,
    pub pairing_slot_id: String,
    pub one_time_token: String,
    pub expires_at_ms: i64,
}

/// Handshake request submitted by a new client to enter 6-digit SAS verification (`S-04`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct PairingHandshakeRequest {
    pub pairing_slot_id: String,
    pub one_time_token: String,
    pub client_ed25519_pub_hex: String,
    pub client_x25519_pub_hex: String,
    pub device_alias: String,
    pub client_form: ClientForm,
}

/// Challenge returned by Host after ephemeral ECDH awaiting human 6-digit SAS confirmation (`S-04`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct PairingChallenge {
    pub pairing_session_id: String,
    pub host_id: String,
    pub host_alias: String,
    pub host_ed25519_pub_hex: String,
    pub host_x25519_pub_hex: String,
    pub sas_code: String,
    pub expires_at_ms: i64,
}

/// Handshake capability bitmap exchanged on connect for minor-version skew (`FD-6` §6.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct HostCapabilities {
    pub protocol_major: u8,
    pub protocol_minor: u8,
    #[serde(default)]
    pub supports_turn_rollback: bool,
    #[serde(default)]
    pub supports_remote_clone: bool,
    #[serde(default)]
    pub supports_rmcp_team: bool,
    #[serde(default)]
    pub supports_str0m_lan: bool,
}

/// Host summary rendered in top bar and multi-host switcher (`ClientBridge::listHosts`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct HostSummary {
    pub host_id: String,
    pub alias: String,
    pub os_kind: String,
    pub online: bool,
    #[serde(default)]
    pub rtt_ms: Option<u32>,
    #[serde(default)]
    pub route_tier: Option<String>,
    pub last_event_seq: u64,
    #[serde(default)]
    pub authorized_device_count: u32,
}

/// Full-text or fallback search hit returned by `HostStore::search_events` & `ClientBridge::searchGlobal`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub host_id: String,
    pub event_seq: u64,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub task_id: Option<String>,
    pub kind: String,
    pub ts_ms: i64,
    pub snippet: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub task_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub host_alias: Option<String>,
}

/// Probed local CLI tool category for Host Doctor (`S-07` §五).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum HostToolKind {
    Claude,
    Codex,
    Agy,
    Droid,
    Git,
    Gh,
}

/// Non-interactive authentication readiness reported by Host Doctor (`S-07` §五).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum HostToolAuthState {
    Ready,
    AuthRequired,
    Unknown,
    NotApplicable,
}

/// Strongly-typed Host Doctor probe entry serialized inside `HostDoctorReport.tools_json` (`S-07` §五).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct HostToolProbeItem {
    pub tool: HostToolKind,
    pub installed: bool,
    #[serde(default)]
    pub binary_path: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    pub auth_state: HostToolAuthState,
    #[serde(default)]
    pub install_hint: Option<String>,
    #[serde(default)]
    pub auth_hint: Option<String>,
}

/// Default warning percentage threshold triggering `QuotaHealth::Warning` & `Shared Quota Guard` (`S-20` §五).
pub const DEFAULT_QUOTA_WARNING_PCT: u8 = 80;

/// Serde default helper for `EffectiveSettings.quota_warning_pct` (`S-20` §五: never falls back to `0`).
pub fn default_quota_warning_pct() -> u8 {
    DEFAULT_QUOTA_WARNING_PCT
}

/// Cross-vendor equivalent model group (`S-20` §五 / `domain-spec.md` §3.1).
///
/// Strictly separate from per-project `fallback_chain`: represents peer-capability models across
/// distinct CLI harnesses (default built-in flagship group `opus-5.5`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct EquivalenceGroup {
    pub id: String,
    pub display_name: String,
    #[serde(default)]
    pub members: Vec<ExecutorTriple>,
    #[serde(default)]
    pub builtin: bool,
}

/// Factory built-in equivalence groups (`S-20` §一 & §五 / `domain-spec.md` §3.1).
pub fn builtin_equivalence_groups() -> Vec<EquivalenceGroup> {
    vec![EquivalenceGroup {
        id: "opus-5.5".to_owned(),
        display_name: "Opus 5.5 旗舰互通组".to_owned(),
        members: vec![
            ExecutorTriple {
                harness: HarnessKind::Claude,
                model_id: "claude-opus-5-5".to_owned(),
                effort: EffortLevel::High,
            },
            ExecutorTriple {
                harness: HarnessKind::Droid,
                model_id: "claude-opus-5-5".to_owned(),
                effort: EffortLevel::High,
            },
            ExecutorTriple {
                harness: HarnessKind::Agy,
                model_id: "claude-opus-5-5-high".to_owned(),
                effort: EffortLevel::High,
            },
        ],
        builtin: true,
    }]
}

/// Factory default ordered project fallback chain (`S-20` §一 & `domain-spec.md` §3.1).
pub fn builtin_project_fallback_chain() -> Vec<ExecutorTriple> {
    vec![
        ExecutorTriple {
            harness: HarnessKind::Codex,
            model_id: "gpt-6.2-sol".to_owned(),
            effort: EffortLevel::Xhigh,
        },
        ExecutorTriple {
            harness: HarnessKind::Agy,
            model_id: "gemini-4-carbon".to_owned(),
            effort: EffortLevel::High,
        },
    ]
}

/// Persisted subscription quota snapshot DTO exposed by `ClientBridge::listQuotas` (`S-20` §五).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct QuotaSnapshotDto {
    pub harness: HarnessKind,
    pub channel_id: String,
    pub usage_pct: f32,
    pub health: QuotaHealth,
    #[serde(default)]
    pub resets_at_ms: Option<i64>,
    pub updated_at_ms: i64,
}

/// Partial update patch for Host SSoT settings (`ClientCommand::UpdateHostSettings`, `S-07` §五, `S-20` §五).
///
/// Optional nullable fields distinguish omitted (`None`, keep existing) from explicit JSON `null`
/// (`Some(None)`, clear setting) and string values (`Some(Some(val))`, update setting).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct HostSettingsPatch {
    #[serde(default, skip_serializing_if = "Option::is_none", with = "double_option")]
    #[ts(optional, type = "string | null")]
    pub relay_url: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub managed_clone_root: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub default_triple: Option<ExecutorTriple>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub permission_level: Option<PermissionLevel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub disposal_policy: Option<DisposalPolicy>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "double_option")]
    #[ts(optional, type = "string | null")]
    pub dnd_start_hhmm: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "double_option")]
    #[ts(optional, type = "string | null")]
    pub dnd_end_hhmm: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "double_option")]
    #[ts(optional, type = "string | null")]
    pub dnd_timezone: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub equivalence_groups: Option<Vec<EquivalenceGroup>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub quota_warning_pct: Option<u8>,
}

/// Dynamically discovered model capability entry for a local Harness (`S-17` §五 / `FD-2`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct HarnessModelDescriptor {
    pub harness: HarnessKind,
    pub canonical_id: String,
    pub display_name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub supported_efforts: Vec<EffortLevel>,
    #[serde(default)]
    pub supports_images: bool,
}

/// Multi-subscription isolated CLI profile channel for a local Harness (`S-19` §五 / `UC-09` / `B-03`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct HarnessChannelDescriptor {
    pub harness: HarnessKind,
    pub channel_id: String,
    pub display_name: String,
    #[serde(default)]
    pub is_default: bool,
}

/// Host environment doctor tool check item (`S-07` / `S-17` / `S-19` / `ClientBridge::getHostDoctor`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct HostDoctorReport {
    pub host_id: String,
    pub service_active: bool,
    pub tools_json: String,
    pub checked_at_ms: i64,
    #[serde(default)]
    pub discovered_models: Vec<HarnessModelDescriptor>,
    #[serde(default)]
    pub channels: Vec<HarnessChannelDescriptor>,
}

/// Effective resolved settings along `Task ?? Project ?? Host` (`FD-7` / `S-07` / `S-20` / `ClientBridge`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct EffectiveSettings {
    pub host_id: String,
    pub default_triple: ExecutorTriple,
    pub permission_level: PermissionLevel,
    pub disposal_policy: DisposalPolicy,
    #[serde(default)]
    pub relay_url: Option<String>,
    #[serde(default)]
    pub managed_clone_root: String,
    #[serde(default)]
    pub dnd_start_hhmm: Option<String>,
    #[serde(default)]
    pub dnd_end_hhmm: Option<String>,
    #[serde(default)]
    pub dnd_timezone: Option<String>,
    #[serde(default = "builtin_equivalence_groups")]
    pub equivalence_groups: Vec<EquivalenceGroup>,
    #[serde(default = "default_quota_warning_pct")]
    pub quota_warning_pct: u8,
}

/// Registered Git project summary synced from Host SSoT (`S-08` §五, `S-20` §五).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSummary {
    pub project_id: String,
    pub name: String,
    pub repo_path: String,
    #[serde(default)]
    pub github_repo: Option<String>,
    pub default_branch: String,
    #[serde(default)]
    pub safe_commands: Vec<String>,
    #[serde(default)]
    pub deploy_command: Option<String>,
    pub max_concurrent: u32,
    #[serde(default)]
    pub fallback_chain: Vec<ExecutorTriple>,
    pub created_at_ms: i64,
}

/// Read-only `200 ms` path normalization & Git preflight result (`S-08` §五).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ProjectPathPreflight {
    pub normalized_path: String,
    pub exists: bool,
    pub is_git_repo: bool,
    #[serde(default)]
    pub detected_branch: Option<String>,
    #[serde(default)]
    pub existing_project_id: Option<String>,
    #[serde(default)]
    pub suggested_name: Option<String>,
}

/// Armed or safe-point-pending automatic switchback state (`S-21` §五 / `domain-spec.md` §3.3 #4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct SafeSwitchbackState {
    pub preferred_triple: ExecutorTriple,
    #[serde(default)]
    pub preferred_channel_id: Option<String>,
    #[serde(default)]
    pub pending_safe_point: bool,
}

/// Fine-grained session trust rule scoped to a single task (`FD-3` §3.2 / `S-13` §五).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct SessionTrustRule {
    pub rule_id: String,
    pub kind: String,
    pub pattern: String,
    pub created_at_ms: i64,
}

/// Task projection summary/detail (`ClientBridge::getTaskDetail` & `listTasks`, `S-09` §五, `S-13` §五, `S-23` §五).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct TaskDetail {
    pub host_id: String,
    pub task_id: String,
    pub project_id: String,
    pub title: String,
    pub work_mode: WorkMode,
    pub status: TaskStatus,
    pub last_turn_seq: u32,
    pub permission_level: PermissionLevel,
    pub default_triple: ExecutorTriple,
    #[serde(default)]
    pub channel_id: Option<String>,
    pub disposal_policy: DisposalPolicy,
    #[serde(default)]
    pub branch_name: Option<String>,
    #[serde(default)]
    pub base_branch: Option<String>,
    #[serde(default)]
    pub worktree_path: Option<String>,
    #[serde(default)]
    pub pending_approval_count: u32,
    #[serde(default)]
    pub session_trust_rules: Vec<SessionTrustRule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub checkpoints: Option<Vec<TurnCheckpointSummary>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub safe_switchback: Option<Box<SafeSwitchbackState>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub external_takeover: Option<Box<ExternalTakeoverInfo>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub goal_state: Option<Box<GoalStateSnapshot>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub active_plan: Option<Box<PlanDagSnapshot>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub team_topology: Option<Box<TaskTeamTopologySnapshot>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub muted_until_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub archived_at_ms: Option<i64>,
    #[serde(default)]
    pub created_at_ms: i64,
    #[serde(default)]
    pub updated_at_ms: i64,
}

/// Summary of a private Git tree checkpoint stored in `turn_checkpoints` (`S-16` §五 / `FD-4`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct TurnCheckpointSummary {
    pub turn_seq: u32,
    pub available: bool,
    #[serde(default)]
    pub oversized_skipped_count: u32,
    pub created_at_ms: i64,
}

/// Structured external-editor drift conflict detail carried with `ROLLBACK_EXTERNAL_DRIFT` (`S-16` §五).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct DriftConflictDetail {
    pub target_turn_seq: u32,
    #[serde(default)]
    pub drifted_files: Vec<String>,
}

/// Semantic syntax highlight token category mapped 1:1 to Design System `--syn-*` tokens (`S-14`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum SyntaxTokenKind {
    Plain,
    Keyword,
    Function,
    Type,
    String,
    Comment,
    Number,
}

/// Typed semantic syntax span serialized inside `DiffViewport.highlighted_tokens_json` (`S-14`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct DiffSyntaxSpan {
    pub text: String,
    pub token: SyntaxTokenKind,
}

/// Changed file entry reported by `WorkspaceInspector` (`S-14` §五 / `SR-08`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ChangedFileSummary {
    pub rel_path: String,
    pub status: String,
    pub additions: u32,
    pub deletions: u32,
    #[serde(default)]
    pub is_binary: bool,
    #[serde(default)]
    pub collapsed_by_default: bool,
    pub blake3_hex: String,
}

/// Inline code review comment anchored to a diff line (`S-14` §五, persisted in `diff_comments`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct DiffCommentItem {
    pub comment_id: String,
    pub task_id: String,
    pub rel_path: String,
    pub line_no: u32,
    pub side: DiffSide,
    pub body: String,
    pub status: String,
    pub created_at_ms: i64,
}

/// Stage-1 viewport slice of a unified diff (`ClientBridge::getDiffViewport`, `S-14` §五 / `SR-08`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct DiffViewport {
    pub rel_path: String,
    pub start_line: u32,
    pub total_lines: u32,
    pub lines: Vec<String>,
    #[serde(default)]
    pub old_line_numbers: Vec<Option<u32>>,
    #[serde(default)]
    pub new_line_numbers: Vec<Option<u32>>,
    #[serde(default)]
    pub is_binary: bool,
    #[serde(default)]
    pub collapsed_by_default: bool,
    #[serde(default)]
    pub highlighted_tokens_json: Option<String>,
}

/// Scoped `/` slash command descriptor (`FD-2` §2.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct SlashCommandItem {
    pub name: String,
    pub description: String,
    pub scope: String,
    #[serde(default)]
    pub template: Option<String>,
}

/// Workspace fuzzy `@file`/`@dir` search result (`FD-2` §2.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFileMatch {
    pub rel_path: String,
    pub is_dir: bool,
    pub score: u32,
}

/// Worktree garbage-collection candidate preview (`FD-7` §7.2 / `S-30` §五).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeGcCandidate {
    pub task_id: String,
    pub branch_name: String,
    pub worktree_path: String,
    pub dirty_protected: bool,
    pub approx_bytes: u64,
    #[serde(default)]
    pub task_title: Option<String>,
    #[serde(default)]
    pub dirty_reason: Option<String>,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub asset_bytes: u64,
}

/// Newly generated Ed25519 + X25519 device identity exported across the WASM/TS boundary (`CS-09`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct GeneratedDeviceIdentity {
    pub ed25519_seed_hex: String,
    pub x25519_seed_hex: String,
    pub ed25519_pubkey_hex: String,
    pub x25519_pubkey_hex: String,
}

/// Non-evictable per-`(hostId, taskId)` state persisted in iOS PWA `pinned_vault` (`FD-1` §1.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct PinnedDraft {
    pub scope_key: String,
    pub text: String,
    #[serde(default)]
    pub mentions_json: Option<String>,
    #[serde(default)]
    pub attachment_hashes: Vec<String>,
    #[serde(default)]
    pub inline_comments_json: Option<String>,
    #[serde(default)]
    pub scroll_offset_px: u32,
    pub updated_at_ms: i64,
}

/// Queued Sealed Offline Mailbox command persisted in `pinned_vault` (`FD-1` §1.2 / `S-02` §2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct OfflineMailboxEntry {
    pub client_cmd_id: String,
    pub host_id: String,
    pub sealed_frame_base64: String,
    pub created_at_ms: i64,
}

/// Three-table iOS PWA storage quota telemetry (`FD-1` §1.2 / `CS-09` single SSoT).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct QuotaUsageSnapshot {
    pub pinned_key_count: u32,
    pub pinned_draft_count: u32,
    pub offline_mailbox_count: u32,
    pub hot_events: u32,
    pub hot_bytes: u64,
    pub blob_count: u32,
    pub blob_bytes: u64,
    pub total_cache_bytes: u64,
}

/// Active four-tier transport path selected by `HostTransport` (`S-05` §1 / `D2-04`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum RouteTier {
    Tier0Ipc,
    Tier1LanQuic,
    Tier2P2pQuic,
    Tier3RelayWss,
    Offline,
}

/// Lifecycle phase of a client-to-host transport session (`S-05` §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionPhase {
    Ready,
    Reconnecting,
    Syncing,
    Offline,
    IncompatibleMajor,
}

fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

/// Live connection, RTT, capability negotiation, and Sealed Offline Mailbox snapshot (`S-05` §2 & §3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct HostConnectionSnapshot {
    pub host_id: String,
    pub host_alias: String,
    pub phase: ConnectionPhase,
    pub route_tier: RouteTier,
    /// Measured round-trip latency in microseconds (`100` -> `0.1 ms`, `18_000` -> `18 ms`).
    #[serde(default)]
    pub rtt_us: Option<u32>,
    pub client_protocol_major: u8,
    pub client_protocol_minor: u8,
    pub capabilities: HostCapabilities,
    pub relay_reachable: bool,
    #[serde(default)]
    pub offline_queued_count: u32,
    #[serde(default)]
    pub offline_used_bytes: u64,
    pub offline_quota_bytes: u64,
    #[serde(default)]
    pub last_event_seq: u64,
    #[serde(default)]
    pub status_error: Option<AppError>,
    /// Active LAN direct transport kind when on `Tier1LanQuic` (`"str0m_webrtc"` | `"iroh_quic"`, `S-32` §五).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub lan_transport_kind: Option<String>,
    /// Total wire bytes offloaded over LAN direct transport without touching VPS Relay (`S-32` §五).
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub relay_bytes_offloaded: u64,
}

/// Local client-side metadata for an encrypted command queued in `Sealed Offline Mailbox` (`S-05` §2).
/// Never transmitted in plaintext to `cc-relay`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct OfflineQueueItem {
    pub client_cmd_id: String,
    pub host_id: String,
    pub summary_label: String,
    pub byte_len: u64,
    pub created_at_ms: i64,
    pub expires_at_ms: i64,
    #[serde(default)]
    pub task_id: Option<String>,
}

/// Recoverable notice emitted when Host skips a stale offline mailbox command (`FD-6` §6.2 / `S-05` §2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct OfflineSkippedNotice {
    pub host_id: String,
    pub host_alias: String,
    pub client_cmd_id: String,
    pub reason: OfflineSkipReason,
    #[serde(default)]
    pub restored_draft: Option<String>,
    pub ts_ms: i64,
}

/// Notice emitted when the current client device is remotely revoked by a Host (`S-04` / `CS-09`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct PairingRevokedNotice {
    pub host_id: String,
    pub host_alias: String,
    pub reason_code: ErrorCode,
}

/// Single-sourced pairing lifecycle events crossing Rust/WASM -> `ClientBridge` (`CS-09`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PairingHostEvent {
    #[serde(rename_all = "camelCase")]
    SasConfirmed {
        host: HostSummary,
        #[serde(default)]
        authorized_clients: Option<Vec<AuthorizedClientSummary>>,
    },
    SasRejected,
    #[serde(rename_all = "camelCase")]
    DeviceRevoked {
        revoked_notice: PairingRevokedNotice,
    },
}

/// Summary of an externally discovered local CLI session (`S-22` §五 / `UC-11`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ExternalSessionSummary {
    pub external_id: String,
    pub harness: HarnessKind,
    pub repo_path: String,
    #[serde(default)]
    pub branch_name: Option<String>,
    #[serde(default)]
    pub title: String,
    pub message_count: u32,
    pub byte_len: u64,
    pub updated_at_ms: i64,
    pub locked_by_external: bool,
    #[serde(default)]
    pub taken_over_task_id: Option<String>,
}

/// Redacted single dialogue entry extracted zero-copy from an external CLI log (`S-22` §五 / `SR-10-CPU`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ExternalPreviewEntry {
    pub role: String,
    pub text: String,
    #[serde(default)]
    pub ts_ms: Option<i64>,
}

/// Read-only redacted preview payload returned by `ClientBridge::previewExternalSession` (`S-22` §五).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ExternalSessionPreview {
    pub summary: ExternalSessionSummary,
    #[serde(default)]
    pub entries: Vec<ExternalPreviewEntry>,
    #[serde(default)]
    pub truncated: bool,
    pub resume_command: String,
}

/// Persisted external-takeover metadata projected onto `TaskDetail.external_takeover` (`S-22` §五).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ExternalTakeoverInfo {
    pub external_id: String,
    pub harness: HarnessKind,
    #[serde(default)]
    pub released: bool,
    pub resume_command: String,
    #[serde(default)]
    pub synced_cursor_bytes: u64,
}

/// Single-sourced task visual / multimodal asset summary (`S-27` §五 / `GAS-03`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct TaskAssetSummary {
    pub task_id: String,
    pub blake3_hex: String,
    pub kind: String,
    pub mime: String,
    pub rel_path: String,
    pub byte_len: u64,
    pub width: u32,
    pub height: u32,
    pub role: RoleSlot,
    pub state: AssetState,
    #[serde(default)]
    pub prompt: Option<String>,
    pub created_at_ms: i64,
}

/// Deterministic compensation strategy when the Host wakes up after missing Cron windows (`S-28` §五 / `domain-spec.md` §7.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum CronMissedPolicy {
    #[default]
    Queue,
    Skip,
    RunOnce,
}

/// Trigger source recorded on each Cron execution entry (`S-28` §五).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum CronTriggerKind {
    Scheduled,
    MissedCoalesced,
    ManualTrial,
}

/// Historical execution entry embedded inside `CronJobPayload.recent_runs` (capped at 20, `S-28` §五).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct CronRunRecord {
    pub run_id: String,
    pub cron_id: String,
    pub task_id: String,
    pub trigger_kind: CronTriggerKind,
    #[serde(default)]
    pub coalesced_missed_count: u32,
    pub fired_at_ms: i64,
}

/// Typed payload persisted in `cron_jobs.payload_json` (`S-28` §五, zero schema migration).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct CronJobPayload {
    pub title: String,
    pub prompt: String,
    pub work_mode: WorkMode,
    #[serde(default)]
    pub triple: Option<ExecutorTriple>,
    #[serde(default)]
    pub permission_level: Option<PermissionLevel>,
    #[serde(default)]
    pub team_template_id: Option<String>,
    #[serde(default)]
    pub grace_window_ms: Option<i64>,
    #[serde(default)]
    pub recent_runs: Vec<CronRunRecord>,
}

/// Single-sourced Host-local Cron job summary (`S-28` §五).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct CronJobSummary {
    pub cron_id: String,
    pub project_id: String,
    #[serde(default)]
    pub schedule_expr: Option<String>,
    #[serde(default)]
    pub run_at_ms: Option<i64>,
    #[serde(default)]
    pub missed_policy: CronMissedPolicy,
    #[serde(default)]
    pub max_runs: Option<u32>,
    #[serde(default)]
    pub run_count: u32,
    pub enabled: bool,
    pub payload: CronJobPayload,
    #[serde(default)]
    pub last_fired_at_ms: Option<i64>,
    #[serde(default)]
    pub next_fire_at_ms: Option<i64>,
}

/// 200ms schedule syntax check and next-3 fire timestamps preview (`S-28` §五).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct CronSchedulePreview {
    pub valid: bool,
    #[serde(default)]
    pub error_reason: Option<String>,
    #[serde(default)]
    pub next_fire_times_ms: Vec<i64>,
}

/// Single-sourced connection, route-tier, and offline mailbox events (`S-05` / `CS-09`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ConnectionHostEvent {
    #[serde(rename_all = "camelCase")]
    SnapshotUpdated {
        snapshot: HostConnectionSnapshot,
    },
    #[serde(rename_all = "camelCase")]
    QueueUpdated {
        host_id: String,
        items: Vec<OfflineQueueItem>,
    },
    #[serde(rename_all = "camelCase")]
    OfflineCommandConsumed {
        host_id: String,
        client_cmd_id: String,
        message: String,
    },
    #[serde(rename_all = "camelCase")]
    OfflineCommandSkipped {
        notice: OfflineSkippedNotice,
    },
}

/// Single-sourced pending tool approval summary exposed across desktop & mobile clients (`S-29` §五 / `CS-09`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct PendingApprovalSummary {
    pub approval_id: String,
    pub task_id: String,
    pub session_id: String,
    pub risk: RiskLevel,
    pub tool_name: String,
    pub input_json: String,
    pub supports_updated_input: bool,
    #[serde(default)]
    pub session_trust_prefix: Option<String>,
    #[serde(default)]
    pub hibernated: bool,
    pub created_at_ms: i64,
}

/// Category of an actionable cross-host pending item in the Unified Inbox (`S-29` §五).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum UnifiedInboxKind {
    SupervisorEscalation,
    Approval,
    Plan,
    AgentsMdSync,
    DesignAsset,
}

/// Returns the deterministic urgency sort rank for a `UnifiedInboxKind` (`S-29` §一 / `UC-16`).
pub const fn urgency_rank_for_inbox_kind(kind: UnifiedInboxKind) -> u8 {
    match kind {
        UnifiedInboxKind::SupervisorEscalation => 0,
        UnifiedInboxKind::Approval => 1,
        UnifiedInboxKind::Plan => 2,
        UnifiedInboxKind::AgentsMdSync => 3,
        UnifiedInboxKind::DesignAsset => 4,
    }
}

/// Evaluates whether a `tasks.muted_until_ms` value actively suppresses VAPID alerts at `now_ms` (`S-29` §一 #3 / `B-07`).
/// `-1` means permanently muted; `> 0` is an expiration epoch in milliseconds (`muted_until_ms > now_ms`).
pub const fn is_muted_until_active(muted_until_ms: Option<i64>, now_ms: i64) -> bool {
    match muted_until_ms {
        Some(-1) => true,
        Some(until) if until > now_ms => true,
        _ => false,
    }
}

/// Evaluates whether a task status is eligible for reversible archiving (`ArchiveTask`)
/// and historical Worktree garbage collection (`S-30` §一 #2 & §三: `Completed | Failed | Cancelled`).
pub const fn is_archivable_terminal_status(status: TaskStatus) -> bool {
    matches!(
        status,
        TaskStatus::Completed | TaskStatus::Failed | TaskStatus::Cancelled
    )
}

/// Read-only client-synthesized cross-host pending item (`S-29` §五 / `DG-3`).
/// Strongly carries the concrete entity ID required to execute inline decisions directly against `host_id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct UnifiedInboxItem {
    pub item_id: String,
    pub host_id: String,
    pub host_alias: String,
    pub project_id: String,
    pub task_id: String,
    pub task_title: String,
    pub kind: UnifiedInboxKind,
    pub urgency_rank: u8,
    pub summary: String,
    pub muted: bool,
    pub created_at_ms: i64,
    #[serde(default)]
    pub approval_id: Option<String>,
    #[serde(default)]
    pub plan_id: Option<String>,
    #[serde(default)]
    pub proposal_id: Option<String>,
    #[serde(default)]
    pub asset_blake3_hex: Option<String>,
    #[serde(default)]
    pub escalation_id: Option<String>,
}

/// Read-only desktop system tray & floating quick-approval badge summary synthesized
/// deterministically across all paired Hosts (`S-31` §五 / `D2-11`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct NativeTrayBadgeState {
    pub pending_count: u32,
    pub urgent_escalation_count: u32,
    pub online_host_count: u32,
    pub total_host_count: u32,
    pub tooltip: String,
}

/// Evaluation status for a single Host security posture check (`S-33` §五 / `CS-10`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum SecurityCheckStatus {
    Pass,
    Warn,
    Fail,
}

/// Single security baseline check item surfaced in `SecurityPostureSection` (`S-33` §五).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct SecurityCheckItem {
    pub id: String,
    pub title: String,
    pub status: SecurityCheckStatus,
    pub detail: String,
    #[serde(default)]
    pub remediation_cmd: Option<String>,
}

/// Real-time 6-item Host security posture snapshot (`S-33` §五 / `CS-10`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct SecurityPostureReport {
    pub host_id: String,
    pub checked_at_ms: i64,
    pub passed_count: u32,
    pub total_count: u32,
    pub data_dir_path: String,
    pub data_dir_permissions_tight: bool,
    pub active_device_count: u32,
    pub revoked_device_count: u32,
    #[serde(default)]
    pub checks: Vec<SecurityCheckItem>,
}

/// Classification of a single candidate entry parsed from a read-only v1 JSON project manifest (`S-34` §五).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum V1ImportCandidateStatus {
    Importable,
    AlreadyRegistered,
    MissingOrInvalidRepo,
}

/// Single candidate project parsed from a read-only v1 JSON manifest (`S-34` §五).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct V1ProjectImportCandidate {
    pub name: String,
    pub repo_path: String,
    pub default_branch: String,
    #[serde(default)]
    pub safe_commands: Vec<String>,
    #[serde(default)]
    pub stripped_unsafe_commands: Vec<String>,
    pub status: V1ImportCandidateStatus,
    #[serde(default)]
    pub note: Option<String>,
}

/// Read-only preview returned by `ClientBridge::previewV1ProjectImport` (`S-34` §五 / `D2-01`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct V1ProjectImportPreview {
    pub host_id: String,
    pub manifest_path: String,
    pub read_only_verified: bool,
    #[serde(default)]
    pub candidates: Vec<V1ProjectImportCandidate>,
}

/// Single hard shadow burn-in telemetry metric row (`S-34` §五 / `roadmap-rs.md` §6.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct BurnInMetricRow {
    pub id: String,
    pub label: String,
    pub observed_value: String,
    pub target_threshold: String,
    pub passed: bool,
}

/// Golden Acceptance Scenario (`GAS-01`–`GAS-04`) sign-off row (`S-34` §五).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct GoldenScenarioSignoff {
    pub id: String,
    pub title: String,
    pub passed: bool,
    pub evidence: String,
}

/// Complete 7-day dual-track shadow burn-in telemetry & v1 cutover readiness report (`S-34` §五).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct BurnInCutoverReport {
    pub host_id: String,
    pub generated_at_ms: i64,
    pub burnin_days_elapsed: u32,
    pub isolation_verified: bool,
    #[serde(default)]
    pub metrics: Vec<BurnInMetricRow>,
    #[serde(default)]
    pub golden_scenarios: Vec<GoldenScenarioSignoff>,
    pub ready_for_cutover: bool,
    #[serde(default)]
    pub signed_off_at_ms: Option<i64>,
    #[serde(default)]
    pub signed_off_note: Option<String>,
}

// ============================================================================
// System 1: Personal Self-Evolution Memory Foundation (`S-38` / `FD-8`)
// ============================================================================

pub const LEARNING_TURN1_MAX_PERSONA_SLOTS: usize = 4;
pub const LEARNING_TURN1_MAX_EXPRESSION_SLOTS: usize = 5;
pub const LEARNING_TURN1_MAX_GUARDRAIL_SLOTS: usize = 5;
pub const LEARNING_TURN1_MAX_TOTAL_SLOTS: usize = 14;
pub const LEARNING_TURN1_MAX_PREAMBLE_CHARS: usize = 3200;
pub const LEARNING_SEMANTIC_MERGE_THRESHOLD: f64 = 0.52;
pub const LEARNING_PROMOTION_MIN_PROJECTS: usize = 2;
pub const LEARNING_DISTILLATION_IDLE_SECS: u32 = 90;
pub const LEARNING_DISTILLATION_MIN_WEIGHT: u32 = 5;
pub const LEARNING_DISTILLATION_MAX_FALLBACKS: usize = 5;
pub const LEARNING_DISTILLATION_HANDOFF_TURNS: u32 = 8;
pub const LEARNING_DEFAULT_CRON_EXPR: &str = "30 * * * *";

/// Two-tier memory scope (`Global` cross-project vs `Project`-local, `FD-8 §8.3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum LearningScope {
    Global,
    Project,
}

/// Five+ memory categories across Global & Project scopes (`FD-8 §8.3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum LearningCategory {
    PersonaStyle,
    ExpressionDefect,
    DefectGuardrail,
    PortableSkill,
    ProjectRule,
    ProjectSkill,
}

/// Mounting tier enforcing Turn-1 14-slot cap and dynamic overflow (`FD-8 §8.3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum LearningMountTier {
    CoreTurn1,
    DomainTriggered,
    OnDemandSkill,
    Archived,
}

/// Zero-latency passive signal classes with deterministic weights (`FD-8 §8.1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum LearningEpisodeSignal {
    TurnRollback,
    InterruptRedirect,
    MidTurnSteer,
    PlanRejected,
    ApprovalDeniedWithNote,
    DiffBatchRework,
    GoldenOneShot,
    ManualExecutorOverride,
    UserCorrection,
}

impl LearningEpisodeSignal {
    /// Canonical signal weight mandated by `FD-8 §8.1`.
    pub const fn weight(self) -> u8 {
        match self {
            Self::TurnRollback | Self::InterruptRedirect => 5,
            Self::MidTurnSteer
            | Self::PlanRejected
            | Self::ApprovalDeniedWithNote
            | Self::DiffBatchRework => 4,
            Self::GoldenOneShot => 3,
            Self::ManualExecutorOverride | Self::UserCorrection => 2,
        }
    }
}

/// Lifecycle state of an ingested raw learning episode (`FD-8 §8.2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum LearningEpisodeStatus {
    Pending,
    Distilled,
    SkippedNoise,
}

/// Auditable revision operation recorded in `learning_revisions` (`FD-8 §8.3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum LearningRevisionOp {
    Create,
    Revise,
    Merge,
    Promote,
    Rollback,
}

/// The exact 4 high-risk graded triggers eligible for `<= 5`-line proactive boundary hints (`UC-18`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum ProactiveGuardrailTrigger {
    ColdStartNewModule,
    BroadUiRestyle,
    DirtyDirDeploy,
    SuspectedPlaintextSecret,
}

/// Canonical Bayesian utility score `U_i = (P_i + 3) / (P_i + N_i + 5)` (`FD-8 §8.3`).
pub fn compute_bayesian_learning_utility(positive_count: u32, negative_count: u32) -> f64 {
    let p = f64::from(positive_count);
    let n = f64::from(negative_count);
    (p + 3.0) / (p + n + 5.0)
}

/// Durable System 1 memory item stored in `Host SSoT` `learning_items` (`S-38` / `FD-8`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct LearningItemDto {
    pub item_id: String,
    pub scope: LearningScope,
    #[serde(default)]
    pub project_id: Option<String>,
    pub category: LearningCategory,
    pub slug: String,
    pub title: String,
    pub content: String,
    #[serde(default)]
    pub trigger_globs: Vec<String>,
    pub mount_tier: LearningMountTier,
    #[serde(default)]
    pub positive_count: u32,
    #[serde(default)]
    pub negative_count: u32,
    #[serde(default)]
    pub bayesian_utility: f64,
    #[serde(default)]
    pub current_revision: u32,
    #[serde(default)]
    pub source_project_ids: Vec<String>,
    pub updated_at_ms: i64,
}

/// Command input for creating, revising, or semantically merging a System 1 memory item (`S-38`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct LearningItemUpsertInput {
    #[serde(default)]
    pub item_id: Option<String>,
    pub scope: LearningScope,
    #[serde(default)]
    pub project_id: Option<String>,
    pub category: LearningCategory,
    pub slug: String,
    pub title: String,
    pub content: String,
    #[serde(default)]
    pub trigger_globs: Vec<String>,
    #[serde(default)]
    pub mount_tier: Option<LearningMountTier>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub source_project_id: Option<String>,
}

/// Sanitized & slash-neutralized raw episode captured into `learning_episodes` (`S-38`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct LearningEpisodeDto {
    pub episode_id: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub task_id: Option<String>,
    pub signal: LearningEpisodeSignal,
    pub weight: u8,
    pub sanitized_text: String,
    pub status: LearningEpisodeStatus,
    pub created_at_ms: i64,
}

/// Version history node in `learning_revisions` enabling 1-click RSI rollback (`S-38`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct LearningRevisionDto {
    pub revision_id: String,
    pub item_id: String,
    pub revision_no: u32,
    pub op: LearningRevisionOp,
    #[serde(default)]
    pub prev_content: Option<String>,
    pub next_content: String,
    pub reason: String,
    pub created_at_ms: i64,
}

/// Session-level helpful/unhelpful attribution driving Bayesian utility updates (`S-38`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct SessionLearningAttributionDto {
    pub session_id: String,
    pub item_id: String,
    #[serde(default)]
    pub task_id: Option<String>,
    pub helpful: bool,
    pub recorded_at_ms: i64,
}

/// Cross-Harness *MGM* routing win-rate prior stored in `harness_routing_priors` (`S-38`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct HarnessRoutingPriorDto {
    pub domain_key: String,
    pub harness: HarnessKind,
    pub model_id: String,
    #[serde(default)]
    pub rescue_wins: u32,
    #[serde(default)]
    pub golden_oneshots: u32,
    #[serde(default)]
    pub failures: u32,
    #[serde(default)]
    pub win_rate: f64,
    pub updated_at_ms: i64,
}

/// Host-local System 1 self-evolution configuration persisted in `self_evolution_config` (`S-38`/`S-39`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct SelfEvolutionConfigDto {
    pub enabled: bool,
    #[serde(default)]
    pub primary_distiller: Option<ExecutorTriple>,
    #[serde(default)]
    pub fallback_distillers: Vec<ExecutorTriple>,
    #[serde(default)]
    pub allow_host_spare_pool: bool,
    #[serde(default)]
    pub cron_expr: String,
    #[serde(default)]
    pub idle_trigger_secs: u32,
    #[serde(default)]
    pub min_pending_weight: u32,
    #[serde(default)]
    pub auto_sync_global_whitelist: bool,
    #[serde(default)]
    pub auto_sync_project_instructions: bool,
    pub updated_at_ms: i64,
}

impl Default for SelfEvolutionConfigDto {
    fn default() -> Self {
        Self {
            enabled: true,
            primary_distiller: None,
            fallback_distillers: Vec::new(),
            allow_host_spare_pool: true,
            cron_expr: LEARNING_DEFAULT_CRON_EXPR.to_owned(),
            idle_trigger_secs: LEARNING_DISTILLATION_IDLE_SECS,
            min_pending_weight: LEARNING_DISTILLATION_MIN_WEIGHT,
            auto_sync_global_whitelist: true,
            auto_sync_project_instructions: true,
            updated_at_ms: 0,
        }
    }
}

/// Turn-1 assembled personal memory preamble enforcing 4/5/5 (14 slots) and `<= 3,200` chars (`S-38`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct Turn1MemoryBundleDto {
    #[serde(default)]
    pub mounted_items: Vec<LearningItemDto>,
    pub persona_slots_used: u8,
    pub expression_slots_used: u8,
    pub guardrail_slots_used: u8,
    pub domain_triggered_count: u8,
    pub total_chars: u32,
    #[serde(default)]
    pub proactive_trigger: Option<ProactiveGuardrailTrigger>,
    #[serde(default)]
    pub proactive_hint: Option<String>,
    pub preamble_text: String,
}

/// Non-blocking trigger reason for a System 1 asynchronous distillation run (`S-39` / `FD-8 §8.2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum DistillationTriggerKind {
    TaskTerminal,
    IdleWeightThreshold,
    CronScheduled,
    ManualImmediate,
}

/// Lifecycle outcome of a System 1 asynchronous distillation run (`S-39` / `FD-8 §8.2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum DistillationRunStatus {
    Running,
    Completed,
    NoopEmpty,
    Exhausted,
    Failed,
}

/// Authoritative summary of a System 1 hidden-carrier distillation run (`S-39` §五).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct DistillationRunSummaryDto {
    pub run_id: String,
    pub trigger: DistillationTriggerKind,
    pub status: DistillationRunStatus,
    #[serde(default)]
    pub selected_triple: Option<ExecutorTriple>,
    pub tier_used: u8,
    #[serde(default)]
    pub carrier_task_id: Option<String>,
    #[serde(default)]
    pub carrier_turn_count: u32,
    #[serde(default)]
    pub rotated_handoff: bool,
    #[serde(default)]
    pub processed_episodes: u32,
    #[serde(default)]
    pub upserted_items: u32,
    #[serde(default)]
    pub pending_episodes_remaining: u32,
    #[serde(default)]
    pub stage_label: String,
    #[serde(default)]
    pub error_code: Option<crate::error::ErrorCode>,
    pub started_at_ms: i64,
    #[serde(default)]
    pub completed_at_ms: Option<i64>,
}

/// Non-intrusive Composer *MGM* cross-Harness routing recommendation (`S-39` §五 / `FD-8`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct MgmRoutingSuggestionDto {
    pub domain_key: String,
    pub recommended_triple: ExecutorTriple,
    pub win_rate_pct: f32,
    pub sample_count: u32,
    pub rationale: String,
}

/// Full Host-scoped System 1 self-evolution console snapshot (`S-39` §五).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct SelfEvolutionSnapshotDto {
    pub host_id: String,
    pub config: SelfEvolutionConfigDto,
    pub turn1_bundle: Turn1MemoryBundleDto,
    #[serde(default)]
    pub items: Vec<LearningItemDto>,
    #[serde(default)]
    pub recent_episodes: Vec<LearningEpisodeDto>,
    #[serde(default)]
    pub pending_episode_count: u32,
    #[serde(default)]
    pub pending_weight_sum: u32,
    #[serde(default)]
    pub distillation_in_flight: bool,
    #[serde(default)]
    pub last_distillation: Option<DistillationRunSummaryDto>,
    #[serde(default)]
    pub mgm_suggestion: Option<MgmRoutingSuggestionDto>,
}

// ============================================================================
// System 2: Multi-Project 6-Role Self-Optimization Foundation (`S-40` / `FD-9`)
// ============================================================================

/// Hard maximum depth of System 2 feature trees (`L1 -> L2 -> L3`; 4+ levels rejected, `FD-9 §9.1`).
pub const OPTIMIZER_MAX_TREE_LEVEL: u8 = 3;
/// Default System 2 healthy-noop cooldown duration in hours (`FD-9 §9.2`).
pub const OPTIMIZER_DEFAULT_HEALTHY_COOLDOWN_HOURS: u32 = 24;
/// Default System 2 two-tier consecutive failure backoff cooldown in hours (`12..=24`, `FD-9 §9.2`).
pub const OPTIMIZER_DEFAULT_FAILURE_COOLDOWN_HOURS: u32 = 18;
/// Minimum allowed failure cooldown duration in hours (`FD-9 §9.2`).
pub const OPTIMIZER_MIN_FAILURE_COOLDOWN_HOURS: u32 = 12;
/// Maximum allowed failure cooldown duration in hours (`FD-9 §9.2`).
pub const OPTIMIZER_MAX_FAILURE_COOLDOWN_HOURS: u32 = 24;
/// Consecutive local patches on the same L3 slice before escalating to `arch_consolidation` (`FD-9 §9.2`).
pub const OPTIMIZER_ARCH_CONSOLIDATION_THRESHOLD: u32 = 3;
/// Poison-pill finding attempt cap: findings with `attempt_count >= 3` skip unattended polling (`FD-9 §9.2`).
pub const OPTIMIZER_POISON_PILL_ATTEMPTS: u32 = 3;
/// Same-file Jaccard token similarity threshold for atomic Findings Backlog deduplication (`FD-9 §9.2`).
pub const OPTIMIZER_FINDING_JACCARD_THRESHOLD: f64 = 0.62;
/// Default System 2 cron schedule (`0 3 * * *` local daily off-peak patrol).
pub const OPTIMIZER_DEFAULT_CRON_EXPR: &str = "0 3 * * *";

/// Surface classification declared per L3 micro-spec to eliminate Catch-22 Gate 2 deadlocks (`FD-9 §9.1/9.3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum OptimizationSurfaceKind {
    UiUx,
    BackendState,
    HostRuntime,
}

/// Non-destructive 5-state remote Git baseline alignment classification (`FD-9 §9.3` / `S-40`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum RemoteBaselineState {
    Synced,
    FastForwarded,
    BranchedFromOrigin,
    LocalAhead,
    Diverged,
}

/// Lifecycle state of a Findings Backlog entry (`FD-9 §9.2` / `S-40`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum OptimizationFindingStatus {
    Open,
    Claimed,
    Resolved,
    SkippedPoisonPill,
}

/// Severity priority for a Findings Backlog entry (`S-40`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum OptimizationFindingSeverity {
    Low,
    Medium,
    High,
}

/// Discovery source of a Findings Backlog entry (`S-40` / `FD-9 §9.2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum OptimizationFindingSource {
    BroadScan,
    UserFeedback,
    DeferredOrthogonal,
}

/// Lifecycle disposition of a System 2 6-role optimization run (`S-40`–`S-42` / `FD-9 §9.3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum OptimizationRunDisposition {
    Preparing,
    Running,
    HealthyNoop,
    AutoMerged,
    ReviewReady,
    Merged,
    Discarded,
    GateFailed,
    ReadonlyMutated,
}

/// One of the 6 isolated separation-of-concerns roles inside a System 2 pipeline run (`FD-9 §9.3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum OptimizationRole {
    Scanner,
    Architect,
    Implementer,
    Reviewer,
    Tester,
    Evolver,
}

/// One batched 7-state Zero-Stub micro-spec card anchored on an L2 node (1:1 mapped to an L3 slice, `FD-9 §9.1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct FeatureMicroSpecCardDto {
    pub card_id: String,
    pub l3_node_key: String,
    pub title: String,
    pub surface_kind: OptimizationSurfaceKind,
    #[serde(default)]
    pub allowed_paths: Vec<String>,
    #[serde(default)]
    pub neighbor_invariants: Vec<String>,
    #[serde(default)]
    pub fast_verify_commands: Vec<String>,
}

/// One node in the hard-capped 3-level System 2 Feature Tree (`L1 -> L2 -> L3`, `S-40 §五`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ProjectFeatureNodeDto {
    pub project_id: String,
    pub node_key: String,
    #[serde(default)]
    pub parent_key: Option<String>,
    pub level: u8,
    pub title: String,
    pub summary: String,
    pub surface_kind: OptimizationSurfaceKind,
    #[serde(default)]
    pub allowed_paths: Vec<String>,
    #[serde(default)]
    pub micro_specs: Vec<FeatureMicroSpecCardDto>,
    #[serde(default)]
    pub coverage_runs: u32,
    #[serde(default)]
    pub consecutive_local_patches: u32,
    #[serde(default)]
    pub consecutive_gate_failures: u32,
    #[serde(default)]
    pub failure_blacklist: Vec<String>,
    #[serde(default)]
    pub healthy_cooldown_until_ms: Option<i64>,
    #[serde(default)]
    pub failure_cooldown_until_ms: Option<i64>,
    #[serde(default)]
    pub last_run_at_ms: Option<i64>,
    pub updated_at_ms: i64,
}

/// Per-role `ExecutorTriple` override binding for System 2 pipelines (`S-40`–`S-42`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct OptimizationRoleOverrideDto {
    pub role: OptimizationRole,
    pub triple: ExecutorTriple,
}

/// Project-scoped System 2 self-optimization configuration persisted in `Host SSoT` (`S-40 §五`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ProjectOptimizationConfigDto {
    pub project_id: String,
    pub enabled: bool,
    pub cron_expr: String,
    pub auto_merge_low_risk: bool,
    pub healthy_cooldown_hours: u32,
    pub failure_cooldown_hours: u32,
    pub max_rework_rounds: u8,
    #[serde(default)]
    pub role_overrides: Vec<OptimizationRoleOverrideDto>,
    #[serde(default)]
    pub fallback_triples: Vec<ExecutorTriple>,
    pub allow_host_spare_pool: bool,
    pub updated_at_ms: i64,
}

impl ProjectOptimizationConfigDto {
    /// Returns the safe default System 2 configuration for a project (`FD-9`).
    pub fn default_for_project(project_id: &str) -> Self {
        Self {
            project_id: project_id.to_owned(),
            enabled: true,
            cron_expr: OPTIMIZER_DEFAULT_CRON_EXPR.to_owned(),
            auto_merge_low_risk: false,
            healthy_cooldown_hours: OPTIMIZER_DEFAULT_HEALTHY_COOLDOWN_HOURS,
            failure_cooldown_hours: OPTIMIZER_DEFAULT_FAILURE_COOLDOWN_HOURS,
            max_rework_rounds: 2,
            role_overrides: Vec::new(),
            fallback_triples: Vec::new(),
            allow_host_spare_pool: true,
            updated_at_ms: 0,
        }
    }
}

/// One redacted & deduplicated finding in the System 2 `Findings Backlog` (`S-40 §五`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct OptimizationFindingDto {
    pub finding_id: String,
    pub project_id: String,
    pub node_key: String,
    pub file_path: String,
    pub fingerprint: String,
    pub severity: OptimizationFindingSeverity,
    pub source: OptimizationFindingSource,
    pub title: String,
    pub evidence: String,
    pub status: OptimizationFindingStatus,
    #[serde(default)]
    pub claimed_by_run_id: Option<String>,
    #[serde(default)]
    pub attempt_count: u32,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

/// Read-only bridge summary feeding System 1 personal memory & friction weights into System 2 (`UC-19`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct FoundationBridgeSummaryDto {
    pub global_persona_count: u32,
    pub expression_defect_count: u32,
    pub guardrail_count: u32,
    pub project_rule_count: u32,
    pub project_friction_weight: u32,
    #[serde(default)]
    pub top_guardrail_hints: Vec<String>,
}

/// Deterministic candidate slice selected by the Cold-Zone + 2-Tier Cooldown + Anti-Collision Scheduler (`S-40 §五`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleSelectionDto {
    pub project_id: String,
    pub node_key: String,
    pub surface_kind: OptimizationSurfaceKind,
    pub baseline_state: RemoteBaselineState,
    #[serde(default)]
    pub base_commit_sha: Option<String>,
    pub arch_consolidation: bool,
    pub score: f64,
    pub rationale: String,
    #[serde(default)]
    pub claimed_finding_ids: Vec<String>,
    #[serde(default)]
    pub failure_blacklist: Vec<String>,
    pub foundation_bridge: FoundationBridgeSummaryDto,
}

// ============================================================================
// System 2: Single-Worktree 6-Role Pipeline, 4-Gate Verifier & 3-Tier Diff (`S-41` / `FD-9 §9.3`)
// ============================================================================

/// Hard maximum production (non-test) files allowed in `Architect` whitelist & Gate 3 (`FD-9 §9.3`).
pub const OPTIMIZER_MAX_PRODUCTION_FILES: usize = 4;
/// Standard net added production LoC ceiling per run (`FD-9 §9.3`).
pub const OPTIMIZER_MAX_NET_PROD_LOC_NORMAL: usize = 250;
/// Architectural consolidation net added production LoC ceiling (`FD-9 §9.3`).
pub const OPTIMIZER_MAX_NET_PROD_LOC_CONSOLIDATION: usize = 800;
/// Maximum byte budget for persisted redacted offline `diff_snapshot` (`256 KiB`, `FD-9 §9.3`).
pub const OPTIMIZER_DIFF_SNAPSHOT_MAX_BYTES: usize = 256 * 1024;
/// Stage activity silence threshold (`8 min`) triggering soft timeout evaluation (`FD-9 §9.3`).
pub const OPTIMIZER_STAGE_SILENCE_MS: i64 = 8 * 60 * 1000;
/// Stage soft timeout (`35 min`) applied when silent `>= 8 min` (`FD-9 §9.3`).
pub const OPTIMIZER_STAGE_SOFT_TIMEOUT_MS: i64 = 35 * 60 * 1000;
/// Stage hard timeout (`60 min`) even while actively streaming (`FD-9 §9.3`).
pub const OPTIMIZER_STAGE_HARD_TIMEOUT_MS: i64 = 60 * 60 * 1000;
/// Whole-run soft timeout (`120 min`) when silent `>= 8 min` (`FD-9 §9.3`).
pub const OPTIMIZER_RUN_SOFT_TIMEOUT_MS: i64 = 120 * 60 * 1000;
/// Whole-run hard timeout (`160 min`) (`FD-9 §9.3`).
pub const OPTIMIZER_RUN_HARD_TIMEOUT_MS: i64 = 160 * 60 * 1000;

/// Execution outcome of an individual role stage inside the 6-role pipeline (`S-41`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum OptimizationRoleStatus {
    Pending,
    Running,
    Passed,
    ReworkRequested,
    HealthyNoop,
    Failed,
    MutatedViolation,
}

/// Resolution tier used when serving an optimization run's unified diff (`FD-9 §9.3` / `S-41`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum OptimizationDiffTier {
    LiveWorktree,
    OfflineSnapshot,
    MergeCommitBackfill,
}

/// Receipt recorded for one role invocation inside a System 2 6-role pipeline run (`S-41 §五`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct OptimizationRoleReceiptDto {
    pub role: OptimizationRole,
    pub status: OptimizationRoleStatus,
    pub triple: ExecutorTriple,
    pub tier_used: u8,
    pub rework_round: u8,
    #[serde(default)]
    pub incremental_hunks_only: bool,
    #[serde(default)]
    pub blake3_before: Option<String>,
    #[serde(default)]
    pub blake3_after: Option<String>,
    pub output_bytes: u32,
    pub summary: String,
    pub started_at_ms: i64,
    pub completed_at_ms: i64,
}

/// Result of one individual gate inside the 4-Gate Verifier (`S-41 §五`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct SingleGateCheckDto {
    pub gate_no: u8,
    pub gate_name: String,
    pub passed: bool,
    pub detail: String,
}

/// Complete anti-deadlock 4-Gate evaluation record (`FD-9 §9.3` / `S-41 §五`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct FourGateEvaluationDto {
    pub all_passed: bool,
    pub production_files_changed: u32,
    pub test_files_changed: u32,
    pub frontend_prod_files_changed: u32,
    pub net_prod_loc: i32,
    pub total_changed_loc: u32,
    #[serde(default)]
    pub checks: Vec<SingleGateCheckDto>,
    #[serde(default)]
    pub root_cause_excerpt: Option<String>,
}

/// Payload for `ClientCommand::StartOptimizationRun` (`S-41 §三`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct StartOptimizationRunInput {
    pub project_id: String,
    #[serde(default)]
    pub target_node_key: Option<String>,
    #[serde(default)]
    pub force: bool,
}

/// Wire & console projection of a System 2 6-role optimization run (`S-41 §五`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct OptimizationRunDto {
    pub run_id: String,
    pub project_id: String,
    pub node_key: String,
    #[serde(default)]
    pub parent_l2_key: Option<String>,
    #[serde(default)]
    pub parent_l1_key: Option<String>,
    pub surface_kind: OptimizationSurfaceKind,
    #[serde(default)]
    pub arch_consolidation: bool,
    pub baseline_state: RemoteBaselineState,
    #[serde(default)]
    pub base_commit_sha: Option<String>,
    #[serde(default)]
    pub worktree_branch: Option<String>,
    pub disposition: OptimizationRunDisposition,
    #[serde(default)]
    pub current_role: Option<OptimizationRole>,
    #[serde(default)]
    pub rework_round: u8,
    #[serde(default)]
    pub claimed_finding_ids: Vec<String>,
    #[serde(default)]
    pub touched_paths: Vec<String>,
    #[serde(default)]
    pub role_receipts: Vec<OptimizationRoleReceiptDto>,
    #[serde(default)]
    pub gate_evaluation: Option<FourGateEvaluationDto>,
    #[serde(default)]
    pub has_diff_snapshot: bool,
    #[serde(default)]
    pub merge_commit_sha: Option<String>,
    #[serde(default)]
    pub pending_approval_id: Option<String>,
    #[serde(default)]
    pub root_cause_excerpt: Option<String>,
    #[serde(default)]
    pub error_code: Option<ErrorCode>,
    pub last_heartbeat_ms: i64,
    pub started_at_ms: i64,
    #[serde(default)]
    pub completed_at_ms: Option<i64>,
}

/// 3-tier unified diff response (`LiveWorktree` -> `OfflineSnapshot` -> `MergeCommitBackfill`, `S-41 §五`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct OptimizationDiffResultDto {
    pub run_id: String,
    pub project_id: String,
    pub tier: OptimizationDiffTier,
    pub truncated: bool,
    pub byte_len: u32,
    pub unified_diff: String,
}

/// Complete project-scoped System 2 console snapshot pre-exported for `S-42` dual-viewport UI (`S-41`/`S-42`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct OptimizationConsoleSnapshotDto {
    pub project_id: String,
    pub config: ProjectOptimizationConfigDto,
    pub foundation_bridge: FoundationBridgeSummaryDto,
    #[serde(default)]
    pub feature_nodes: Vec<ProjectFeatureNodeDto>,
    #[serde(default)]
    pub findings: Vec<OptimizationFindingDto>,
    #[serde(default)]
    pub recent_runs: Vec<OptimizationRunDto>,
    #[serde(default)]
    pub next_candidate: Option<ScheduleSelectionDto>,
    #[serde(default)]
    pub run_in_flight: bool,
}
