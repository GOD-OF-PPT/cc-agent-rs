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

/// Multi-subscription isolated CLI profile configuration (`S-19` §一 #2 / `UC-09` / `B-03`).
/// Strictly passes official CLI config directory env vars only; never reads credential files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelProfileConfig {
    pub harness: HarnessKind,
    pub channel_id: String,
    pub display_name: String,
    pub is_default: bool,
    pub config_dir: Option<PathBuf>,
}

/// Official CLI configuration directory environment variable per Harness (`B-03` isolation).
pub fn env_var_for_harness(harness: HarnessKind) -> &'static str {
    match harness {
        HarnessKind::Droid => "FACTORY_CONFIG_DIR",
        HarnessKind::Codex => "CODEX_HOME",
        HarnessKind::Claude => "CLAUDE_CONFIG_DIR",
        HarnessKind::Agy => "AGY_CONFIG_DIR",
    }
}

/// Resolves the isolated CLI config directory for `(harness, channel_id)` (`S-19` §一 #2 / `B-03`).
///
/// Order:
/// 1. Explicit adapter `channel_dirs` override (with empty `channel_id` normalized to `"default"`).
/// 2. Auto-discovered host channel directory under `<home>/.cc-agent-rs/channels/{slug}/{channel_id}`
///    (and `<home>/.factory/channels/{channel_id}` for `Droid`), strictly checking directory existence
///    (`Path::is_dir`) without reading any files (`B-03`).
pub fn resolve_channel_config_dir(
    harness: HarnessKind,
    channel_id: &str,
    explicit_dirs: &std::collections::HashMap<String, PathBuf>,
    home_dir: Option<&Path>,
) -> Option<PathBuf> {
    let trimmed = channel_id.trim();
    let eff = if trimmed.is_empty() { "default" } else { trimmed };
    if let Some(dir) = explicit_dirs.get(eff) {
        return Some(dir.clone());
    }
    if eff == "default" {
        return None;
    }
    // Single safe path segment guard (reject traversal / hidden / control characters)
    if eff.starts_with('.')
        || eff.contains('/')
        || eff.contains('\\')
        || eff.contains("..")
        || eff.chars().any(|c| c == '\0' || c.is_control())
    {
        return None;
    }
    let home = home_dir?;
    let slug = match harness {
        HarnessKind::Claude => "claude",
        HarnessKind::Codex => "codex",
        HarnessKind::Agy => "agy",
        HarnessKind::Droid => "droid",
    };
    let primary = home
        .join(".cc-agent-rs")
        .join("channels")
        .join(slug)
        .join(eff);
    if primary.is_dir() {
        return Some(primary);
    }
    if harness == HarnessKind::Droid {
        let factory_candidate = home.join(".factory").join("channels").join(eff);
        if factory_candidate.is_dir() {
            return Some(factory_candidate);
        }
    }
    None
}

/// Scoped local `cc-daemon mcp-stdio` server descriptor injected into Harness turns (`S-24` §一 #1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpStdioServerConfig {
    pub name: String,
    pub command: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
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
    /// Multi-subscription channel identifier (`"default"` or configured pool channel like `"sub-b"`, `S-19`).
    pub channel_id: String,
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
    /// Optional Host-local scoped `rmcp` `mcp-stdio` bridge injected into the CLI (`S-24`).
    pub mcp_stdio: Option<McpStdioServerConfig>,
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
            .field("channel_id", &self.channel_id)
            .field("permission_level", &self.permission_level)
            .field("worktree_path", &self.worktree_path)
            .field("external_thread_id", &self.external_thread_id)
            .field("has_approval_handler", &self.approval_handler.is_some())
            .field("has_mcp_stdio", &self.mcp_stdio.is_some())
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

    /// Source-harness-aware authoritative `/handoff` extraction (`S-21`).
    /// Single-harness adapters default to `extract_authoritative_handoff`; multi-harness
    /// routers override this to dispatch to the exact source CLI runtime.
    fn extract_authoritative_handoff_for(
        &self,
        _harness: HarnessKind,
        session_anchor: &str,
        worktree: &Path,
    ) -> impl Future<Output = Result<Option<String>, AdapterError>> + Send {
        self.extract_authoritative_handoff(session_anchor, worktree)
    }

    fn probe_quota(&self) -> impl Future<Output = Result<Vec<QuotaSample>, AdapterError>> + Send;
}

/// Request payload for zero-API-Key visual design image generation via Host Codex subscription (`S-27` / `GAS-03`).
#[derive(Debug, Clone)]
pub struct DesignImageRequest {
    pub host_id: String,
    pub task_id: String,
    pub worktree_path: PathBuf,
    pub prompt: String,
    pub reference_image: Option<TurnImageAttachment>,
    pub channel_id: Option<String>,
}

/// Captured raw image bytes & detected MIME type from a Codex `ImageGenerationThreadItem` (`S-27`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedDesignImage {
    pub bytes: Vec<u8>,
    pub mime: String,
    pub revised_prompt: Option<String>,
}

/// Object-safe Host seam for zero-Key multimodal design image generation (`S-27` §一 #1).
///
/// Strictly reuses the Host's logged-in Codex subscription session (`codex app-server`) —
/// NEVER accepts OpenAI API Keys or extracts OAuth tokens (`B-03`, `domain-spec.md` §6).
pub trait DesignImageGenerator: Send + Sync {
    fn generate_design_image<'a>(
        &'a self,
        req: DesignImageRequest,
    ) -> std::pin::Pin<
        Box<dyn Future<Output = Result<GeneratedDesignImage, AppError>> + Send + 'a>,
    >;
}
