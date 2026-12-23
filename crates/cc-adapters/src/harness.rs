//! L3 `HarnessAdapter` Seam (`docs/roadmap-rs.md` §2.3 & `CODING_STANDARDS.md#CS-08`).
//!
//! Shared across `ScriptedMockHarness` (`S-06`), `ClaudeAdapter` (`S-11`),
//! `AgyAcpAdapter` (`S-17`), `CodexAdapter` (`S-18`), and `DroidAcpAdapter` (`S-19`).

use cc_protocol::{
    AppError, ContextMention, DomainEvent, ErrorCode, ExecutorTriple, HarnessKind, PermissionLevel,
    QuotaHealth, RiskLevel, RoleSlot, SessionTrustRule, SteerMode, TurnErrorCategory,
};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::{Notify, mpsc};

/// Lightweight cooperative cancellation token for single-turn interruption (`S-06`).
#[derive(Debug, Clone, Default)]
pub struct AdapterCancelToken {
    cancelled: Arc<AtomicBool>,
    notify: Arc<Notify>,
}

impl AdapterCancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        if !self.cancelled.swap(true, Ordering::SeqCst) {
            self.notify.notify_waiters();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    pub async fn cancelled(&self) {
        if self.is_cancelled() {
            return;
        }
        let notified = self.notify.notified();
        if self.is_cancelled() {
            return;
        }
        notified.await;
    }
}

/// Live mid-turn guidance signal sent while a turn is running (`FD-2` §2.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MidTurnSteerSignal {
    pub text: String,
    pub force_preempt: bool,
}

/// Resolved dual-track image attachment passed to `HarnessAdapter::run_turn` (`FD-2` §2.3 / `S-12`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnImageAttachment {
    pub blake3_hex: String,
    pub mime: String,
    pub rel_path: String,
    pub bytes: Vec<u8>,
}

/// Request submitted by a `HarnessAdapter` to pause and await human approval (`FD-3` / `S-13`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingToolApprovalRequest {
    pub task_id: String,
    pub session_id: String,
    pub risk: RiskLevel,
    pub tool_name: String,
    pub input_json: String,
    pub supports_updated_input: bool,
    pub session_trust_prefix: Option<String>,
    /// Current CLI external thread anchor (`--resume` / `session/load`) persisted before warm hibernation.
    pub external_thread_id: Option<String>,
}

/// Resolution outcome returned to `HarnessAdapter` while awaiting a pending approval (`S-13`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalWaitOutcome {
    Approved {
        updated_input_json: Option<String>,
        added_trust_rule: Option<SessionTrustRule>,
    },
    Rejected {
        reason: String,
    },
    Hibernated {
        approval_id: String,
    },
}

/// Object-safe async approval callback injected into `TurnSpec` by `cc-engine` (`S-13`).
pub trait TurnApprovalHandler: Send + Sync + 'static {
    fn request_approval<'a>(
        &'a self,
        req: PendingToolApprovalRequest,
    ) -> Pin<Box<dyn Future<Output = ApprovalWaitOutcome> + Send + 'a>>;
}

/// Immutable specification for executing one normalized turn inside a Harness adapter.
#[derive(Clone)]
pub struct TurnSpec {
    pub host_id: String,
    pub task_id: String,
    pub session_id: String,
    pub turn_seq: u32,
    pub role: RoleSlot,
    pub triple: ExecutorTriple,
    pub permission_level: PermissionLevel,
    pub worktree_path: PathBuf,
    pub prompt: String,
    pub mentions: Vec<ContextMention>,
    pub asset_hashes: Vec<String>,
    /// Optional budgeted `@file`/`@dir` + image path context block assembled by `cc-engine` (`S-12`).
    pub expanded_context: Option<String>,
    /// Resolved binary image attachments for native multimodal protocol blocks (`FD-2` §2.3 / `S-12`).
    pub image_attachments: Vec<TurnImageAttachment>,
    /// Optional external CLI thread anchor (`--resume <external_thread_id>` for Claude/Codex, `S-11`).
    pub external_thread_id: Option<String>,
    /// Project `safe_commands` whitelist rules evaluated by Layer-1 `SafeCommandAstEvaluator` (`FD-3` §3.1).
    pub project_safe_commands: Vec<String>,
    /// Task-scoped temporary session trust rules (`FD-3` §3.2).
    pub session_trust_rules: Vec<SessionTrustRule>,
    /// Optional Host-Engine approval coordinator for `PermissionLevel::Supervised` (`S-13`).
    pub approval_handler: Option<Arc<dyn TurnApprovalHandler>>,
}

impl std::fmt::Debug for TurnSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TurnSpec")
            .field("host_id", &self.host_id)
            .field("task_id", &self.task_id)
            .field("session_id", &self.session_id)
            .field("turn_seq", &self.turn_seq)
            .field("role", &self.role)
            .field("triple", &self.triple)
            .field("permission_level", &self.permission_level)
            .field("worktree_path", &self.worktree_path)
            .field("external_thread_id", &self.external_thread_id)
            .field("has_approval_handler", &self.approval_handler.is_some())
            .finish()
    }
}

/// Probed capability metadata for a local CLI harness (`S-07` / `S-11`..`S-19`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessCapabilities {
    pub harness: HarnessKind,
    pub cli_version: String,
    pub models: Vec<String>,
    pub steer_mode: SteerMode,
    pub supports_updated_input: bool,
}

/// Normalized subscription quota telemetry sample for a Harness channel (`M2`).
#[derive(Debug, Clone, PartialEq)]
pub struct QuotaSample {
    pub harness: HarnessKind,
    pub channel_id: String,
    pub usage_pct: f32,
    pub health: QuotaHealth,
    pub resets_at_ms: Option<i64>,
}

/// Terminal outcome returned by `HarnessAdapter::run_turn`.
#[derive(Debug, Clone, PartialEq)]
pub enum TurnOutcome {
    Completed {
        token_in: u64,
        token_out: u64,
        context_usage_pct: f32,
        duration_ms: u64,
        external_thread_id: Option<String>,
    },
    Interrupted {
        duration_ms: u64,
    },
    /// Turn entered 30-minute warm hibernation (`FD-3` §3.3): CLI subprocess was cleanly reaped
    /// via `ProcessTreeGuard` and the pending approval awaits delayed `--resume` wakeup.
    Hibernated {
        approval_id: String,
        external_thread_id: Option<String>,
        duration_ms: u64,
    },
    Failed {
        category: TurnErrorCategory,
        error: AppError,
        retryable: bool,
        external_thread_id: Option<String>,
    },
}

/// Structured adapter-layer error convertible to `cc_protocol::AppError` (`CS-09`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdapterError {
    NotInstalled { detail: String },
    BootTimeout { detail: String },
    AuthExpired { detail: String },
    ExecutionFailed { detail: String },
    Internal { detail: String },
}

impl AdapterError {
    pub fn to_app_error(&self, host_id: Option<String>, harness: Option<HarnessKind>) -> AppError {
        match self {
            Self::NotInstalled { detail } => {
                let mut err = AppError::from_code(ErrorCode::HarnessNotInstalled, host_id, harness);
                if !detail.is_empty() {
                    err.summary = detail.clone();
                }
                err
            }
            Self::BootTimeout { detail } => {
                let mut err = AppError::from_code(ErrorCode::HarnessBootTimeout, host_id, harness);
                if !detail.is_empty() {
                    err.summary = detail.clone();
                }
                err
            }
            Self::AuthExpired { detail } => {
                let mut err = AppError::from_code(ErrorCode::HarnessAuthExpired, host_id, harness);
                if !detail.is_empty() {
                    err.summary = detail.clone();
                }
                err
            }
            Self::ExecutionFailed { detail } => {
                let mut err = AppError::from_code(ErrorCode::TurnExecutionFailed, host_id, harness);
                if !detail.is_empty() {
                    err.summary = detail.clone();
                }
                err
            }
            Self::Internal { detail } => {
                let mut err = AppError::from_code(ErrorCode::InternalError, host_id, harness);
                if !detail.is_empty() {
                    err.summary = detail.clone();
                }
                err
            }
        }
    }
}

impl std::fmt::Display for AdapterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotInstalled { detail } => write!(f, "adapter not installed: {detail}"),
            Self::BootTimeout { detail } => write!(f, "adapter boot timeout: {detail}"),
            Self::AuthExpired { detail } => write!(f, "adapter auth expired: {detail}"),
            Self::ExecutionFailed { detail } => write!(f, "adapter execution failed: {detail}"),
            Self::Internal { detail } => write!(f, "adapter internal error: {detail}"),
        }
    }
}

impl std::error::Error for AdapterError {}

/// Normalized async event sink passed from `cc-engine` to `HarnessAdapter::run_turn`.
pub type EventSink = mpsc::Sender<DomainEvent>;

/// Mid-turn steer receiver passed from `cc-engine` to `HarnessAdapter::run_turn`.
pub type SteerReceiver = mpsc::Receiver<MidTurnSteerSignal>;

/// L3 Harness adapter trait (`docs/roadmap-rs.md` §2.3).
pub trait HarnessAdapter: Send + Sync + 'static {
    fn kind(&self) -> HarnessKind;

    fn probe_capabilities(
        &self,
    ) -> impl Future<Output = Result<HarnessCapabilities, AdapterError>> + Send;

    fn run_turn(
        &self,
        spec: TurnSpec,
        sink: EventSink,
        steer_rx: SteerReceiver,
        cancel: AdapterCancelToken,
    ) -> impl Future<Output = Result<TurnOutcome, AdapterError>> + Send;

    fn extract_authoritative_handoff(
        &self,
        session_anchor: &str,
        worktree: &Path,
    ) -> impl Future<Output = Result<Option<String>, AdapterError>> + Send;

    fn probe_quota(&self) -> impl Future<Output = Result<Vec<QuotaSample>, AdapterError>> + Send;
}
