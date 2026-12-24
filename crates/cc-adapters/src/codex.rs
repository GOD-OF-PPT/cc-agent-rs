//! Production Codex CLI `app-server` Harness Adapter (`S-18` / `SR-06` / `UC-09` / `B-03`).
//!
//! Drives local `codex app-server --stdio` over bidirectional NDJSON JSON-RPC 2.0
//! (`initialize` -> `initialized` -> `thread/start|resume` -> `turn/start|steer|interrupt`)
//! strictly via the user's local subscription without touching credentials (`B-03`).
//!
//! Architectural & security invariants (`CODING_STANDARDS.md#CS-10`, `FD-2`, `FD-3`):
//! - Zero `unsafe` code and zero `serde_json::Value` allocations on the streaming NDJSON hot path.
//! - Bounded `4 MiB` `BoundedLineReader` prevents OOM on huge lines (`TRUNCATED_OUTPUT_MARKER`).
//! - `approvalPolicy: "on-request"` + `approvalsReviewer: "user"` in ALL permission modes so
//!   Layer-0 `CommandSafetyGuard` inspects every shell command even under `PermissionLevel::FullAuto`.
//! - Dynamic model discovery (`model/list`) + deterministic `EffortLevel` capability clamping
//!   (`clamp_codex_effort`) never crashes on unsupported effort levels or unknown future model IDs.
//! - Native live mid-turn steering (`turn/steer`, `SteerMode::NativeLive`) without process restart.
//! - Real-time `account/rateLimits/updated` & `account/rateLimits/read` quota telemetry emitting
//!   `DomainEvent::QuotaUpdated` and strict `RateLimitExhausted` vs `TransientNetwork` classification.
//! - Exhaustive `SecretRedactor` scrubbing on every outbound `DomainEvent`, `AppError`, and model DTO.

use crate::claude::{
    BoundedLine, BoundedLineReader, DEFAULT_MAX_LINE_BYTES, TRUNCATED_OUTPUT_MARKER,
    redact_app_error, redact_domain_event, terminate_guard_async,
};
use crate::doctor::{DoctorProbeConfig, extract_semantic_version, resolve_binary_in_paths};
use crate::harness::{
    AdapterCancelToken, AdapterError, ApprovalWaitOutcome, DesignImageGenerator,
    DesignImageRequest, EventSink, GeneratedDesignImage, HarnessAdapter, HarnessCapabilities,
    MidTurnSteerSignal, PendingToolApprovalRequest, QuotaSample, SteerReceiver, TurnOutcome,
    TurnSpec,
};
use crate::process_guard::{
    ProcessTreeGuard, configure_tokio_command_process_group, create_native_process_tree_guard,
};
use crate::safe_cmd_ast::SafeCommandAstEvaluator;
use crate::safety_guard::{CommandSafetyGuard, ConstitutionalSafetyGuard, SafetyVerdict};
use base64::Engine as _;
use cc_crypto::SecretRedactor;
use cc_protocol::{
    AppError, DomainEvent, EffortLevel, ErrorCode, ExecutorTriple, HarnessKind,
    HarnessModelDescriptor, MAX_ASSET_BYTES, PermissionLevel, QuotaHealth, RiskLevel, RoleSlot,
    SessionTrustRule, SteerMode, ToolCategory, TurnErrorCategory,
};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

/// Default `codex app-server` initialize handshake timeout (`S-18` §三).
pub const DEFAULT_CODEX_BOOT_TIMEOUT: Duration = Duration::from_secs(10);

/// Default `probe_capabilities` / `probe_quota` timeout.
const DEFAULT_CODEX_PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// Default read-only authoritative `/handoff` extraction timeout.
const DEFAULT_CODEX_HANDOFF_TIMEOUT: Duration = Duration::from_secs(30);

/// Bounded stderr tail retained for error classification (`AuthExpired`, `RateLimitExhausted`, etc.).
const MAX_STDERR_TAIL_BYTES: usize = 16 * 1024;

/// Bounded preview slice when a single NDJSON line exceeds `4 MiB`.
const TRUNCATED_LINE_PREVIEW_BYTES: usize = 32 * 1024;

/// Default model context window for token percentage estimation when omitted by server.
const DEFAULT_CODEX_CONTEXT_WINDOW: f64 = 200_000.0;

/// Canonical read-only authoritative handoff prompt sent to `extract_authoritative_handoff`.
const AUTHORITATIVE_HANDOFF_PROMPT: &str = "Generate a concise, verbatim handoff summary for the next coding agent in this same worktree. Include: (1) current goal and completed steps, (2) modified files and exact verification state, (3) remaining work, blockers, and key decisions. Do NOT run commands or edit files.";

/// Runtime configuration for [`CodexAdapter`].
#[derive(Clone)]
pub struct CodexAdapterConfig {
    /// Optional explicit executable path (used in vertical tests with programmable fake `codex`).
    pub binary_override: Option<PathBuf>,
    /// Candidate directories searched when `binary_override` is `None`.
    pub search_paths: Vec<PathBuf>,
    /// Optional `HOME` / `USERPROFILE` directory.
    pub home_dir: Option<PathBuf>,
    /// Optional `~/.cc-agent-rs/pids` directory for `OrphanPgidRecord` persistence (`S-10`).
    pub pids_dir: Option<PathBuf>,
    /// Logical subscription channel identifier (defaults to `"default"`).
    pub channel_id: String,
    /// Layer-0 Constitutional Safety Guard (defaults to [`ConstitutionalSafetyGuard`]).
    pub safety_guard: Arc<dyn CommandSafetyGuard>,
    /// Hard single-line & per-tool output byte ceiling (defaults to `4 MiB`).
    pub max_line_bytes: usize,
    /// Handshake timeout covering `initialize` + `initialized` (defaults to `10 s`).
    pub boot_timeout: Duration,
    /// Timeout for `probe_capabilities` & `probe_quota` (defaults to `3 s`).
    pub probe_timeout: Duration,
    /// Timeout for read-only `extract_authoritative_handoff` (defaults to `30 s`).
    pub handoff_timeout: Duration,
    /// Optional isolated environment overrides (e.g. `CODEX_HOME` for multi-channel pools).
    pub extra_env: Vec<(String, String)>,
    /// Per-subscription isolated `CODEX_HOME` mapping (`channel_id -> PathBuf`, `B-03`).
    pub channel_dirs: HashMap<String, PathBuf>,
}

impl std::fmt::Debug for CodexAdapterConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CodexAdapterConfig")
            .field("binary_override", &self.binary_override)
            .field("search_paths_len", &self.search_paths.len())
            .field("home_dir", &self.home_dir)
            .field("pids_dir", &self.pids_dir)
            .field("channel_id", &self.channel_id)
            .field("max_line_bytes", &self.max_line_bytes)
            .field("boot_timeout", &self.boot_timeout)
            .field("probe_timeout", &self.probe_timeout)
            .field("handoff_timeout", &self.handoff_timeout)
            .field("channel_dirs_len", &self.channel_dirs.len())
            .finish()
    }
}

impl CodexAdapterConfig {
    pub fn system_default() -> Self {
        let probe = DoctorProbeConfig::system_default();
        Self {
            binary_override: None,
            search_paths: probe.search_paths,
            home_dir: probe.home_dir,
            pids_dir: Some(crate::process_guard::default_daemon_pids_dir()),
            channel_id: "default".to_owned(),
            safety_guard: Arc::new(ConstitutionalSafetyGuard::new()),
            max_line_bytes: DEFAULT_MAX_LINE_BYTES,
            boot_timeout: DEFAULT_CODEX_BOOT_TIMEOUT,
            probe_timeout: DEFAULT_CODEX_PROBE_TIMEOUT,
            handoff_timeout: DEFAULT_CODEX_HANDOFF_TIMEOUT,
            extra_env: Vec::new(),
            channel_dirs: HashMap::new(),
        }
    }

    pub fn with_binary(binary: PathBuf) -> Self {
        Self {
            binary_override: Some(binary),
            search_paths: Vec::new(),
            home_dir: None,
            pids_dir: None,
            channel_id: "default".to_owned(),
            safety_guard: Arc::new(ConstitutionalSafetyGuard::new()),
            max_line_bytes: DEFAULT_MAX_LINE_BYTES,
            boot_timeout: DEFAULT_CODEX_BOOT_TIMEOUT,
            probe_timeout: DEFAULT_CODEX_PROBE_TIMEOUT,
            handoff_timeout: DEFAULT_CODEX_HANDOFF_TIMEOUT,
            extra_env: Vec::new(),
            channel_dirs: HashMap::new(),
        }
    }

    pub fn with_pids_dir(mut self, pids_dir: PathBuf) -> Self {
        self.pids_dir = Some(pids_dir);
        self
    }

    pub fn with_channel_id(mut self, channel_id: impl Into<String>) -> Self {
        let clean = channel_id.into();
        self.channel_id = if clean.trim().is_empty() {
            "default".to_owned()
        } else {
            clean
        };
        self
    }

    pub fn with_safety_guard(mut self, guard: Arc<dyn CommandSafetyGuard>) -> Self {
        self.safety_guard = guard;
        self
    }

    pub fn with_boot_timeout(mut self, timeout: Duration) -> Self {
        self.boot_timeout = timeout;
        self
    }

    pub fn with_probe_timeout(mut self, timeout: Duration) -> Self {
        self.probe_timeout = timeout;
        self
    }

    pub fn with_handoff_timeout(mut self, timeout: Duration) -> Self {
        self.handoff_timeout = timeout;
        self
    }

    pub fn with_max_line_bytes(mut self, max_line_bytes: usize) -> Self {
        self.max_line_bytes = max_line_bytes.max(1024);
        self
    }

    pub fn with_extra_env(mut self, extra_env: Vec<(String, String)>) -> Self {
        self.extra_env = extra_env;
        self
    }

    /// Registers an isolated `CODEX_HOME` directory for a subscription `channel_id` (`S-19` / `B-03`).
    pub fn with_channel_dir(mut self, channel_id: impl Into<String>, config_dir: PathBuf) -> Self {
        let ch = channel_id.into();
        if !ch.trim().is_empty() {
            self.channel_dirs.insert(ch.trim().to_owned(), config_dir);
        }
        self
    }
}

type ImageCaptureSinkMap = Arc<Mutex<HashMap<String, Arc<Mutex<Vec<GeneratedDesignImage>>>>>>;

/// Production Codex `app-server` adapter implementing [`HarnessAdapter`] (`S-18`) and
/// zero-Key [`DesignImageGenerator`] (`S-27` / `GAS-03`).
#[derive(Clone)]
pub struct CodexAdapter {
    config: CodexAdapterConfig,
    redactor: Arc<SecretRedactor>,
    latest_quota: Arc<Mutex<HashMap<String, QuotaSample>>>,
    discovered_models_cache: Arc<Mutex<Vec<HarnessModelDescriptor>>>,
    image_capture_sinks: ImageCaptureSinkMap,
}

impl CodexAdapter {
    pub fn new(config: CodexAdapterConfig) -> Self {
        Self {
            config,
            redactor: Arc::new(SecretRedactor::new()),
            latest_quota: Arc::new(Mutex::new(HashMap::new())),
            discovered_models_cache: Arc::new(Mutex::new(Vec::new())),
            image_capture_sinks: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn system_default() -> Self {
        Self::new(CodexAdapterConfig::system_default())
    }

    pub fn with_channel_dir(mut self, channel_id: impl Into<String>, config_dir: PathBuf) -> Self {
        let ch = channel_id.into();
        if !ch.trim().is_empty() {
            self.config
                .channel_dirs
                .insert(ch.trim().to_owned(), config_dir);
        }
        self
    }

    pub fn resolve_binary(&self) -> Option<PathBuf> {
        if let Some(ref explicit) = self.config.binary_override {
            if explicit.is_file() {
                return Some(explicit.clone());
            }
            return None;
        }
        resolve_binary_in_paths("codex", &self.config.search_paths)
    }

    fn effective_channel_id(&self, spec_channel: &str) -> String {
        let trimmed = spec_channel.trim();
        if !trimmed.is_empty() && trimmed != "default" {
            self.redactor.redact_cow(trimmed).into_owned()
        } else if !self.config.channel_id.trim().is_empty() {
            self.redactor
                .redact_cow(self.config.channel_id.trim())
                .into_owned()
        } else {
            "default".to_owned()
        }
    }

    fn env_for_channel(&self, channel_id: &str) -> Vec<(String, String)> {
        let mut env = self.config.extra_env.clone();
        if let Some(dir) = crate::harness::resolve_channel_config_dir(
            HarnessKind::Codex,
            channel_id,
            &self.config.channel_dirs,
            self.config.home_dir.as_deref(),
        ) {
            env.push((
                crate::harness::env_var_for_harness(HarnessKind::Codex).to_owned(),
                dir.to_string_lossy().into_owned(),
            ));
        }
        env
    }

    /// Returns the most recently observed cached quota sample, if any.
    pub fn cached_quota(&self) -> Option<QuotaSample> {
        self.latest_quota.lock().ok().and_then(|g| {
            g.get(&self.config.channel_id)
                .cloned()
                .or_else(|| g.values().next().cloned())
        })
    }

    fn record_quota_sample(&self, mut sample: QuotaSample) {
        sample.channel_id = self.redactor.redact_cow(&sample.channel_id).into_owned();
        if let Ok(mut guard) = self.latest_quota.lock() {
            guard.insert(sample.channel_id.clone(), sample);
        }
    }

    fn record_discovered_models(&self, models: &[HarnessModelDescriptor]) {
        if !models.is_empty()
            && let Ok(mut guard) = self.discovered_models_cache.lock()
        {
            *guard = models.to_vec();
        }
    }

    fn effective_model_catalog(&self) -> Vec<HarnessModelDescriptor> {
        if let Ok(guard) = self.discovered_models_cache.lock()
            && !guard.is_empty()
        {
            return guard.clone();
        }
        default_codex_fallback_models()
    }

    async fn emit_redacted(&self, sink: &EventSink, mut event: DomainEvent) {
        redact_domain_event(&mut event, &self.redactor);
        let _ = sink.send(event).await;
    }

    /// Probes live Codex models via `initialize` -> `initialized` -> `model/list`.
    pub async fn probe_discovered_models(
        &self,
    ) -> Result<Vec<HarnessModelDescriptor>, AdapterError> {
        let Some(binary) = self.resolve_binary() else {
            return Err(AdapterError::NotInstalled {
                detail: "宿主机未检测到已安装的 Codex CLI，请先前往环境体检查看安装与登录命令"
                    .to_owned(),
            });
        };
        let models = probe_codex_models_fast_with_env(
            &binary,
            self.config.home_dir.as_deref(),
            &self.config.extra_env,
            self.config.boot_timeout.min(Duration::from_secs(5)),
            &self.redactor,
        )
        .await;
        if models.is_empty() {
            Ok(default_codex_fallback_models())
        } else {
            self.record_discovered_models(&models);
            Ok(models)
        }
    }
}

// ============================================================================
// Model Catalog, Bidirectional Alias Normalization & Effort Capability Clamping
// ============================================================================

/// Graceful fallback Codex model descriptors used when `codex` is installed but unauthenticated
/// or `model/list` is unavailable; never treated as a closed hardcoded allowlist (`B-03`).
pub fn default_codex_fallback_models() -> Vec<HarnessModelDescriptor> {
    vec![
        HarnessModelDescriptor {
            harness: HarnessKind::Codex,
            canonical_id: "gpt-6.2-sol".to_owned(),
            display_name: "GPT-6.2 Sol".to_owned(),
            aliases: vec![
                "gpt-6-2-sol".to_owned(),
                "gpt6.2-sol".to_owned(),
                "sol".to_owned(),
            ],
            supported_efforts: vec![
                EffortLevel::Low,
                EffortLevel::Medium,
                EffortLevel::High,
                EffortLevel::Xhigh,
            ],
            supports_images: true,
        },
        HarnessModelDescriptor {
            harness: HarnessKind::Codex,
            canonical_id: "gpt-5.4".to_owned(),
            display_name: "GPT-5.4".to_owned(),
            aliases: vec!["gpt-5-4".to_owned(), "gpt5.4".to_owned()],
            supported_efforts: vec![
                EffortLevel::Low,
                EffortLevel::Medium,
                EffortLevel::High,
                EffortLevel::Xhigh,
            ],
            supports_images: true,
        },
        HarnessModelDescriptor {
            harness: HarnessKind::Codex,
            canonical_id: "o3".to_owned(),
            display_name: "o3".to_owned(),
            aliases: vec!["o3-high".to_owned(), "openai-o3".to_owned()],
            supported_efforts: vec![EffortLevel::Low, EffortLevel::Medium, EffortLevel::High],
            supports_images: true,
        },
    ]
}

fn canonical_alias_key(raw: &str) -> String {
    raw.trim()
        .to_ascii_lowercase()
        .replace(['_', '.', ' '], "-")
}

fn derive_codex_aliases(canonical_id: &str, display_name: &str) -> Vec<String> {
    let mut aliases = Vec::new();
    let lower = canonical_id.trim().to_ascii_lowercase();
    let hyphenated = lower.replace('.', "-");
    if hyphenated != lower {
        aliases.push(hyphenated);
    }
    let dotted = lower.replace('-', ".");
    if dotted != lower && !aliases.contains(&dotted) {
        aliases.push(dotted);
    }
    let disp_key = canonical_alias_key(display_name);
    if !disp_key.is_empty() && disp_key != canonical_alias_key(canonical_id) {
        aliases.push(disp_key);
    }
    aliases.sort();
    aliases.dedup();
    aliases
}

/// Bidirectionally normalizes a requested Codex model ID against the discovered catalog while
/// forwarding unknown future model identifiers verbatim (`S-18` §一 #3).
pub fn normalize_codex_model_id(requested: &str, discovered: &[HarnessModelDescriptor]) -> String {
    let trimmed = requested.trim();
    if trimmed.is_empty() {
        return discovered
            .first()
            .map(|m| m.canonical_id.clone())
            .unwrap_or_else(|| "gpt-6.2-sol".to_owned());
    }
    let req_key = canonical_alias_key(trimmed);

    if let Some(found) = discovered
        .iter()
        .find(|m| canonical_alias_key(&m.canonical_id) == req_key)
    {
        return found.canonical_id.clone();
    }

    if let Some(found) = discovered.iter().find(|m| {
        canonical_alias_key(&m.display_name) == req_key
            || m.aliases.iter().any(|a| canonical_alias_key(a) == req_key)
    }) {
        return found.canonical_id.clone();
    }

    trimmed.to_owned()
}

fn effort_rank(effort: EffortLevel) -> u8 {
    match effort {
        EffortLevel::Low => 0,
        EffortLevel::Medium => 1,
        EffortLevel::High => 2,
        EffortLevel::Xhigh => 3,
        EffortLevel::Max => 4,
    }
}

/// Deterministically clamps a requested [`EffortLevel`] into the model's supported reasoning
/// efforts (and Codex's maximum wire tier `xhigh`) without rejecting unknown future models.
pub fn clamp_codex_effort(requested: EffortLevel, supported: &[EffortLevel]) -> EffortLevel {
    // Codex app-server reasoning tiers cap at `xhigh` (no `max` tier on wire).
    let effective_supported: Vec<EffortLevel> = if supported.is_empty() {
        vec![
            EffortLevel::Low,
            EffortLevel::Medium,
            EffortLevel::High,
            EffortLevel::Xhigh,
        ]
    } else {
        let mut list: Vec<EffortLevel> = supported
            .iter()
            .copied()
            .map(|e| {
                if e == EffortLevel::Max {
                    EffortLevel::Xhigh
                } else {
                    e
                }
            })
            .collect();
        list.sort_by_key(|e| effort_rank(*e));
        list.dedup();
        list
    };

    let target = if requested == EffortLevel::Max {
        EffortLevel::Xhigh
    } else {
        requested
    };

    if effective_supported.contains(&target) {
        return target;
    }

    let req_rank = effort_rank(target);
    if let Some(&lower) = effective_supported
        .iter()
        .rev()
        .find(|e| effort_rank(**e) <= req_rank)
    {
        return lower;
    }

    effective_supported
        .first()
        .copied()
        .unwrap_or(EffortLevel::High)
}

/// Converts a clamped [`EffortLevel`] into the canonical `codex app-server` wire string.
pub fn effort_to_codex_wire(effort: EffortLevel) -> &'static str {
    match effort {
        EffortLevel::Low => "low",
        EffortLevel::Medium => "medium",
        EffortLevel::High => "high",
        EffortLevel::Xhigh | EffortLevel::Max => "xhigh",
    }
}

fn parse_codex_effort(raw: &str) -> Option<EffortLevel> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "low" | "minimal" => Some(EffortLevel::Low),
        "medium" | "med" => Some(EffortLevel::Medium),
        "high" => Some(EffortLevel::High),
        "xhigh" | "extra_high" | "extra-high" | "x-high" => Some(EffortLevel::Xhigh),
        "max" => Some(EffortLevel::Max),
        _ => None,
    }
}

fn supported_efforts_for_model(
    canonical_id: &str,
    catalog: &[HarnessModelDescriptor],
) -> Vec<EffortLevel> {
    let key = canonical_alias_key(canonical_id);
    if let Some(found) = catalog.iter().find(|m| {
        canonical_alias_key(&m.canonical_id) == key
            || m.aliases.iter().any(|a| canonical_alias_key(a) == key)
    }) && !found.supported_efforts.is_empty()
    {
        return found.supported_efforts.clone();
    }
    vec![
        EffortLevel::Low,
        EffortLevel::Medium,
        EffortLevel::High,
        EffortLevel::Xhigh,
    ]
}

// ============================================================================
// Typed Zero-`Value` JSON-RPC 2.0 Wire Definitions (`codex-cli 0.171.0` v2)
// ============================================================================

#[derive(Serialize)]
struct JsonRpcRequest<'a, P: Serialize> {
    jsonrpc: &'static str,
    id: u64,
    method: &'a str,
    params: P,
}

#[derive(Serialize)]
struct JsonRpcNotification<'a> {
    jsonrpc: &'static str,
    method: &'a str,
}

#[derive(Serialize)]
struct JsonRpcResponse<R: Serialize> {
    jsonrpc: &'static str,
    id: Box<RawValue>,
    result: R,
}

#[derive(Deserialize)]
struct IncomingRpcMessage {
    #[serde(default)]
    id: Option<Box<RawValue>>,
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    params: Option<Box<RawValue>>,
    #[serde(default)]
    result: Option<Box<RawValue>>,
    #[serde(default)]
    error: Option<JsonRpcErrorObject>,
}

#[derive(Debug, Deserialize)]
struct JsonRpcErrorObject {
    #[serde(default)]
    message: String,
    #[serde(default)]
    data: Option<Box<RawValue>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InitializeParams<'a> {
    client_info: ClientInfo<'a>,
    capabilities: EmptyObject,
}

#[derive(Serialize)]
struct ClientInfo<'a> {
    name: &'a str,
    version: &'a str,
}

#[derive(Serialize)]
struct EmptyObject {}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ThreadStartParams<'a> {
    model: &'a str,
    cwd: &'a str,
    approval_policy: &'static str,
    approvals_reviewer: &'static str,
    sandbox: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ThreadResumeParams<'a> {
    thread_id: &'a str,
    model: &'a str,
    cwd: &'a str,
    approval_policy: &'static str,
    approvals_reviewer: &'static str,
    sandbox: &'static str,
    exclude_turns: bool,
}

#[derive(Deserialize)]
struct ThreadEnvelopeResult {
    thread: ThreadRef,
}

#[derive(Deserialize)]
struct ThreadRef {
    id: String,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum CodexUserInput {
    Text {
        text: String,
        text_elements: Vec<EmptyObject>,
    },
    LocalImage {
        path: String,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TurnStartParams<'a> {
    thread_id: &'a str,
    input: Vec<CodexUserInput>,
    cwd: &'a str,
    model: &'a str,
    effort: &'a str,
    approval_policy: &'static str,
    approvals_reviewer: &'static str,
}

#[derive(Deserialize)]
struct TurnEnvelopeResult {
    turn: TurnSummaryWire,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TurnSteerParams<'a> {
    thread_id: &'a str,
    expected_turn_id: &'a str,
    input: Vec<CodexUserInput>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TurnInterruptParams<'a> {
    thread_id: &'a str,
    turn_id: &'a str,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurnSummaryWire {
    #[serde(default)]
    id: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    error: Option<CodexTurnErrorWire>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurnNotificationWire {
    turn: TurnSummaryWire,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CodexTurnErrorWire {
    #[serde(default)]
    message: String,
    #[serde(default)]
    codex_error_info: Option<CodexErrorInfoWire>,
    #[serde(default)]
    additional_details: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum CodexErrorInfoWire {
    Tag(String),
    Structured(CodexErrorInfoStructured),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CodexErrorInfoStructured {
    #[serde(default)]
    http_connection_failed: Option<HttpStatusPayload>,
    #[serde(default)]
    response_stream_connection_failed: Option<HttpStatusPayload>,
    #[serde(default)]
    response_stream_disconnected: Option<HttpStatusPayload>,
    #[serde(default)]
    response_too_many_failed_attempts: Option<HttpStatusPayload>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HttpStatusPayload {
    #[serde(default)]
    http_status_code: Option<u16>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ServerErrorNotificationWire {
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    error: Option<CodexTurnErrorWire>,
    #[serde(default)]
    will_retry: Option<bool>,
}

#[derive(Deserialize)]
struct ModelListResponseWire {
    #[serde(default)]
    data: Vec<CodexModelEntryWire>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CodexModelEntryWire {
    #[serde(default)]
    id: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    display_name: String,
    #[serde(default)]
    hidden: bool,
    #[serde(default)]
    supported_reasoning_efforts: Vec<ReasoningEffortOptionWire>,
    #[serde(default)]
    input_modalities: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReasoningEffortOptionWire {
    #[serde(default)]
    reasoning_effort: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GetAccountRateLimitsResponseWire {
    #[serde(default)]
    rate_limits: Option<RateLimitSnapshotWire>,
    #[serde(default)]
    rate_limits_by_limit_id: Option<HashMap<String, RateLimitSnapshotWire>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountRateLimitsUpdatedWire {
    rate_limits: RateLimitSnapshotWire,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RateLimitSnapshotWire {
    #[serde(default)]
    primary: Option<RateLimitWindowWire>,
    #[serde(default)]
    secondary: Option<RateLimitWindowWire>,
    #[serde(default)]
    spend_control_reached: Option<bool>,
    #[serde(default)]
    rate_limit_reached_type: Option<Box<RawValue>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RateLimitWindowWire {
    #[serde(default)]
    used_percent: f64,
    #[serde(default)]
    resets_at: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ItemNotificationWire {
    item: ThreadItemWire,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadItemWire {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    id: String,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    summary: Vec<String>,
    #[serde(default)]
    content: Vec<String>,
    #[serde(default)]
    command: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    command_actions: Vec<CommandActionWire>,
    #[serde(default)]
    aggregated_output: Option<String>,
    #[serde(default)]
    exit_code: Option<i32>,
    #[serde(default)]
    duration_ms: Option<u64>,
    #[serde(default)]
    changes: Vec<FileUpdateChangeWire>,
    #[serde(default)]
    server: Option<String>,
    #[serde(default)]
    tool: Option<String>,
    #[serde(default)]
    read_only_hint: Option<bool>,
    #[serde(default)]
    query: Option<String>,
    #[serde(default)]
    success: Option<bool>,
    #[serde(default)]
    result: Option<String>,
    #[serde(default, alias = "b64_json", alias = "image_base64", alias = "data")]
    image_base64: Option<String>,
    #[serde(default, alias = "mime_type")]
    mime_type: Option<String>,
    #[serde(default, alias = "revised_prompt")]
    revised_prompt: Option<String>,
    #[serde(default, alias = "image_path", alias = "output_path", alias = "file_path")]
    output_path: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommandActionWire {
    #[serde(rename = "type", default)]
    kind: String,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileUpdateChangeWire {
    #[serde(default)]
    path: String,
    #[serde(default)]
    diff: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeltaNotificationWire {
    #[serde(default)]
    item_id: Option<String>,
    #[serde(default)]
    delta: Option<String>,
    #[serde(default)]
    text: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadTokenUsageUpdatedWire {
    token_usage: ThreadTokenUsageWire,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadTokenUsageWire {
    #[serde(default)]
    total: TokenUsageBreakdownWire,
    #[serde(default)]
    last: TokenUsageBreakdownWire,
    #[serde(default)]
    model_context_window: Option<u64>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TokenUsageBreakdownWire {
    #[serde(default)]
    total_tokens: u64,
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommandExecutionApprovalParamsWire {
    #[serde(default)]
    item_id: String,
    #[serde(default)]
    command: Option<String>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileChangeApprovalParamsWire {
    #[serde(default)]
    item_id: String,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    grant_root: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyExecCommandApprovalParamsWire {
    #[serde(default)]
    call_id: String,
    #[serde(default)]
    command: Vec<String>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyApplyPatchApprovalParamsWire {
    #[serde(default)]
    call_id: String,
    #[serde(default)]
    file_changes: Option<HashMap<String, Box<RawValue>>>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    grant_root: Option<String>,
}

#[derive(Serialize)]
struct V2ApprovalResponse<'a> {
    decision: &'a str,
}

#[derive(Serialize)]
struct LegacyApprovalAllowResponse<'a> {
    decision: &'a str,
}

#[derive(Serialize)]
struct LegacyApprovalDenyResponse {
    decision: LegacyDenyDecision,
}

#[derive(Serialize)]
struct LegacyDenyDecision {
    denied: LegacyDenyPayload,
}

#[derive(Serialize)]
struct LegacyDenyPayload {
    rejection: String,
}

#[derive(Serialize)]
struct ApprovalInputSummary<'a> {
    tool: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    command: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cwd: Option<&'a str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    paths: Vec<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'a str>,
}

// ============================================================================
// Live Subprocess Wrapper & Guaranteed ProcessTreeGuard Cleanup
// ============================================================================

struct LiveCodexProcess {
    child: Child,
    stdin: Option<ChildStdin>,
    reader: BoundedLineReader<ChildStdout>,
    guard: Arc<dyn ProcessTreeGuard>,
    stderr_task: Option<tokio::task::JoinHandle<String>>,
    next_id: u64,
}

fn build_codex_mcp_override_args(cfg: &crate::harness::McpStdioServerConfig) -> Vec<String> {
    let mut out = Vec::new();
    let safe_name: String = cfg
        .name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if safe_name.is_empty() {
        return out;
    }
    if let Ok(cmd_val) = serde_json::to_string(&cfg.command.to_string_lossy()) {
        out.push("-c".to_owned());
        out.push(format!("mcp_servers.{safe_name}.command={cmd_val}"));
    }
    if let Ok(args_val) = serde_json::to_string(&cfg.args) {
        out.push("-c".to_owned());
        out.push(format!("mcp_servers.{safe_name}.args={args_val}"));
    }
    for (k, v) in &cfg.env {
        let safe_key: String = k
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if safe_key.is_empty() {
            continue;
        }
        if let Ok(env_val) = serde_json::to_string(v) {
            out.push("-c".to_owned());
            out.push(format!("mcp_servers.{safe_name}.env.{safe_key}={env_val}"));
        }
    }
    out
}

impl LiveCodexProcess {
    fn spawn(
        binary: &Path,
        cwd: &Path,
        home_dir: Option<&Path>,
        pids_dir: Option<&Path>,
        extra_env: &[(String, String)],
        max_line_bytes: usize,
        mcp_stdio: Option<&crate::harness::McpStdioServerConfig>,
    ) -> Result<Self, AdapterError> {
        let mut cmd = Command::new(binary);
        cmd.args(["app-server", "--stdio"]);
        if let Some(cfg) = mcp_stdio {
            cmd.args(build_codex_mcp_override_args(cfg));
        }
        cmd.current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("NO_COLOR", "1")
            .kill_on_drop(true);
        if let Some(home) = home_dir {
            cmd.env("HOME", home);
            cmd.env("USERPROFILE", home);
        }
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        configure_tokio_command_process_group(&mut cmd);

        let mut child = cmd.spawn().map_err(|e| AdapterError::ExecutionFailed {
            detail: format!("无法启动 codex app-server：{e}"),
        })?;

        let guard_box = create_native_process_tree_guard(pids_dir.map(Path::to_path_buf)).map_err(
            |e| AdapterError::Internal {
                detail: format!("创建 ProcessTreeGuard 失败：{e}"),
            },
        )?;
        let guard: Arc<dyn ProcessTreeGuard> = Arc::from(guard_box);

        if let Some(pid) = child.id()
            && let Err(e) = guard.attach(pid)
        {
            let _ = child.start_kill();
            return Err(AdapterError::Internal {
                detail: format!("绑定 codex 进程树守卫失败：{e}"),
            });
        }

        let stdin = child.stdin.take().ok_or_else(|| AdapterError::Internal {
            detail: "codex app-server 缺少标准输入管道".to_owned(),
        })?;
        let stdout = child.stdout.take().ok_or_else(|| AdapterError::Internal {
            detail: "codex app-server 缺少标准输出管道".to_owned(),
        })?;
        let stderr_task = child.stderr.take().map(|mut stderr| {
            tokio::spawn(async move {
                let mut ring = Vec::with_capacity(MAX_STDERR_TAIL_BYTES);
                let mut buf = [0u8; 4096];
                while let Ok(n) = stderr.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    let slice = &buf[..n];
                    if slice.len() >= MAX_STDERR_TAIL_BYTES {
                        ring.clear();
                        ring.extend_from_slice(&slice[slice.len() - MAX_STDERR_TAIL_BYTES..]);
                    } else {
                        let overflow = (ring.len() + slice.len()).saturating_sub(MAX_STDERR_TAIL_BYTES);
                        if overflow > 0 {
                            ring.drain(..overflow);
                        }
                        ring.extend_from_slice(slice);
                    }
                }
                String::from_utf8_lossy(&ring).into_owned()
            })
        });

        Ok(Self {
            child,
            stdin: Some(stdin),
            reader: BoundedLineReader::new(stdout, max_line_bytes),
            guard,
            stderr_task,
            next_id: 1,
        })
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        id
    }

    async fn send_json<T: Serialize>(&mut self, msg: &T) -> Result<(), String> {
        let Some(stdin) = self.stdin.as_mut() else {
            return Err("codex stdin already closed".to_owned());
        };
        let mut encoded = serde_json::to_string(msg).map_err(|e| format!("encode rpc: {e}"))?;
        encoded.push('\n');
        stdin
            .write_all(encoded.as_bytes())
            .await
            .map_err(|e| format!("write rpc: {e}"))?;
        stdin.flush().await.map_err(|e| format!("flush rpc: {e}"))?;
        Ok(())
    }

    async fn send_request<P: Serialize>(&mut self, method: &str, params: P) -> Result<u64, String> {
        let id = self.alloc_id();
        let req = JsonRpcRequest {
            jsonrpc: "2.0",
            id,
            method,
            params,
        };
        self.send_json(&req).await?;
        Ok(id)
    }

    async fn send_initialized(&mut self) -> Result<(), String> {
        let notif = JsonRpcNotification {
            jsonrpc: "2.0",
            method: "initialized",
        };
        self.send_json(&notif).await
    }

    async fn shutdown(mut self) -> (Option<i32>, String) {
        self.stdin.take();
        terminate_guard_async(Arc::clone(&self.guard)).await;
        let exit_code = tokio::time::timeout(Duration::from_millis(800), self.child.wait())
            .await
            .ok()
            .and_then(Result::ok)
            .and_then(|s| s.code());
        let stderr_tail = if let Some(handle) = self.stderr_task.take() {
            tokio::time::timeout(Duration::from_millis(400), handle)
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or_default()
        } else {
            String::new()
        };
        (exit_code, stderr_tail)
    }
}

enum RpcReply {
    Result(Box<RawValue>),
    Error(JsonRpcErrorObject),
}

fn raw_id_matches_u64(raw: Option<&RawValue>, expected: u64) -> bool {
    let Some(r) = raw else {
        return false;
    };
    r.get().trim().parse::<u64>().ok() == Some(expected)
}

async fn read_reply_for_id(
    reader: &mut BoundedLineReader<ChildStdout>,
    expected_id: u64,
    cancel: Option<&AdapterCancelToken>,
) -> Result<RpcReply, String> {
    loop {
        let line_res = if let Some(tok) = cancel {
            tokio::select! {
                biased;
                _ = tok.cancelled() => return Err("cancelled".to_owned()),
                res = reader.next_line() => res,
            }
        } else {
            reader.next_line().await
        };

        match line_res {
            Ok(None) => return Err("codex app-server closed stdout unexpectedly".into()),
            Ok(Some(BoundedLine::Truncated { .. })) => continue,
            Ok(Some(BoundedLine::Complete(bytes))) => {
                let line = String::from_utf8_lossy(&bytes);
                let trimmed = line.trim();
                if !trimmed.starts_with('{') {
                    continue;
                }
                let Ok(msg) = serde_json::from_str::<IncomingRpcMessage>(trimmed) else {
                    continue;
                };
                if raw_id_matches_u64(msg.id.as_deref(), expected_id) {
                    if let Some(err) = msg.error {
                        return Ok(RpcReply::Error(err));
                    }
                    if let Some(res) = msg.result {
                        return Ok(RpcReply::Result(res));
                    }
                    return Ok(RpcReply::Result(
                        RawValue::from_string("{}".to_owned()).expect("valid json"),
                    ));
                }
            }
            Err(e) => return Err(format!("read stdout failed: {e}")),
        }
    }
}

/// Fast bounded `codex app-server --stdio` `model/list` discovery used by `HostDoctorProber`
/// and `CodexAdapter::probe_discovered_models` (`S-18` §三).
pub async fn probe_codex_models_fast(
    binary: &Path,
    home_dir: Option<&Path>,
    timeout: Duration,
    redactor: &SecretRedactor,
) -> Vec<HarnessModelDescriptor> {
    probe_codex_models_fast_with_env(binary, home_dir, &[], timeout, redactor).await
}

async fn probe_codex_models_fast_with_env(
    binary: &Path,
    home_dir: Option<&Path>,
    extra_env: &[(String, String)],
    timeout: Duration,
    redactor: &SecretRedactor,
) -> Vec<HarnessModelDescriptor> {
    let cwd = std::env::temp_dir();
    let Ok(mut proc) = LiveCodexProcess::spawn(
        binary,
        &cwd,
        home_dir,
        None,
        extra_env,
        DEFAULT_MAX_LINE_BYTES,
        None,
    ) else {
        return Vec::new();
    };

    let models = tokio::time::timeout(timeout, async {
        let init_id = proc
            .send_request(
                "initialize",
                InitializeParams {
                    client_info: ClientInfo {
                        name: "cc-agent-rs",
                        version: env!("CARGO_PKG_VERSION"),
                    },
                    capabilities: EmptyObject {},
                },
            )
            .await
            .ok()?;
        match read_reply_for_id(&mut proc.reader, init_id, None).await.ok()? {
            RpcReply::Result(_) => {}
            RpcReply::Error(_) => return None,
        }
        proc.send_initialized().await.ok()?;
        let list_id = proc.send_request("model/list", EmptyObject {}).await.ok()?;
        match read_reply_for_id(&mut proc.reader, list_id, None).await.ok()? {
            RpcReply::Result(raw) => {
                let parsed: ModelListResponseWire = serde_json::from_str(raw.get()).ok()?;
                Some(parse_codex_model_list(&parsed.data, redactor))
            }
            RpcReply::Error(_) => None,
        }
    })
    .await
    .ok()
    .flatten()
    .unwrap_or_default();

    // Guaranteed cleanup strictly OUTSIDE `tokio::time::timeout` (`S-18` §三).
    let _ = proc.shutdown().await;
    models
}

fn parse_codex_model_list(
    entries: &[CodexModelEntryWire],
    redactor: &SecretRedactor,
) -> Vec<HarnessModelDescriptor> {
    let mut out = Vec::new();
    for entry in entries {
        if entry.hidden {
            continue;
        }
        let raw_id = if !entry.id.trim().is_empty() {
            entry.id.trim()
        } else {
            entry.model.trim()
        };
        if raw_id.is_empty() {
            continue;
        }
        let canonical_id = redactor.redact_cow(raw_id).into_owned();
        let display_name = if entry.display_name.trim().is_empty() {
            canonical_id.clone()
        } else {
            redactor.redact_cow(entry.display_name.trim()).into_owned()
        };
        let mut supported_efforts: Vec<EffortLevel> = entry
            .supported_reasoning_efforts
            .iter()
            .filter_map(|opt| parse_codex_effort(&opt.reasoning_effort))
            .map(|e| {
                if e == EffortLevel::Max {
                    EffortLevel::Xhigh
                } else {
                    e
                }
            })
            .collect();
        supported_efforts.sort_by_key(|e| effort_rank(*e));
        supported_efforts.dedup();
        if supported_efforts.is_empty() {
            supported_efforts = vec![
                EffortLevel::Low,
                EffortLevel::Medium,
                EffortLevel::High,
                EffortLevel::Xhigh,
            ];
        }
        let supports_images = entry.input_modalities.is_empty()
            || entry
                .input_modalities
                .iter()
                .any(|m| m.eq_ignore_ascii_case("image"));
        let aliases = derive_codex_aliases(&canonical_id, &display_name);
        out.push(HarnessModelDescriptor {
            harness: HarnessKind::Codex,
            canonical_id,
            display_name,
            aliases,
            supported_efforts,
            supports_images,
        });
    }
    out
}

// ============================================================================
// Rate-Limit Telemetry Parsing & Strict Error Classification (`S-18` §4.2)
// ============================================================================

fn normalize_resets_at_ms(raw: Option<i64>) -> Option<i64> {
    let ts = raw?;
    if ts <= 0 {
        return None;
    }
    if ts < 1_000_000_000_000 {
        ts.checked_mul(1000)
    } else {
        Some(ts)
    }
}

fn quota_health_from_pct(usage_pct: f32) -> QuotaHealth {
    if usage_pct >= 100.0 {
        QuotaHealth::Exhausted
    } else if usage_pct >= 80.0 {
        QuotaHealth::Warning
    } else {
        QuotaHealth::Healthy
    }
}

fn parse_rate_limit_snapshot(
    snapshot: &RateLimitSnapshotWire,
    channel_id: &str,
) -> Option<QuotaSample> {
    let mut best_pct: Option<f64> = None;
    let mut best_reset: Option<i64> = None;

    for win in [snapshot.primary.as_ref(), snapshot.secondary.as_ref()]
        .into_iter()
        .flatten()
    {
        if win.used_percent.is_finite() {
            let clamped = win.used_percent.clamp(0.0, 100.0);
            if best_pct.is_none_or(|cur| clamped >= cur) {
                best_pct = Some(clamped);
                best_reset = normalize_resets_at_ms(win.resets_at).or(best_reset);
            }
        }
    }

    let forced_exhausted = snapshot.spend_control_reached == Some(true)
        || snapshot.rate_limit_reached_type.is_some();

    if best_pct.is_none() && !forced_exhausted {
        return None;
    }

    let usage_pct = if forced_exhausted {
        100.0f32
    } else {
        best_pct.unwrap_or(0.0).clamp(0.0, 100.0) as f32
    };
    let health = quota_health_from_pct(usage_pct);
    Some(QuotaSample {
        harness: HarnessKind::Codex,
        channel_id: channel_id.to_owned(),
        usage_pct,
        health,
        resets_at_ms: best_reset,
    })
}

fn contains_http_status(haystack: &str, code: &str) -> bool {
    let bytes = haystack.as_bytes();
    let needle = code.as_bytes();
    let mut start = 0;
    while let Some(rel) = haystack[start..].find(code) {
        let idx = start + rel;
        let end = idx + needle.len();
        let before = idx.checked_sub(1).map(|i| bytes[i]);
        let after = bytes.get(end).copied();
        let boundary_before = before
            .is_none_or(|b| !b.is_ascii_alphanumeric() && b != b':' && b != b'.' && b != b'_');
        let boundary_after = after.is_none_or(|b| !b.is_ascii_alphanumeric() && b != b'_');
        if boundary_before && boundary_after {
            let mut ctx_start = idx.saturating_sub(24);
            while ctx_start < idx && !haystack.is_char_boundary(ctx_start) {
                ctx_start += 1;
            }
            let ctx_before = &haystack[ctx_start..idx];
            if ctx_before.contains("http")
                || ctx_before.contains("status")
                || ctx_before.contains("code")
                || ctx_before.contains("error")
                || ctx_before.contains("upstream")
                || ctx_before.contains("proxy")
                || ctx_before.contains("response")
            {
                return true;
            }
        }
        start = end;
    }
    false
}

fn classify_codex_error(
    info: Option<&CodexErrorInfoWire>,
    message: &str,
    additional_details: Option<&str>,
    stderr_tail: &str,
) -> (TurnErrorCategory, ErrorCode, bool) {
    // 1. Strongly-typed `codexErrorInfo` takes highest precedence (`S-18` §一 #3).
    if let Some(err_info) = info {
        match err_info {
            CodexErrorInfoWire::Tag(tag) => {
                let lower = tag.trim().to_ascii_lowercase();
                match lower.as_str() {
                    "usagelimitexceeded" | "ratelimitexceeded" | "sessionbudgetexceeded" => {
                        return (
                            TurnErrorCategory::RateLimitExhausted,
                            ErrorCode::RateLimitExhausted,
                            false,
                        );
                    }
                    "unauthorized" => {
                        return (
                            TurnErrorCategory::AuthExpired,
                            ErrorCode::HarnessAuthExpired,
                            true,
                        );
                    }
                    "contextwindowexceeded" => {
                        return (
                            TurnErrorCategory::ContextWindowExceeded,
                            ErrorCode::TurnExecutionFailed,
                            false,
                        );
                    }
                    "serveroverloaded"
                    | "flexunavailable"
                    | "internalservererror"
                    | "policycapacityunavailable" => {
                        return (
                            TurnErrorCategory::TransientNetwork,
                            ErrorCode::TurnExecutionFailed,
                            true,
                        );
                    }
                    _ => {}
                }
            }
            CodexErrorInfoWire::Structured(structured) => {
                let status = structured
                    .http_connection_failed
                    .as_ref()
                    .or(structured.response_stream_connection_failed.as_ref())
                    .or(structured.response_stream_disconnected.as_ref())
                    .or(structured.response_too_many_failed_attempts.as_ref())
                    .and_then(|p| p.http_status_code);
                if matches!(status, Some(401 | 403)) {
                    return (
                        TurnErrorCategory::AuthExpired,
                        ErrorCode::HarnessAuthExpired,
                        true,
                    );
                }
                if structured.http_connection_failed.is_some()
                    || structured.response_stream_connection_failed.is_some()
                    || structured.response_stream_disconnected.is_some()
                    || structured.response_too_many_failed_attempts.is_some()
                {
                    return (
                        TurnErrorCategory::TransientNetwork,
                        ErrorCode::TurnExecutionFailed,
                        true,
                    );
                }
            }
        }
    }

    // 2. Fallback textual classification (strictly separating transient 5xx/network from quota exhaustion).
    let combined = format!(
        "{} {} {}",
        message,
        additional_details.unwrap_or(""),
        stderr_tail
    )
    .to_ascii_lowercase();

    if combined.contains("unauthorized")
        || contains_http_status(&combined, "401")
        || combined.contains("authentication")
        || combined.contains("login required")
        || combined.contains("not logged in")
        || combined.contains("token expired")
        || combined.contains("codex login")
    {
        return (
            TurnErrorCategory::AuthExpired,
            ErrorCode::HarnessAuthExpired,
            true,
        );
    }

    if combined.contains("context window")
        || combined.contains("context_length_exceeded")
        || combined.contains("maximum context length")
    {
        return (
            TurnErrorCategory::ContextWindowExceeded,
            ErrorCode::TurnExecutionFailed,
            false,
        );
    }

    // Transient proxy / 5xx / connection errors MUST NEVER trigger `RateLimitExhausted`.
    if contains_http_status(&combined, "502")
        || contains_http_status(&combined, "503")
        || contains_http_status(&combined, "504")
        || contains_http_status(&combined, "500")
        || combined.contains("bad gateway")
        || combined.contains("service unavailable")
        || combined.contains("gateway timeout")
        || combined.contains("server overloaded")
        || combined.contains("overloaded")
        || combined.contains("proxy timeout")
        || combined.contains("proxy error")
        || combined.contains("connection reset")
        || combined.contains("connection refused")
        || combined.contains("timed out")
        || combined.contains("etimedout")
        || combined.contains("econnreset")
        || combined.contains("broken pipe")
    {
        return (
            TurnErrorCategory::TransientNetwork,
            ErrorCode::TurnExecutionFailed,
            true,
        );
    }

    if combined.contains("usage limit")
        || combined.contains("rate limit")
        || combined.contains("too many requests")
        || combined.contains("quota exceeded")
        || combined.contains("spend control")
        || contains_http_status(&combined, "429")
    {
        return (
            TurnErrorCategory::RateLimitExhausted,
            ErrorCode::RateLimitExhausted,
            false,
        );
    }

    (
        TurnErrorCategory::ProcessCrashed,
        ErrorCode::TurnExecutionFailed,
        true,
    )
}

// ============================================================================
// Tool Classification & Diff Helpers
// ============================================================================

fn classify_codex_command_category(
    command: &str,
    actions: &[CommandActionWire],
) -> ToolCategory {
    if !actions.is_empty()
        && actions.iter().all(|a| {
            matches!(
                a.kind.as_str(),
                "read" | "listFiles" | "search"
            )
        })
    {
        return ToolCategory::ReadOnly;
    }

    let trimmed = command.trim();
    if trimmed.is_empty()
        || trimmed.contains('>')
        || trimmed.contains('<')
        || trimmed.contains('&')
        || trimmed.contains('\n')
        || trimmed.contains('\r')
        || trimmed.contains("&&")
        || trimmed.contains("||")
        || trimmed.contains(';')
        || trimmed.contains("$(")
        || trimmed.contains('`')
        || trimmed.contains('|')
    {
        return ToolCategory::ShellExec;
    }
    let mut parts = trimmed.split_whitespace();
    let Some(first) = parts.next() else {
        return ToolCategory::ShellExec;
    };
    let bin = Path::new(first)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(first);
    match bin {
        "cat" | "ls" | "rg" | "grep" | "head" | "tail" | "wc" | "pwd" | "which" | "tree" => {
            ToolCategory::ReadOnly
        }
        "git" => match parts.next() {
            Some("status" | "diff" | "log" | "show" | "rev-parse") => ToolCategory::ReadOnly,
            _ => ToolCategory::ShellExec,
        },
        _ => ToolCategory::ShellExec,
    }
}

fn normalize_worktree_rel_path(raw: &str, worktree_root: &Path) -> String {
    let p = Path::new(raw);
    if let Ok(stripped) = p.strip_prefix(worktree_root) {
        return stripped.to_string_lossy().replace('\\', "/");
    }
    if let (Ok(canon_root), Ok(canon_p)) = (worktree_root.canonicalize(), p.canonicalize())
        && let Ok(stripped) = canon_p.strip_prefix(&canon_root)
    {
        return stripped.to_string_lossy().replace('\\', "/");
    }
    raw.trim_start_matches("./").replace('\\', "/")
}

fn count_diff_add_del(diff: &str) -> (u32, u32) {
    let mut adds = 0u32;
    let mut dels = 0u32;
    for line in diff.lines() {
        if line.starts_with("+++") || line.starts_with("---") || line.starts_with("@@") {
            continue;
        }
        if line.starts_with('+') {
            adds = adds.saturating_add(1);
        } else if line.starts_with('-') {
            dels = dels.saturating_add(1);
        }
    }
    (adds, dels)
}

fn format_command_vec(args: &[String]) -> String {
    if args.len() == 3
        && matches!(
            Path::new(&args[0])
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(&args[0]),
            "sh" | "bash" | "zsh"
        )
        && matches!(args[1].as_str(), "-c" | "-lc")
    {
        return args[2].clone();
    }
    args.join(" ")
}

fn sandbox_for_permission(level: PermissionLevel) -> &'static str {
    match level {
        PermissionLevel::ReadOnly => "read-only",
        PermissionLevel::Supervised => "workspace-write",
        PermissionLevel::FullAuto => "danger-full-access",
    }
}

// ============================================================================
// Per-Turn Streaming Runtime State
// ============================================================================

struct ActiveToolTrack {
    started_at: Instant,
    output_bytes: usize,
    truncated: bool,
    command: Option<String>,
    file_changes: Vec<FileUpdateChangeWire>,
}

struct CodexTurnRuntime {
    channel_id: String,
    started_at: Instant,
    thinking_started_at: Option<Instant>,
    thinking_delta_seen: bool,
    thinking_lines: u32,
    message_buf: String,
    message_delta_seen: bool,
    active_tools: HashMap<String, ActiveToolTrack>,
    live_trust_rules: Vec<SessionTrustRule>,
    token_in: u64,
    token_out: u64,
    context_usage_pct: f32,
    quota_exhausted_emitted: bool,
    last_quota_resets_at_ms: Option<i64>,
    last_server_error: Option<(String, Option<CodexErrorInfoWire>, Option<String>)>,
    image_capture_sink: Option<Arc<Mutex<Vec<GeneratedDesignImage>>>>,
}

impl CodexTurnRuntime {
    fn new(
        initial_trust: Vec<SessionTrustRule>,
        channel_id: String,
        image_capture_sink: Option<Arc<Mutex<Vec<GeneratedDesignImage>>>>,
    ) -> Self {
        Self {
            channel_id,
            started_at: Instant::now(),
            thinking_started_at: None,
            thinking_delta_seen: false,
            thinking_lines: 0,
            message_buf: String::new(),
            message_delta_seen: false,
            active_tools: HashMap::new(),
            live_trust_rules: initial_trust,
            token_in: 0,
            token_out: 0,
            context_usage_pct: 0.0,
            quota_exhausted_emitted: false,
            last_quota_resets_at_ms: None,
            last_server_error: None,
            image_capture_sink,
        }
    }
}

fn sniff_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 8 && bytes[..8] == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        return Some("image/png");
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Some("image/jpeg");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    None
}

fn decode_codex_generated_image(
    item: &ThreadItemWire,
    worktree: &Path,
    redactor: &SecretRedactor,
) -> Option<GeneratedDesignImage> {
    let raw_bytes = if let Some(encoded) = item
        .result
        .as_deref()
        .or(item.image_base64.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let b64 = if let Some(idx) = encoded.find(";base64,") {
            &encoded[idx + ";base64,".len()..]
        } else {
            encoded
        };
        let cleaned: String = b64.chars().filter(|c| !c.is_ascii_whitespace()).collect();
        base64::engine::general_purpose::STANDARD
            .decode(cleaned)
            .ok()?
    } else if let Some(raw_path) = item
        .output_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let candidate = Path::new(raw_path);
        let rel = if candidate.is_absolute() {
            candidate.strip_prefix(worktree).ok()?.to_path_buf()
        } else {
            candidate.to_path_buf()
        };
        if rel.components().any(|c| {
            matches!(
                c,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        }) {
            return None;
        }
        let mut cur = worktree.to_path_buf();
        for comp in rel.components() {
            cur.push(comp);
            let meta = std::fs::symlink_metadata(&cur).ok()?;
            if meta.file_type().is_symlink() {
                return None;
            }
        }
        std::fs::read(&cur).ok()?
    } else {
        return None;
    };

    if raw_bytes.is_empty() || raw_bytes.len() > MAX_ASSET_BYTES {
        return None;
    }
    let detected_mime = sniff_image_mime(&raw_bytes)?;
    if let Some(claimed) = item.mime_type.as_deref()
        && !claimed.trim().is_empty()
        && !claimed.eq_ignore_ascii_case(detected_mime)
        && !(claimed.eq_ignore_ascii_case("image/jpg") && detected_mime == "image/jpeg")
    {
        return None;
    }
    let revised_prompt = item
        .revised_prompt
        .as_deref()
        .map(|p| redactor.redact_cow(p.trim()).into_owned())
        .filter(|p| !p.is_empty());
    Some(GeneratedDesignImage {
        bytes: raw_bytes,
        mime: detected_mime.to_owned(),
        revised_prompt,
    })
}

impl CodexAdapter {
    async fn flush_thinking_if_open(&self, sink: &EventSink, rt: &mut CodexTurnRuntime) {
        if let Some(started) = rt.thinking_started_at.take() {
            let duration_ms = started.elapsed().as_millis() as u64;
            let summary_lines = rt.thinking_lines.max(1);
            rt.thinking_lines = 0;
            rt.thinking_delta_seen = false;
            self.emit_redacted(
                sink,
                DomainEvent::ThinkingCompleted {
                    summary_lines,
                    duration_ms,
                },
            )
            .await;
        }
    }

    async fn flush_open_tools_on_exit(&self, sink: &EventSink, rt: &mut CodexTurnRuntime, ok: bool) {
        let open: Vec<(String, ActiveToolTrack)> = rt.active_tools.drain().collect();
        for (call_id, track) in open {
            self.emit_redacted(
                sink,
                DomainEvent::ToolCallCompleted {
                    call_id,
                    ok,
                    duration_ms: track.started_at.elapsed().as_millis() as u64,
                    exit_code: Some(if ok { 0 } else { 1 }),
                    output_truncated: track.truncated,
                },
            )
            .await;
        }
    }

    async fn emit_bounded_tool_delta(
        &self,
        call_id: &str,
        raw_chunk: &str,
        sink: &EventSink,
        rt: &mut CodexTurnRuntime,
    ) {
        let Some(track) = rt.active_tools.get_mut(call_id) else {
            return;
        };
        if track.truncated {
            return;
        }
        let max_bytes = self.config.max_line_bytes;
        let remaining = max_bytes.saturating_sub(track.output_bytes);
        if raw_chunk.len() <= remaining {
            track.output_bytes += raw_chunk.len();
            self.emit_redacted(
                sink,
                DomainEvent::ToolCallOutputDelta {
                    call_id: call_id.to_owned(),
                    chunk: raw_chunk.to_owned(),
                },
            )
            .await;
        } else {
            track.truncated = true;
            track.output_bytes = max_bytes;
            let mut end = remaining.min(raw_chunk.len());
            while end > 0 && !raw_chunk.is_char_boundary(end) {
                end -= 1;
            }
            let clipped = format!("{}\n{TRUNCATED_OUTPUT_MARKER}", &raw_chunk[..end]);
            self.emit_redacted(
                sink,
                DomainEvent::ToolCallOutputDelta {
                    call_id: call_id.to_owned(),
                    chunk: clipped,
                },
            )
            .await;
        }
    }

    async fn handle_notification(
        &self,
        method: &str,
        params_raw: Option<&RawValue>,
        spec: &TurnSpec,
        active_turn_id: &mut Option<String>,
        sink: &EventSink,
        rt: &mut CodexTurnRuntime,
    ) -> Option<TurnSummaryWire> {
        let raw_str = params_raw.map(RawValue::get).unwrap_or("{}");
        match method {
            "turn/started" => {
                if let Ok(notif) = serde_json::from_str::<TurnNotificationWire>(raw_str)
                    && !notif.turn.id.is_empty()
                {
                    *active_turn_id = Some(notif.turn.id);
                }
                None
            }
            "turn/completed" => {
                if let Ok(notif) = serde_json::from_str::<TurnNotificationWire>(raw_str) {
                    return Some(notif.turn);
                }
                None
            }
            "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => {
                if let Ok(d) = serde_json::from_str::<DeltaNotificationWire>(raw_str) {
                    let text = d.delta.or(d.text).unwrap_or_default();
                    if !text.is_empty() {
                        if rt.thinking_started_at.is_none() {
                            rt.thinking_started_at = Some(Instant::now());
                        }
                        rt.thinking_delta_seen = true;
                        rt.thinking_lines = rt
                            .thinking_lines
                            .saturating_add(text.matches('\n').count() as u32);
                        self.emit_redacted(sink, DomainEvent::ThinkingDelta { text })
                            .await;
                    }
                }
                None
            }
            "item/agentMessage/delta" => {
                self.flush_thinking_if_open(sink, rt).await;
                if let Ok(d) = serde_json::from_str::<DeltaNotificationWire>(raw_str) {
                    let text = d.delta.or(d.text).unwrap_or_default();
                    if !text.is_empty() {
                        rt.message_delta_seen = true;
                        rt.message_buf.push_str(&text);
                        self.emit_redacted(sink, DomainEvent::MessageDelta { text })
                            .await;
                    }
                }
                None
            }
            "item/started" => {
                if let Ok(notif) = serde_json::from_str::<ItemNotificationWire>(raw_str) {
                    self.handle_item_started(notif.item, spec, sink, rt).await;
                }
                None
            }
            "item/commandExecution/outputDelta" | "item/fileChange/outputDelta" => {
                if let Ok(d) = serde_json::from_str::<DeltaNotificationWire>(raw_str)
                    && let Some(call_id) = d.item_id
                {
                    let chunk = d.delta.or(d.text).unwrap_or_default();
                    if !chunk.is_empty() {
                        self.emit_bounded_tool_delta(&call_id, &chunk, sink, rt)
                            .await;
                    }
                }
                None
            }
            "item/completed" => {
                if let Ok(notif) = serde_json::from_str::<ItemNotificationWire>(raw_str) {
                    self.handle_item_completed(notif.item, spec, sink, rt).await;
                }
                None
            }
            "thread/tokenUsage/updated" => {
                if let Ok(notif) = serde_json::from_str::<ThreadTokenUsageUpdatedWire>(raw_str) {
                    let total = &notif.token_usage.total;
                    let last = &notif.token_usage.last;
                    rt.token_in = total.input_tokens.max(last.input_tokens);
                    rt.token_out = total.output_tokens.max(last.output_tokens);
                    let window = notif
                        .token_usage
                        .model_context_window
                        .map(|w| w as f64)
                        .filter(|w| *w > 0.0)
                        .unwrap_or(DEFAULT_CODEX_CONTEXT_WINDOW);
                    let used = total
                        .total_tokens
                        .max(rt.token_in.saturating_add(rt.token_out)) as f64;
                    rt.context_usage_pct = ((used / window) * 100.0).clamp(0.0, 100.0) as f32;
                }
                None
            }
            "account/rateLimits/updated" => {
                if let Ok(notif) = serde_json::from_str::<AccountRateLimitsUpdatedWire>(raw_str)
                    && let Some(sample) =
                        parse_rate_limit_snapshot(&notif.rate_limits, &rt.channel_id)
                {
                    if sample.health == QuotaHealth::Exhausted {
                        rt.quota_exhausted_emitted = true;
                    }
                    if sample.resets_at_ms.is_some() {
                        rt.last_quota_resets_at_ms = sample.resets_at_ms;
                    }
                    self.record_quota_sample(sample.clone());
                    self.emit_redacted(
                        sink,
                        DomainEvent::QuotaUpdated {
                            harness: sample.harness,
                            channel_id: sample.channel_id,
                            usage_pct: sample.usage_pct,
                            health: sample.health,
                            resets_at_ms: sample.resets_at_ms,
                        },
                    )
                    .await;
                }
                None
            }
            "error" => {
                if let Ok(notif) = serde_json::from_str::<ServerErrorNotificationWire>(raw_str)
                    && notif.will_retry != Some(true)
                {
                    if let Some(err) = notif.error {
                        rt.last_server_error = Some((
                            err.message,
                            err.codex_error_info,
                            err.additional_details,
                        ));
                    } else if let Some(msg) = notif.message {
                        rt.last_server_error = Some((msg, None, None));
                    }
                }
                None
            }
            _ => None,
        }
    }

    async fn handle_item_started(
        &self,
        item: ThreadItemWire,
        spec: &TurnSpec,
        sink: &EventSink,
        rt: &mut CodexTurnRuntime,
    ) {
        match item.kind.as_str() {
            "reasoning" => {
                if rt.thinking_started_at.is_none() {
                    rt.thinking_started_at = Some(Instant::now());
                }
            }
            "commandExecution" => {
                self.flush_thinking_if_open(sink, rt).await;
                let cmd = item.command.unwrap_or_default();
                let category = classify_codex_command_category(&cmd, &item.command_actions);
                let title = if category == ToolCategory::ReadOnly {
                    "Read".to_owned()
                } else {
                    "Shell".to_owned()
                };
                rt.active_tools.insert(
                    item.id.clone(),
                    ActiveToolTrack {
                        started_at: Instant::now(),
                        output_bytes: 0,
                        truncated: false,
                        command: (!cmd.trim().is_empty()).then(|| cmd.clone()),
                        file_changes: Vec::new(),
                    },
                );
                self.emit_redacted(
                    sink,
                    DomainEvent::ToolCallStarted {
                        call_id: item.id,
                        category,
                        title,
                        summary: cmd,
                    },
                )
                .await;
            }
            "fileChange" => {
                self.flush_thinking_if_open(sink, rt).await;
                let summary = if let Some(first) = item.changes.first() {
                    normalize_worktree_rel_path(&first.path, &spec.worktree_path)
                } else {
                    "文件补丁修改".to_owned()
                };
                rt.active_tools.insert(
                    item.id.clone(),
                    ActiveToolTrack {
                        started_at: Instant::now(),
                        output_bytes: 0,
                        truncated: false,
                        command: None,
                        file_changes: item.changes,
                    },
                );
                self.emit_redacted(
                    sink,
                    DomainEvent::ToolCallStarted {
                        call_id: item.id,
                        category: ToolCategory::FileEdit,
                        title: "Edit".to_owned(),
                        summary,
                    },
                )
                .await;
            }
            "mcpToolCall" | "dynamicToolCall" => {
                self.flush_thinking_if_open(sink, rt).await;
                let category = if item.read_only_hint == Some(true) {
                    ToolCategory::ReadOnly
                } else {
                    ToolCategory::McpCall
                };
                let title = item
                    .tool
                    .clone()
                    .unwrap_or_else(|| "MCP Tool".to_owned());
                let summary = match (&item.server, &item.tool) {
                    (Some(s), Some(t)) => format!("{s}/{t}"),
                    (_, Some(t)) => t.clone(),
                    _ => "tool".to_owned(),
                };
                rt.active_tools.insert(
                    item.id.clone(),
                    ActiveToolTrack {
                        started_at: Instant::now(),
                        output_bytes: 0,
                        truncated: false,
                        command: None,
                        file_changes: Vec::new(),
                    },
                );
                self.emit_redacted(
                    sink,
                    DomainEvent::ToolCallStarted {
                        call_id: item.id,
                        category,
                        title,
                        summary,
                    },
                )
                .await;
            }
            "webSearch" => {
                self.flush_thinking_if_open(sink, rt).await;
                rt.active_tools.insert(
                    item.id.clone(),
                    ActiveToolTrack {
                        started_at: Instant::now(),
                        output_bytes: 0,
                        truncated: false,
                        command: None,
                        file_changes: Vec::new(),
                    },
                );
                self.emit_redacted(
                    sink,
                    DomainEvent::ToolCallStarted {
                        call_id: item.id,
                        category: ToolCategory::ReadOnly,
                        title: "WebSearch".to_owned(),
                        summary: item.query.unwrap_or_default(),
                    },
                )
                .await;
            }
            "imageGeneration" | "image_generation" => {
                self.flush_thinking_if_open(sink, rt).await;
                rt.active_tools.insert(
                    item.id.clone(),
                    ActiveToolTrack {
                        started_at: Instant::now(),
                        output_bytes: 0,
                        truncated: false,
                        command: None,
                        file_changes: Vec::new(),
                    },
                );
                self.emit_redacted(
                    sink,
                    DomainEvent::ToolCallStarted {
                        call_id: item.id,
                        category: ToolCategory::McpCall,
                        title: "ImageGeneration".to_owned(),
                        summary: item
                            .revised_prompt
                            .unwrap_or_else(|| "Codex 订阅零 Key 设计稿生成".to_owned()),
                    },
                )
                .await;
            }
            _ => {}
        }
    }

    async fn handle_item_completed(
        &self,
        item: ThreadItemWire,
        spec: &TurnSpec,
        sink: &EventSink,
        rt: &mut CodexTurnRuntime,
    ) {
        match item.kind.as_str() {
            "reasoning" => {
                if !rt.thinking_delta_seen
                    && (!item.summary.is_empty() || !item.content.is_empty())
                {
                    let combined = if !item.summary.is_empty() {
                        item.summary.join("\n")
                    } else {
                        item.content.join("\n")
                    };
                    if !combined.trim().is_empty() {
                        if rt.thinking_started_at.is_none() {
                            rt.thinking_started_at = Some(Instant::now());
                        }
                        rt.thinking_delta_seen = true;
                        rt.thinking_lines = combined.lines().count().max(1) as u32;
                        self.emit_redacted(sink, DomainEvent::ThinkingDelta { text: combined })
                            .await;
                    }
                }
                self.flush_thinking_if_open(sink, rt).await;
            }
            "agentMessage" => {
                self.flush_thinking_if_open(sink, rt).await;
                let final_text = item
                    .text
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| std::mem::take(&mut rt.message_buf));
                if !final_text.is_empty() {
                    if !rt.message_delta_seen {
                        self.emit_redacted(
                            sink,
                            DomainEvent::MessageDelta {
                                text: final_text.clone(),
                            },
                        )
                        .await;
                    }
                    let elapsed_secs = rt.started_at.elapsed().as_secs_f32().max(0.05);
                    let approx_tokens = (final_text.chars().count() as f32 / 4.0).max(1.0);
                    self.emit_redacted(
                        sink,
                        DomainEvent::MessageCompleted {
                            full_text: final_text,
                            tps: (approx_tokens / elapsed_secs).min(999.0),
                        },
                    )
                    .await;
                }
                rt.message_buf.clear();
                rt.message_delta_seen = false;
            }
            "commandExecution" | "fileChange" | "mcpToolCall" | "dynamicToolCall" | "webSearch" => {
                let track = rt.active_tools.remove(&item.id);
                let ok = match item.status.as_deref() {
                    Some("completed" | "success" | "succeeded" | "applied" | "ok") => true,
                    Some("failed" | "declined" | "error" | "cancelled") => false,
                    _ => item
                        .success
                        .unwrap_or_else(|| item.exit_code.unwrap_or(0) == 0),
                };

                // Emit aggregated output if server skipped outputDelta frames
                let mut agg_truncated = false;
                if let Some(ref agg) = item.aggregated_output
                    && !agg.is_empty()
                    && track.as_ref().is_none_or(|t| t.output_bytes == 0)
                {
                    let chunk = if agg.len() > self.config.max_line_bytes {
                        agg_truncated = true;
                        let mut end = self.config.max_line_bytes.min(agg.len());
                        while end > 0 && !agg.is_char_boundary(end) {
                            end -= 1;
                        }
                        format!("{}\n{TRUNCATED_OUTPUT_MARKER}", &agg[..end])
                    } else {
                        agg.clone()
                    };
                    self.emit_redacted(
                        sink,
                        DomainEvent::ToolCallOutputDelta {
                            call_id: item.id.clone(),
                            chunk,
                        },
                    )
                    .await;
                }

                // Emit `FileEdited` for every completed `fileChange` path
                if item.kind == "fileChange" && ok {
                    let changes = if !item.changes.is_empty() {
                        item.changes
                    } else {
                        track.as_ref().map(|t| t.file_changes.clone()).unwrap_or_default()
                    };
                    for ch in changes {
                        if !ch.path.trim().is_empty() {
                            let rel_path =
                                normalize_worktree_rel_path(&ch.path, &spec.worktree_path);
                            let (additions, deletions) = count_diff_add_del(&ch.diff);
                            self.emit_redacted(
                                sink,
                                DomainEvent::FileEdited {
                                    rel_path,
                                    additions,
                                    deletions,
                                },
                            )
                            .await;
                        }
                    }
                }

                let (duration_ms, truncated) = match track {
                    Some(t) => (
                        item.duration_ms
                            .unwrap_or_else(|| t.started_at.elapsed().as_millis() as u64),
                        t.truncated || agg_truncated,
                    ),
                    None => (item.duration_ms.unwrap_or(0), agg_truncated),
                };

                self.emit_redacted(
                    sink,
                    DomainEvent::ToolCallCompleted {
                        call_id: item.id,
                        ok,
                        duration_ms,
                        exit_code: item.exit_code.or(Some(if ok { 0 } else { 1 })),
                        output_truncated: truncated,
                    },
                )
                .await;
            }
            "imageGeneration" | "image_generation" => {
                let track = rt.active_tools.remove(&item.id);
                let captured =
                    decode_codex_generated_image(&item, &spec.worktree_path, &self.redactor);
                let ok = captured.is_some()
                    && !matches!(
                        item.status.as_deref(),
                        Some("failed" | "declined" | "error" | "cancelled")
                    );
                if ok
                    && let Some(img) = captured
                    && let Some(ref cap_sink) = rt.image_capture_sink
                    && let Ok(mut guard) = cap_sink.lock()
                {
                    guard.push(img);
                }
                let duration_ms = track
                    .as_ref()
                    .map(|t| t.started_at.elapsed().as_millis() as u64)
                    .or(item.duration_ms)
                    .unwrap_or(0);
                self.emit_redacted(
                    sink,
                    DomainEvent::ToolCallCompleted {
                        call_id: item.id,
                        ok,
                        duration_ms,
                        exit_code: Some(if ok { 0 } else { 1 }),
                        output_truncated: false,
                    },
                )
                .await;
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn handle_server_request(
        &self,
        req_id: Box<RawValue>,
        method: &str,
        params_raw: Option<&RawValue>,
        thread_id: &str,
        spec: &TurnSpec,
        proc: &mut LiveCodexProcess,
        sink: &EventSink,
        cancel: &AdapterCancelToken,
        rt: &mut CodexTurnRuntime,
    ) -> Result<Option<TurnOutcome>, String> {
        let raw_str = params_raw.map(RawValue::get).unwrap_or("{}");
        let is_legacy = matches!(method, "execCommandApproval" | "applyPatchApproval");
        let is_command = matches!(
            method,
            "item/commandExecution/requestApproval" | "execCommandApproval"
        );
        let is_file_change = matches!(
            method,
            "item/fileChange/requestApproval" | "applyPatchApproval"
        );

        if !is_command && !is_file_change {
            // Unknown server request: reply empty decline/cancel safely without hanging.
            let resp = JsonRpcResponse {
                jsonrpc: "2.0",
                id: req_id,
                result: V2ApprovalResponse { decision: "decline" },
            };
            let _ = proc.send_json(&resp).await;
            return Ok(None);
        }

        let (call_id, cmd_opt, cwd_path, file_paths, reason_opt) = if method
            == "item/commandExecution/requestApproval"
        {
            let p: CommandExecutionApprovalParamsWire =
                serde_json::from_str(raw_str).unwrap_or(CommandExecutionApprovalParamsWire {
                    item_id: "codex-cmd".to_owned(),
                    command: None,
                    cwd: None,
                    reason: None,
                });
            let cmd = p
                .command
                .filter(|s| !s.trim().is_empty())
                .or_else(|| {
                    rt.active_tools
                        .get(&p.item_id)
                        .and_then(|t| t.command.clone())
                });
            let cwd = p
                .cwd
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| spec.worktree_path.clone());
            (p.item_id, cmd, cwd, Vec::new(), p.reason)
        } else if method == "execCommandApproval" {
            let p: LegacyExecCommandApprovalParamsWire =
                serde_json::from_str(raw_str).unwrap_or(LegacyExecCommandApprovalParamsWire {
                    call_id: "codex-cmd".to_owned(),
                    command: Vec::new(),
                    cwd: None,
                    reason: None,
                });
            let cmd = format_command_vec(&p.command);
            let cwd = p
                .cwd
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| spec.worktree_path.clone());
            (p.call_id, Some(cmd), cwd, Vec::new(), p.reason)
        } else if method == "item/fileChange/requestApproval" {
            let p: FileChangeApprovalParamsWire =
                serde_json::from_str(raw_str).unwrap_or(FileChangeApprovalParamsWire {
                    item_id: "codex-patch".to_owned(),
                    reason: None,
                    grant_root: None,
                });
            let mut paths: Vec<String> = rt
                .active_tools
                .get(&p.item_id)
                .map(|t| t.file_changes.iter().map(|c| c.path.clone()).collect())
                .unwrap_or_default();
            if paths.is_empty()
                && let Some(root) = p.grant_root
            {
                paths.push(root);
            }
            (p.item_id, None, spec.worktree_path.clone(), paths, p.reason)
        } else {
            let p: LegacyApplyPatchApprovalParamsWire =
                serde_json::from_str(raw_str).unwrap_or(LegacyApplyPatchApprovalParamsWire {
                    call_id: "codex-patch".to_owned(),
                    file_changes: None,
                    reason: None,
                    grant_root: None,
                });
            let mut paths: Vec<String> = p
                .file_changes
                .map(|m| m.into_keys().collect())
                .unwrap_or_default();
            if paths.is_empty()
                && let Some(root) = p.grant_root
            {
                paths.push(root);
            }
            (p.call_id, None, spec.worktree_path.clone(), paths, p.reason)
        };

        // 1. LAYER 0 CONSTITUTIONAL SAFETY GUARD — UNBYPASSABLE EVEN IN `PermissionLevel::FullAuto` (`CS-10`)
        if let Some(ref cmd_text) = cmd_opt
            && let SafetyVerdict::Block {
                decoded_preview,
                reason_code,
                ..
            } = self.config.safety_guard.evaluate(cmd_text)
        {
            self.send_approval_reply(
                proc,
                req_id,
                is_legacy,
                false,
                false,
                Some("blocked by host safety guard"),
            )
            .await?;
            // Give the child process a brief grace window to observe the decline frame before `shutdown()`.
            tokio::time::sleep(Duration::from_millis(30)).await;
            rt.active_tools.remove(&call_id);
            self.emit_redacted(
                sink,
                DomainEvent::ToolCallCompleted {
                    call_id,
                    ok: false,
                    duration_ms: 0,
                    exit_code: Some(126),
                    output_truncated: false,
                },
            )
            .await;
            let mut err = AppError::from_code(
                reason_code,
                Some(spec.host_id.clone()),
                Some(HarnessKind::Codex),
            )
            .with_summary(format!(
                "系统安全护栏已硬拦截高危系统命令（即使在 full_auto 模式下亦不可执行）：{decoded_preview}"
            ));
            redact_app_error(&mut err, &self.redactor);
            return Ok(Some(TurnOutcome::Failed {
                category: TurnErrorCategory::GuardBlocked,
                error: err,
                retryable: false,
                external_thread_id: Some(thread_id.to_owned()),
            }));
        }

        // 2. LAYER 1 & LAYER 2 PERMISSION ADJUDICATION
        let allow;
        let mut allow_session = false;
        let mut reject_reason: Option<String> = None;

        match spec.permission_level {
            PermissionLevel::ReadOnly => {
                if let Some(ref cmd_text) = cmd_opt {
                    allow = classify_codex_command_category(cmd_text, &[]) == ToolCategory::ReadOnly;
                } else {
                    allow = false;
                }
                if !allow {
                    reject_reason = Some("read-only mode forbids mutating actions".to_owned());
                }
            }
            PermissionLevel::FullAuto => {
                // Fail-closed: never auto-approve a command approval that omitted its command payload
                // (cannot verify Layer-0 CommandSafetyGuard without a command string).
                if is_command && cmd_opt.as_deref().is_none_or(|s| s.trim().is_empty()) {
                    allow = false;
                    reject_reason = Some("missing command payload for safety guard inspection".to_owned());
                } else {
                    // Layer-0 already passed above; FullAuto auto-approves without prompting user.
                    allow = true;
                }
            }
            PermissionLevel::Supervised => {
                let needs_approval: Option<(RiskLevel, Option<String>)> = if is_command {
                    match cmd_opt.as_deref().filter(|s| !s.trim().is_empty()) {
                        None => Some((RiskLevel::High, None)),
                        Some(cmd_text) => {
                            if classify_codex_command_category(cmd_text, &[]) == ToolCategory::ReadOnly {
                                // Still check cwd & sensitive paths via Layer-1 AST evaluator!
                                let verdict = SafeCommandAstEvaluator::evaluate_shell_command(
                                    cmd_text,
                                    &spec.worktree_path,
                                    &cwd_path,
                                    &spec.project_safe_commands,
                                    &rt.live_trust_rules,
                                );
                                // Read-only commands inside worktree with no dangerous syntax auto-allow.
                                if verdict.auto_allow
                                    || (verdict.risk != RiskLevel::High
                                        && verdict.risk != RiskLevel::Critical
                                        && verdict.session_trust_prefix.is_some())
                                {
                                    None
                                } else {
                                    Some((verdict.risk, verdict.session_trust_prefix))
                                }
                            } else {
                                let verdict = SafeCommandAstEvaluator::evaluate_shell_command(
                                    cmd_text,
                                    &spec.worktree_path,
                                    &cwd_path,
                                    &spec.project_safe_commands,
                                    &rt.live_trust_rules,
                                );
                                if verdict.auto_allow {
                                    None
                                } else {
                                    Some((verdict.risk, verdict.session_trust_prefix))
                                }
                            }
                        }
                    }
                } else if file_paths.is_empty() {
                    Some((RiskLevel::Medium, None))
                } else {
                    let mut all_auto = true;
                    let mut worst_risk = RiskLevel::Medium;
                    let mut trust_prefix: Option<String> = None;
                    let mut trust_forbidden = false;
                    for path in &file_paths {
                        let verdict = SafeCommandAstEvaluator::evaluate_file_edit_trust(
                            path,
                            &spec.worktree_path,
                            &rt.live_trust_rules,
                        );
                        if !verdict.auto_allow {
                            all_auto = false;
                            if verdict.risk == RiskLevel::Critical
                                || (verdict.risk == RiskLevel::High
                                    && worst_risk != RiskLevel::Critical)
                            {
                                worst_risk = verdict.risk;
                            }
                            if verdict.session_trust_prefix.is_none() {
                                trust_forbidden = true;
                            } else if trust_prefix.is_none() {
                                trust_prefix = verdict.session_trust_prefix;
                            }
                        }
                    }
                    if all_auto {
                        None
                    } else {
                        Some((
                            worst_risk,
                            if trust_forbidden { None } else { trust_prefix },
                        ))
                    }
                };

                if let Some((risk, session_trust_prefix)) = needs_approval {
                    if let Some(ref handler) = spec.approval_handler {
                        let tool_name = if is_command { "Shell" } else { "FileEdit" };
                        let cwd_str = cwd_path.to_string_lossy();
                        let input_summary = ApprovalInputSummary {
                            tool: tool_name,
                            command: cmd_opt.as_deref(),
                            cwd: is_command.then_some(cwd_str.as_ref()),
                            paths: file_paths.iter().map(String::as_str).collect(),
                            reason: reason_opt.as_deref(),
                        };
                        let raw_json = serde_json::to_string(&input_summary)
                            .unwrap_or_else(|_| "{}".to_owned());
                        let redacted_input = self.redactor.redact_cow(&raw_json).into_owned();
                        let redacted_trust_prefix = session_trust_prefix
                            .map(|p| self.redactor.redact_cow(&p).into_owned());

                        let outcome = tokio::select! {
                            biased;
                            _ = cancel.cancelled() => {
                                return Ok(Some(TurnOutcome::Interrupted {
                                    duration_ms: rt.started_at.elapsed().as_millis() as u64,
                                }));
                            }
                            outcome = handler.request_approval(PendingToolApprovalRequest {
                                task_id: spec.task_id.clone(),
                                session_id: spec.session_id.clone(),
                                risk,
                                tool_name: tool_name.to_owned(),
                                input_json: redacted_input,
                                supports_updated_input: false,
                                session_trust_prefix: redacted_trust_prefix,
                                external_thread_id: Some(thread_id.to_owned()),
                            }) => outcome,
                        };
                        match outcome {
                            ApprovalWaitOutcome::Approved {
                                added_trust_rule, ..
                            } => {
                                allow = true;
                                if let Some(rule) = added_trust_rule {
                                    allow_session = true;
                                    rt.live_trust_rules.push(rule);
                                }
                            }
                            ApprovalWaitOutcome::Rejected { reason } => {
                                allow = false;
                                reject_reason = Some(reason);
                            }
                            ApprovalWaitOutcome::Hibernated { approval_id } => {
                                return Ok(Some(TurnOutcome::Hibernated {
                                    approval_id,
                                    external_thread_id: Some(thread_id.to_owned()),
                                    duration_ms: rt.started_at.elapsed().as_millis() as u64,
                                }));
                            }
                        }
                    } else {
                        allow = false;
                        reject_reason = Some("approval handler unavailable".to_owned());
                    }
                } else {
                    allow = true;
                }
            }
        }

        self.send_approval_reply(
            proc,
            req_id,
            is_legacy,
            allow,
            allow_session,
            reject_reason.as_deref(),
        )
        .await?;
        Ok(None)
    }

    async fn send_approval_reply(
        &self,
        proc: &mut LiveCodexProcess,
        req_id: Box<RawValue>,
        is_legacy: bool,
        allow: bool,
        allow_session: bool,
        reject_reason: Option<&str>,
    ) -> Result<(), String> {
        if is_legacy {
            if allow {
                let decision = if allow_session {
                    "approved_for_session"
                } else {
                    "approved"
                };
                proc.send_json(&JsonRpcResponse {
                    jsonrpc: "2.0",
                    id: req_id,
                    result: LegacyApprovalAllowResponse { decision },
                })
                .await
            } else {
                proc.send_json(&JsonRpcResponse {
                    jsonrpc: "2.0",
                    id: req_id,
                    result: LegacyApprovalDenyResponse {
                        decision: LegacyDenyDecision {
                            denied: LegacyDenyPayload {
                                rejection: reject_reason
                                    .unwrap_or("declined by user")
                                    .to_owned(),
                            },
                        },
                    },
                })
                .await
            }
        } else {
            let decision = if allow {
                if allow_session {
                    "acceptForSession"
                } else {
                    "accept"
                }
            } else {
                "decline"
            };
            proc.send_json(&JsonRpcResponse {
                jsonrpc: "2.0",
                id: req_id,
                result: V2ApprovalResponse { decision },
            })
            .await
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn dispatch_live_steer(
        &self,
        proc: &mut LiveCodexProcess,
        thread_id: &str,
        turn_id: &str,
        spec: &TurnSpec,
        sig: MidTurnSteerSignal,
        sink: &EventSink,
        rt: &mut CodexTurnRuntime,
    ) {
        let clean_text = self.redactor.redact_cow(&sig.text).into_owned();
        if clean_text.trim().is_empty() {
            return;
        }
        match proc
            .send_request(
                "turn/steer",
                TurnSteerParams {
                    thread_id,
                    expected_turn_id: turn_id,
                    input: vec![CodexUserInput::Text {
                        text: clean_text.clone(),
                        text_elements: Vec::new(),
                    }],
                },
            )
            .await
        {
            Ok(_) => {
                self.emit_redacted(
                    sink,
                    DomainEvent::TurnSteered {
                        turn_seq: spec.turn_seq,
                        mode: SteerMode::NativeLive,
                        text: clean_text,
                        waiting_tool_call_id: None,
                    },
                )
                .await;
            }
            Err(err_msg) => {
                rt.last_server_error = Some((
                    format!("turn/steer write failed: {}", self.redactor.redact(&err_msg)),
                    None,
                    None,
                ));
            }
        }
    }

    async fn send_best_effort_interrupt(
        proc: &mut LiveCodexProcess,
        thread_id: &str,
        turn_id: Option<&str>,
    ) {
        if let Some(tid) = turn_id {
            let _ = proc
                .send_request(
                    "turn/interrupt",
                    TurnInterruptParams {
                        thread_id,
                        turn_id: tid,
                    },
                )
                .await;
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }
}

// ============================================================================
// `HarnessAdapter` Trait Implementation (`S-18`)
// ============================================================================

impl HarnessAdapter for CodexAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Codex
    }

    async fn probe_capabilities(&self) -> Result<HarnessCapabilities, AdapterError> {
        let Some(binary) = self.resolve_binary() else {
            return Err(AdapterError::NotInstalled {
                detail: "宿主机未检测到已安装的 Codex CLI，请先前往环境体检查看安装与登录命令"
                    .to_owned(),
            });
        };

        let mut cmd = Command::new(&binary);
        cmd.arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("NO_COLOR", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .kill_on_drop(true);
        if let Some(home) = self.config.home_dir.as_deref() {
            cmd.env("HOME", home);
            cmd.env("USERPROFILE", home);
        }
        for (k, v) in &self.config.extra_env {
            cmd.env(k, v);
        }
        let ver_output = tokio::time::timeout(self.config.probe_timeout, cmd.output())
            .await
            .map_err(|_| AdapterError::BootTimeout {
                detail: "执行 codex --version 超时".to_owned(),
            })?
            .map_err(|e| AdapterError::ExecutionFailed {
                detail: self.redactor.redact(&format!("无法运行 codex --version：{e}")),
            })?;
        let raw_ver = format!(
            "{} {}",
            String::from_utf8_lossy(&ver_output.stdout),
            String::from_utf8_lossy(&ver_output.stderr)
        );
        let safe_ver = self.redactor.redact_cow(&raw_ver);
        let cli_version =
            extract_semantic_version(&safe_ver).unwrap_or_else(|| "unknown".to_owned());

        let discovered = probe_codex_models_fast_with_env(
            &binary,
            self.config.home_dir.as_deref(),
            &self.config.extra_env,
            self.config.probe_timeout,
            &self.redactor,
        )
        .await;
        let models_list = if discovered.is_empty() {
            default_codex_fallback_models()
        } else {
            self.record_discovered_models(&discovered);
            discovered
        };

        Ok(HarnessCapabilities {
            harness: HarnessKind::Codex,
            cli_version,
            models: models_list.into_iter().map(|m| m.canonical_id).collect(),
            steer_mode: SteerMode::NativeLive,
            supports_updated_input: false,
        })
    }

    async fn run_turn(
        &self,
        spec: TurnSpec,
        sink: EventSink,
        mut steer_rx: SteerReceiver,
        cancel: AdapterCancelToken,
    ) -> Result<TurnOutcome, AdapterError> {
        let Some(binary) = self.resolve_binary() else {
            return Err(AdapterError::NotInstalled {
                detail: "宿主机未检测到已安装的 Codex CLI，请先前往环境体检查看安装与登录命令"
                    .to_owned(),
            });
        };

        if cancel.is_cancelled() {
            return Ok(TurnOutcome::Interrupted { duration_ms: 0 });
        }

        let turn_channel_id = self.effective_channel_id(&spec.channel_id);
        let turn_env = self.env_for_channel(&turn_channel_id);

        let mut proc = LiveCodexProcess::spawn(
            &binary,
            &spec.worktree_path,
            self.config.home_dir.as_deref(),
            self.config.pids_dir.as_deref(),
            &turn_env,
            self.config.max_line_bytes,
            spec.mcp_stdio.as_ref(),
        )?;

        let image_capture_sink = self
            .image_capture_sinks
            .lock()
            .ok()
            .and_then(|g| g.get(&spec.session_id).cloned());
        let mut rt = CodexTurnRuntime::new(
            spec.session_trust_rules.clone(),
            turn_channel_id,
            image_capture_sink,
        );
        let cwd_str = spec.worktree_path.to_string_lossy().into_owned();
        let sandbox = sandbox_for_permission(spec.permission_level);

        // 1. Handshake (`initialize` -> `initialized`) within `boot_timeout`
        let handshake_res: Result<Result<(), AdapterError>, tokio::time::error::Elapsed> =
            tokio::time::timeout(self.config.boot_timeout, async {
                let init_id = proc
                    .send_request(
                        "initialize",
                        InitializeParams {
                            client_info: ClientInfo {
                                name: "cc-agent-rs",
                                version: env!("CARGO_PKG_VERSION"),
                            },
                            capabilities: EmptyObject {},
                        },
                    )
                    .await
                    .map_err(|detail| AdapterError::ExecutionFailed { detail })?;

                match read_reply_for_id(&mut proc.reader, init_id, Some(&cancel)).await {
                    Ok(RpcReply::Result(_)) => {}
                    Ok(RpcReply::Error(err)) => {
                        let (cat, _, _) = classify_codex_error(None, &err.message, None, "");
                        if cat == TurnErrorCategory::AuthExpired {
                            return Err(AdapterError::AuthExpired {
                                detail: self.redactor.redact(&err.message),
                            });
                        }
                        return Err(AdapterError::ExecutionFailed {
                            detail: self.redactor.redact(&err.message),
                        });
                    }
                    Err(e) if e == "cancelled" => {
                        return Err(AdapterError::Internal {
                            detail: "cancelled".to_owned(),
                        });
                    }
                    Err(detail) => return Err(AdapterError::ExecutionFailed { detail }),
                }

                proc.send_initialized()
                    .await
                    .map_err(|detail| AdapterError::ExecutionFailed { detail })?;
                Ok(())
            })
            .await;

        match handshake_res {
            Err(_) => {
                let _ = proc.shutdown().await;
                let mut app_err = AppError::from_code(
                    ErrorCode::HarnessBootTimeout,
                    Some(spec.host_id.clone()),
                    Some(HarnessKind::Codex),
                );
                redact_app_error(&mut app_err, &self.redactor);
                return Ok(TurnOutcome::Failed {
                    category: TurnErrorCategory::BootTimeout,
                    error: app_err,
                    retryable: true,
                    external_thread_id: spec.external_thread_id.clone(),
                });
            }
            Ok(Err(AdapterError::Internal { ref detail })) if detail == "cancelled" => {
                let _ = proc.shutdown().await;
                return Ok(TurnOutcome::Interrupted {
                    duration_ms: rt.started_at.elapsed().as_millis() as u64,
                });
            }
            Ok(Err(err)) => {
                let (_, stderr_tail) = proc.shutdown().await;
                if matches!(err, AdapterError::AuthExpired { .. }) {
                    let mut app_err = AppError::from_code(
                        ErrorCode::HarnessAuthExpired,
                        Some(spec.host_id.clone()),
                        Some(HarnessKind::Codex),
                    );
                    redact_app_error(&mut app_err, &self.redactor);
                    return Ok(TurnOutcome::Failed {
                        category: TurnErrorCategory::AuthExpired,
                        error: app_err,
                        retryable: true,
                        external_thread_id: spec.external_thread_id.clone(),
                    });
                }
                let (cat, code, retryable) =
                    classify_codex_error(None, &err.to_string(), None, &stderr_tail);
                if matches!(
                    cat,
                    TurnErrorCategory::AuthExpired
                        | TurnErrorCategory::TransientNetwork
                        | TurnErrorCategory::RateLimitExhausted
                ) {
                    if cat == TurnErrorCategory::RateLimitExhausted {
                        let norm_ch = if spec.channel_id.trim().is_empty() {
                            "default".to_owned()
                        } else {
                            spec.channel_id.trim().to_owned()
                        };
                        self.emit_redacted(
                            &sink,
                            DomainEvent::QuotaUpdated {
                                harness: HarnessKind::Codex,
                                channel_id: norm_ch,
                                usage_pct: 100.0,
                                health: QuotaHealth::Exhausted,
                                resets_at_ms: None,
                            },
                        )
                        .await;
                    }
                    let mut app_err = AppError::from_code(
                        code,
                        Some(spec.host_id.clone()),
                        Some(HarnessKind::Codex),
                    );
                    redact_app_error(&mut app_err, &self.redactor);
                    return Ok(TurnOutcome::Failed {
                        category: cat,
                        error: app_err,
                        retryable,
                        external_thread_id: spec.external_thread_id.clone(),
                    });
                }
                return Err(err);
            }
            Ok(Ok(())) => {}
        }

        // 2. Resolve canonical model ID & clamp `effort` against capability boundaries
        let catalog = self.effective_model_catalog();
        let canonical_model = normalize_codex_model_id(&spec.triple.model_id, &catalog);
        let supported_efforts = supported_efforts_for_model(&canonical_model, &catalog);
        let clamped_effort = clamp_codex_effort(spec.triple.effort, &supported_efforts);
        let effort_wire = effort_to_codex_wire(clamped_effort);

        // 3. `thread/resume` or `thread/start` (ALWAYS `approvalPolicy: "on-request"` so Layer-0 inspects FullAuto!)
        let thread_req_id = if let Some(ref existing_tid) = spec.external_thread_id {
            proc.send_request(
                "thread/resume",
                ThreadResumeParams {
                    thread_id: existing_tid,
                    model: &canonical_model,
                    cwd: &cwd_str,
                    approval_policy: "on-request",
                    approvals_reviewer: "user",
                    sandbox,
                    exclude_turns: true,
                },
            )
            .await
        } else {
            proc.send_request(
                "thread/start",
                ThreadStartParams {
                    model: &canonical_model,
                    cwd: &cwd_str,
                    approval_policy: "on-request",
                    approvals_reviewer: "user",
                    sandbox,
                },
            )
            .await
        };

        let thread_req_id = match thread_req_id {
            Ok(id) => id,
            Err(detail) => {
                let _ = proc.shutdown().await;
                return Err(AdapterError::ExecutionFailed { detail });
            }
        };

        let thread_reply = tokio::time::timeout(
            self.config.boot_timeout,
            read_reply_for_id(&mut proc.reader, thread_req_id, Some(&cancel)),
        )
        .await;

        let thread_id = match thread_reply {
            Err(_) => {
                let _ = proc.shutdown().await;
                let mut app_err = AppError::from_code(
                    ErrorCode::HarnessBootTimeout,
                    Some(spec.host_id.clone()),
                    Some(HarnessKind::Codex),
                );
                redact_app_error(&mut app_err, &self.redactor);
                return Ok(TurnOutcome::Failed {
                    category: TurnErrorCategory::BootTimeout,
                    error: app_err,
                    retryable: true,
                    external_thread_id: spec.external_thread_id.clone(),
                });
            }
            Ok(Err(e)) if e == "cancelled" => {
                let _ = proc.shutdown().await;
                return Ok(TurnOutcome::Interrupted {
                    duration_ms: rt.started_at.elapsed().as_millis() as u64,
                });
            }
            Ok(Err(detail)) => {
                let (_, stderr_tail) = proc.shutdown().await;
                let (cat, code, retryable) = classify_codex_error(None, &detail, None, &stderr_tail);
                if cat == TurnErrorCategory::RateLimitExhausted && !rt.quota_exhausted_emitted {
                    let sample = QuotaSample {
                        harness: HarnessKind::Codex,
                        channel_id: rt.channel_id.clone(),
                        usage_pct: 100.0,
                        health: QuotaHealth::Exhausted,
                        resets_at_ms: rt.last_quota_resets_at_ms,
                    };
                    self.record_quota_sample(sample.clone());
                    self.emit_redacted(
                        &sink,
                        DomainEvent::QuotaUpdated {
                            harness: sample.harness,
                            channel_id: sample.channel_id,
                            usage_pct: sample.usage_pct,
                            health: sample.health,
                            resets_at_ms: sample.resets_at_ms,
                        },
                    )
                    .await;
                }
                let mut app_err = AppError::from_code(
                    code,
                    Some(spec.host_id.clone()),
                    Some(HarnessKind::Codex),
                );
                redact_app_error(&mut app_err, &self.redactor);
                return Ok(TurnOutcome::Failed {
                    category: cat,
                    error: app_err,
                    retryable,
                    external_thread_id: spec.external_thread_id.clone(),
                });
            }
            Ok(Ok(RpcReply::Error(err))) => {
                let (_, stderr_tail) = proc.shutdown().await;
                let (cat, code, retryable) = classify_codex_error(
                    None,
                    &err.message,
                    err.data.as_deref().map(RawValue::get),
                    &stderr_tail,
                );
                if cat == TurnErrorCategory::RateLimitExhausted && !rt.quota_exhausted_emitted {
                    let sample = QuotaSample {
                        harness: HarnessKind::Codex,
                        channel_id: rt.channel_id.clone(),
                        usage_pct: 100.0,
                        health: QuotaHealth::Exhausted,
                        resets_at_ms: rt.last_quota_resets_at_ms,
                    };
                    self.record_quota_sample(sample.clone());
                    self.emit_redacted(
                        &sink,
                        DomainEvent::QuotaUpdated {
                            harness: sample.harness,
                            channel_id: sample.channel_id,
                            usage_pct: sample.usage_pct,
                            health: sample.health,
                            resets_at_ms: sample.resets_at_ms,
                        },
                    )
                    .await;
                }
                let mut app_err = AppError::from_code(
                    code,
                    Some(spec.host_id.clone()),
                    Some(HarnessKind::Codex),
                );
                if !err.message.trim().is_empty()
                    && !matches!(
                        cat,
                        TurnErrorCategory::AuthExpired | TurnErrorCategory::RateLimitExhausted
                    )
                {
                    app_err = app_err.with_summary(self.redactor.redact(&err.message));
                }
                redact_app_error(&mut app_err, &self.redactor);
                return Ok(TurnOutcome::Failed {
                    category: cat,
                    error: app_err,
                    retryable,
                    external_thread_id: spec.external_thread_id.clone(),
                });
            }
            Ok(Ok(RpcReply::Result(raw))) => serde_json::from_str::<ThreadEnvelopeResult>(raw.get())
                .map(|r| r.thread.id)
                .ok()
                .filter(|id| !id.is_empty())
                .or_else(|| spec.external_thread_id.clone())
                .unwrap_or_else(|| format!("codex-thread-{}", spec.session_id)),
        };

        // 4. Build dual-track multimodal `turn/start` input (`FD-2` §2.3)
        let mut combined_prompt = String::new();
        if let Some(ref ctx) = spec.expanded_context
            && !ctx.trim().is_empty()
        {
            combined_prompt.push_str(ctx);
            combined_prompt.push_str("\n\n");
        }
        combined_prompt.push_str(&spec.prompt);

        let mut inputs = vec![CodexUserInput::Text {
            text: combined_prompt,
            text_elements: Vec::new(),
        }];
        for img in &spec.image_attachments {
            let abs_path = spec.worktree_path.join(&img.rel_path);
            inputs.push(CodexUserInput::LocalImage {
                path: abs_path.to_string_lossy().into_owned(),
            });
        }

        let turn_start_id = match proc
            .send_request(
                "turn/start",
                TurnStartParams {
                    thread_id: &thread_id,
                    input: inputs,
                    cwd: &cwd_str,
                    model: &canonical_model,
                    effort: effort_wire,
                    approval_policy: "on-request",
                    approvals_reviewer: "user",
                },
            )
            .await
        {
            Ok(id) => id,
            Err(detail) => {
                let _ = proc.shutdown().await;
                return Err(AdapterError::ExecutionFailed { detail });
            }
        };

        // 5. Bidirectional NDJSON streaming loop (`NativeLive` steer, reverse approvals, quota telemetry)
        let mut active_turn_id: Option<String> = None;
        let mut pending_steers: VecDeque<MidTurnSteerSignal> = VecDeque::new();
        let mut steer_closed = false;
        let mut terminal_turn: Option<TurnSummaryWire> = None;
        let mut early_outcome: Option<TurnOutcome> = None;
        let mut rpc_start_error: Option<JsonRpcErrorObject> = None;

        loop {
            if let Some(ref tid) = active_turn_id {
                while let Some(sig) = pending_steers.pop_front() {
                    self.dispatch_live_steer(
                        &mut proc, &thread_id, tid, &spec, sig, &sink, &mut rt,
                    )
                    .await;
                }
            }

            tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    Self::send_best_effort_interrupt(&mut proc, &thread_id, active_turn_id.as_deref()).await;
                    early_outcome = Some(TurnOutcome::Interrupted {
                        duration_ms: rt.started_at.elapsed().as_millis() as u64,
                    });
                    break;
                }
                maybe_steer = steer_rx.recv(), if !steer_closed => {
                    match maybe_steer {
                        Some(sig) => {
                            if let Some(ref tid) = active_turn_id {
                                self.dispatch_live_steer(&mut proc, &thread_id, tid, &spec, sig, &sink, &mut rt).await;
                            } else {
                                pending_steers.push_back(sig);
                            }
                        }
                        None => {
                            steer_closed = true;
                        }
                    }
                }
                line_res = proc.reader.next_line() => {
                    match line_res {
                        Ok(None) => break,
                        Ok(Some(BoundedLine::Truncated { prefix, .. })) => {
                            let safe_preview = String::from_utf8_lossy(
                                &prefix[..prefix.len().min(TRUNCATED_LINE_PREVIEW_BYTES)],
                            );
                            if let Some((call_id, track)) = rt.active_tools.iter_mut().next() {
                                track.truncated = true;
                                let cid = call_id.clone();
                                self.emit_redacted(
                                    &sink,
                                    DomainEvent::ToolCallOutputDelta {
                                        call_id: cid,
                                        chunk: format!("{safe_preview}\n{TRUNCATED_OUTPUT_MARKER}"),
                                    },
                                )
                                .await;
                            }
                        }
                        Ok(Some(BoundedLine::Complete(bytes))) => {
                            let line = String::from_utf8_lossy(&bytes);
                            let trimmed = line.trim();
                            if !trimmed.starts_with('{') {
                                continue;
                            }
                            let Ok(msg) = serde_json::from_str::<IncomingRpcMessage>(trimmed) else {
                                continue;
                            };

                            // Case A: Server-initiated RPC request (has both `id` and `method`)
                            if let (Some(req_id), Some(method)) = (msg.id.as_ref(), msg.method.as_deref()) {
                                let req_id_owned = RawValue::from_string(req_id.get().to_owned())
                                    .expect("valid raw json id");
                                match self
                                    .handle_server_request(
                                        req_id_owned,
                                        method,
                                        msg.params.as_deref(),
                                        &thread_id,
                                        &spec,
                                        &mut proc,
                                        &sink,
                                        &cancel,
                                        &mut rt,
                                    )
                                    .await
                                {
                                    Ok(Some(outcome)) => {
                                        if matches!(outcome, TurnOutcome::Interrupted { .. }) {
                                            Self::send_best_effort_interrupt(
                                                &mut proc,
                                                &thread_id,
                                                active_turn_id.as_deref(),
                                            )
                                            .await;
                                        }
                                        early_outcome = Some(outcome);
                                        break;
                                    }
                                    Ok(None) => {}
                                    Err(err_msg) => {
                                        rt.last_server_error = Some((err_msg, None, None));
                                        break;
                                    }
                                }
                                continue;
                            }

                            // Case B: Response to our `turn/start` (or `turn/steer`) request
                            if raw_id_matches_u64(msg.id.as_deref(), turn_start_id) {
                                if let Some(err) = msg.error {
                                    rpc_start_error = Some(err);
                                    break;
                                }
                                if let Some(res) = msg.result
                                    && let Ok(parsed) = serde_json::from_str::<TurnEnvelopeResult>(res.get())
                                    && !parsed.turn.id.is_empty()
                                {
                                    active_turn_id = Some(parsed.turn.id);
                                }
                                continue;
                            }

                            // Case C: Server notification (`method` without `id`)
                            if let Some(method) = msg.method.as_deref()
                                && let Some(completed_turn) = self
                                    .handle_notification(
                                        method,
                                        msg.params.as_deref(),
                                        &spec,
                                        &mut active_turn_id,
                                        &sink,
                                        &mut rt,
                                    )
                                    .await
                            {
                                terminal_turn = Some(completed_turn);
                                break;
                            }
                        }
                        Err(e) => {
                            rt.last_server_error = Some((format!("stdout read error: {e}"), None, None));
                            break;
                        }
                    }
                }
            }
        }

        // Flush any open blocks cleanly before shutting down subprocess
        self.flush_thinking_if_open(&sink, &mut rt).await;
        if let Some(outcome) = early_outcome {
            if !matches!(outcome, TurnOutcome::Hibernated { .. }) {
                self.flush_open_tools_on_exit(&sink, &mut rt, false).await;
            }
            let _ = proc.shutdown().await;
            return Ok(outcome);
        }

        let (exit_code, stderr_tail) = proc.shutdown().await;

        if let Some(err) = rpc_start_error {
            self.flush_open_tools_on_exit(&sink, &mut rt, false).await;
            let (cat, code, retryable) = classify_codex_error(
                None,
                &err.message,
                err.data.as_deref().map(RawValue::get),
                &stderr_tail,
            );
            if cat == TurnErrorCategory::RateLimitExhausted && !rt.quota_exhausted_emitted {
                let sample = QuotaSample {
                    harness: HarnessKind::Codex,
                    channel_id: rt.channel_id.clone(),
                    usage_pct: 100.0,
                    health: QuotaHealth::Exhausted,
                    resets_at_ms: rt.last_quota_resets_at_ms,
                };
                self.record_quota_sample(sample.clone());
                self.emit_redacted(
                    &sink,
                    DomainEvent::QuotaUpdated {
                        harness: sample.harness,
                        channel_id: sample.channel_id,
                        usage_pct: sample.usage_pct,
                        health: sample.health,
                        resets_at_ms: sample.resets_at_ms,
                    },
                )
                .await;
            }
            let mut app_err =
                AppError::from_code(code, Some(spec.host_id.clone()), Some(HarnessKind::Codex));
            if !err.message.trim().is_empty()
                && !matches!(
                    cat,
                    TurnErrorCategory::AuthExpired | TurnErrorCategory::RateLimitExhausted
                )
            {
                app_err = app_err.with_summary(self.redactor.redact(&err.message));
            }
            redact_app_error(&mut app_err, &self.redactor);
            return Ok(TurnOutcome::Failed {
                category: cat,
                error: app_err,
                retryable,
                external_thread_id: Some(thread_id),
            });
        }

        if let Some(turn) = terminal_turn {
            match turn.status.as_str() {
                "completed" => {
                    self.flush_open_tools_on_exit(&sink, &mut rt, true).await;
                    if !rt.message_buf.is_empty() {
                        let full_text = std::mem::take(&mut rt.message_buf);
                        let elapsed_secs = rt.started_at.elapsed().as_secs_f32().max(0.05);
                        let approx_tokens = (full_text.chars().count() as f32 / 4.0).max(1.0);
                        self.emit_redacted(
                            &sink,
                            DomainEvent::MessageCompleted {
                                full_text,
                                tps: (approx_tokens / elapsed_secs).min(999.0),
                            },
                        )
                        .await;
                    }
                    return Ok(TurnOutcome::Completed {
                        token_in: rt.token_in,
                        token_out: rt.token_out,
                        context_usage_pct: rt.context_usage_pct,
                        duration_ms: rt.started_at.elapsed().as_millis() as u64,
                        external_thread_id: Some(thread_id),
                    });
                }
                "interrupted" => {
                    self.flush_open_tools_on_exit(&sink, &mut rt, false).await;
                    return Ok(TurnOutcome::Interrupted {
                        duration_ms: rt.started_at.elapsed().as_millis() as u64,
                    });
                }
                _ => {
                    self.flush_open_tools_on_exit(&sink, &mut rt, false).await;
                    let (msg, info, details) = match turn.error {
                        Some(te) => (te.message, te.codex_error_info, te.additional_details),
                        None => rt
                            .last_server_error
                            .take()
                            .unwrap_or_else(|| ("Codex turn failed".to_owned(), None, None)),
                    };
                    let (cat, code, retryable) = classify_codex_error(
                        info.as_ref(),
                        &msg,
                        details.as_deref(),
                        &stderr_tail,
                    );
                    if cat == TurnErrorCategory::RateLimitExhausted && !rt.quota_exhausted_emitted {
                        let sample = QuotaSample {
                            harness: HarnessKind::Codex,
                            channel_id: rt.channel_id.clone(),
                            usage_pct: 100.0,
                            health: QuotaHealth::Exhausted,
                            resets_at_ms: rt.last_quota_resets_at_ms,
                        };
                        self.record_quota_sample(sample.clone());
                        self.emit_redacted(
                            &sink,
                            DomainEvent::QuotaUpdated {
                                harness: sample.harness,
                                channel_id: sample.channel_id,
                                usage_pct: sample.usage_pct,
                                health: sample.health,
                                resets_at_ms: sample.resets_at_ms,
                            },
                        )
                        .await;
                    }
                    let mut app_err = AppError::from_code(
                        code,
                        Some(spec.host_id.clone()),
                        Some(HarnessKind::Codex),
                    );
                    if !msg.trim().is_empty()
                        && !matches!(
                            cat,
                            TurnErrorCategory::AuthExpired | TurnErrorCategory::RateLimitExhausted
                        )
                    {
                        app_err = app_err.with_summary(self.redactor.redact(&msg));
                    }
                    redact_app_error(&mut app_err, &self.redactor);
                    return Ok(TurnOutcome::Failed {
                        category: cat,
                        error: app_err,
                        retryable,
                        external_thread_id: Some(thread_id),
                    });
                }
            }
        }

        // Unexpected EOF before `turn/completed`
        self.flush_open_tools_on_exit(&sink, &mut rt, false).await;
        let (msg, info, details) = rt.last_server_error.take().unwrap_or_else(|| {
            (
                format!(
                    "codex app-server 提前退出（exit={:?}）",
                    exit_code
                ),
                None,
                None,
            )
        });
        let (cat, code, retryable) =
            classify_codex_error(info.as_ref(), &msg, details.as_deref(), &stderr_tail);
        if cat == TurnErrorCategory::RateLimitExhausted && !rt.quota_exhausted_emitted {
            let sample = QuotaSample {
                harness: HarnessKind::Codex,
                channel_id: rt.channel_id.clone(),
                usage_pct: 100.0,
                health: QuotaHealth::Exhausted,
                resets_at_ms: rt.last_quota_resets_at_ms,
            };
            self.record_quota_sample(sample.clone());
            self.emit_redacted(
                &sink,
                DomainEvent::QuotaUpdated {
                    harness: sample.harness,
                    channel_id: sample.channel_id,
                    usage_pct: sample.usage_pct,
                    health: sample.health,
                    resets_at_ms: sample.resets_at_ms,
                },
            )
            .await;
        }
        let mut app_err =
            AppError::from_code(code, Some(spec.host_id.clone()), Some(HarnessKind::Codex));
        if !msg.trim().is_empty()
            && !matches!(
                cat,
                TurnErrorCategory::AuthExpired | TurnErrorCategory::RateLimitExhausted
            )
        {
            app_err = app_err.with_summary(self.redactor.redact(&msg));
        }
        redact_app_error(&mut app_err, &self.redactor);
        Ok(TurnOutcome::Failed {
            category: cat,
            error: app_err,
            retryable,
            external_thread_id: Some(thread_id),
        })
    }

    async fn extract_authoritative_handoff(
        &self,
        session_anchor: &str,
        worktree: &Path,
    ) -> Result<Option<String>, AdapterError> {
        if session_anchor.trim().is_empty() {
            return Ok(None);
        }
        let Some(binary) = self.resolve_binary() else {
            return Err(AdapterError::NotInstalled {
                detail: "宿主机未检测到已安装的 Codex CLI".to_owned(),
            });
        };

        let mut proc = LiveCodexProcess::spawn(
            &binary,
            worktree,
            self.config.home_dir.as_deref(),
            self.config.pids_dir.as_deref(),
            &self.config.extra_env,
            self.config.max_line_bytes,
            None,
        )?;
        let cwd_str = worktree.to_string_lossy().into_owned();
        let default_model = self
            .effective_model_catalog()
            .first()
            .map(|m| m.canonical_id.clone())
            .unwrap_or_else(|| "gpt-6.2-sol".to_owned());

        let extracted = tokio::time::timeout(self.config.handoff_timeout, async {
            let init_id = proc
                .send_request(
                    "initialize",
                    InitializeParams {
                        client_info: ClientInfo {
                            name: "cc-agent-rs",
                            version: env!("CARGO_PKG_VERSION"),
                        },
                        capabilities: EmptyObject {},
                    },
                )
                .await
                .map_err(|detail| AdapterError::ExecutionFailed { detail })?;
            match read_reply_for_id(&mut proc.reader, init_id, None).await {
                Ok(RpcReply::Result(_)) => {}
                Ok(RpcReply::Error(e)) => {
                    return Err(AdapterError::ExecutionFailed {
                        detail: self.redactor.redact(&e.message),
                    });
                }
                Err(detail) => return Err(AdapterError::ExecutionFailed { detail }),
            }
            proc.send_initialized()
                .await
                .map_err(|detail| AdapterError::ExecutionFailed { detail })?;

            let resume_id = proc
                .send_request(
                    "thread/resume",
                    ThreadResumeParams {
                        thread_id: session_anchor,
                        model: &default_model,
                        cwd: &cwd_str,
                        approval_policy: "on-request",
                        approvals_reviewer: "user",
                        sandbox: "read-only",
                        exclude_turns: true,
                    },
                )
                .await
                .map_err(|detail| AdapterError::ExecutionFailed { detail })?;
            match read_reply_for_id(&mut proc.reader, resume_id, None).await {
                Ok(RpcReply::Result(_)) => {}
                Ok(RpcReply::Error(e)) => {
                    return Err(AdapterError::ExecutionFailed {
                        detail: self.redactor.redact(&e.message),
                    });
                }
                Err(detail) => return Err(AdapterError::ExecutionFailed { detail }),
            }

            let start_id = proc
                .send_request(
                    "turn/start",
                    TurnStartParams {
                        thread_id: session_anchor,
                        input: vec![CodexUserInput::Text {
                            text: AUTHORITATIVE_HANDOFF_PROMPT.to_owned(),
                            text_elements: Vec::new(),
                        }],
                        cwd: &cwd_str,
                        model: &default_model,
                        effort: "medium",
                        approval_policy: "on-request",
                        approvals_reviewer: "user",
                    },
                )
                .await
                .map_err(|detail| AdapterError::ExecutionFailed { detail })?;

            let mut collected = String::new();
            let mut final_text: Option<String> = None;

            loop {
                match proc.reader.next_line().await {
                    Ok(None) => break,
                    Ok(Some(BoundedLine::Truncated { .. })) => continue,
                    Ok(Some(BoundedLine::Complete(bytes))) => {
                        let line = String::from_utf8_lossy(&bytes);
                        let trimmed = line.trim();
                        if !trimmed.starts_with('{') {
                            continue;
                        }
                        let Ok(msg) = serde_json::from_str::<IncomingRpcMessage>(trimmed) else {
                            continue;
                        };
                        // Fail-closed: decline ANY tool approval during read-only handoff extraction
                        if let (Some(req_id), Some(method)) = (msg.id.as_ref(), msg.method.as_deref()) {
                            let is_legacy = matches!(
                                method,
                                "execCommandApproval" | "applyPatchApproval"
                            );
                            let req_id_owned = RawValue::from_string(req_id.get().to_owned())
                                .expect("valid raw json id");
                            let _ = self
                                .send_approval_reply(
                                    &mut proc,
                                    req_id_owned,
                                    is_legacy,
                                    false,
                                    false,
                                    Some("read-only handoff extraction"),
                                )
                                .await;
                            continue;
                        }
                        if raw_id_matches_u64(msg.id.as_deref(), start_id) {
                            if let Some(err) = msg.error {
                                return Err(AdapterError::ExecutionFailed {
                                    detail: self.redactor.redact(&err.message),
                                });
                            }
                            continue;
                        }
                        match msg.method.as_deref() {
                            Some("item/agentMessage/delta") => {
                                if let Some(raw) = msg.params.as_deref()
                                    && let Ok(d) = serde_json::from_str::<DeltaNotificationWire>(raw.get())
                                {
                                    let chunk = d.delta.or(d.text).unwrap_or_default();
                                    collected.push_str(&chunk);
                                }
                            }
                            Some("item/completed") => {
                                if let Some(raw) = msg.params.as_deref()
                                    && let Ok(notif) = serde_json::from_str::<ItemNotificationWire>(raw.get())
                                    && notif.item.kind == "agentMessage"
                                    && let Some(t) = notif.item.text
                                    && !t.trim().is_empty()
                                {
                                    final_text = Some(t);
                                }
                            }
                            Some("turn/completed") => break,
                            _ => {}
                        }
                    }
                    Err(e) => {
                        return Err(AdapterError::ExecutionFailed {
                            detail: format!("handoff read failed: {e}"),
                        });
                    }
                }
            }

            let raw_summary = final_text.unwrap_or(collected);
            let trimmed = raw_summary.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Ok(Some(self.redactor.redact(trimmed)))
            }
        })
        .await;

        let _ = proc.shutdown().await;
        match extracted {
            Ok(res) => res,
            Err(_) => Err(AdapterError::BootTimeout {
                detail: "提取 Codex 权威 /handoff 摘要超时".to_owned(),
            }),
        }
    }

    async fn probe_quota(&self) -> Result<Vec<QuotaSample>, AdapterError> {
        let all_cached = || -> Vec<QuotaSample> {
            self.latest_quota
                .lock()
                .map(|g| g.values().cloned().collect())
                .unwrap_or_default()
        };
        let Some(binary) = self.resolve_binary() else {
            return Ok(all_cached());
        };

        let mut target_channels: Vec<String> = vec![self.config.channel_id.clone()];
        for ch in self.config.channel_dirs.keys() {
            if !target_channels.contains(ch) {
                target_channels.push(ch.clone());
            }
        }
        target_channels.sort();

        let cwd = std::env::temp_dir();
        let mut collected = Vec::new();
        for ch in target_channels {
            let env_for_ch = self.env_for_channel(&ch);
            let Ok(mut proc) = LiveCodexProcess::spawn(
                &binary,
                &cwd,
                self.config.home_dir.as_deref(),
                None,
                &env_for_ch,
                self.config.max_line_bytes,
                None,
            ) else {
                continue;
            };

            let sampled = tokio::time::timeout(self.config.probe_timeout, async {
                let init_id = proc
                    .send_request(
                        "initialize",
                        InitializeParams {
                            client_info: ClientInfo {
                                name: "cc-agent-rs",
                                version: env!("CARGO_PKG_VERSION"),
                            },
                            capabilities: EmptyObject {},
                        },
                    )
                    .await
                    .ok()?;
                match read_reply_for_id(&mut proc.reader, init_id, None).await.ok()? {
                    RpcReply::Result(_) => {}
                    RpcReply::Error(_) => return None,
                }
                proc.send_initialized().await.ok()?;
                let req_id = proc
                    .send_request("account/rateLimits/read", EmptyObject {})
                    .await
                    .ok()?;
                match read_reply_for_id(&mut proc.reader, req_id, None).await.ok()? {
                    RpcReply::Result(raw) => {
                        let parsed: GetAccountRateLimitsResponseWire =
                            serde_json::from_str(raw.get()).ok()?;
                        let safe_channel = self.redactor.redact_cow(&ch);
                        let mut out = Vec::new();
                        if let Some(ref primary_snap) = parsed.rate_limits
                            && let Some(sample) =
                                parse_rate_limit_snapshot(primary_snap, safe_channel.as_ref())
                        {
                            out.push(sample);
                        } else if let Some(ref map) = parsed.rate_limits_by_limit_id {
                            for snap in map.values() {
                                if let Some(sample) =
                                    parse_rate_limit_snapshot(snap, safe_channel.as_ref())
                                {
                                    out.push(sample);
                                    break;
                                }
                            }
                        }
                        Some(out)
                    }
                    RpcReply::Error(_) => None,
                }
            })
            .await
            .ok()
            .flatten()
            .unwrap_or_default();

            let _ = proc.shutdown().await;
            for sample in sampled {
                self.record_quota_sample(sample.clone());
                collected.push(sample);
            }
        }

        if !collected.is_empty() {
            return Ok(collected);
        }
        Ok(all_cached())
    }
}

struct ImageSinkGuard {
    map: ImageCaptureSinkMap,
    session_id: String,
}

impl Drop for ImageSinkGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.map.lock() {
            guard.remove(&self.session_id);
        }
    }
}

impl DesignImageGenerator for CodexAdapter {
    fn generate_design_image<'a>(
        &'a self,
        req: DesignImageRequest,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<GeneratedDesignImage, AppError>> + Send + 'a>,
    > {
        Box::pin(async move {
            const FALLBACK_SUMMARY: &str =
                "宿主机 Codex 订阅未登录或生图配额已耗尽，可直接上传本地参考设计稿继续下游实施";
            if self.resolve_binary().is_none() {
                return Err(AppError::from_code(
                    ErrorCode::HarnessNotInstalled,
                    Some(req.host_id),
                    Some(HarnessKind::Codex),
                )
                .with_summary(FALLBACK_SUMMARY));
            }

            static DESIGN_IMG_SEQ: std::sync::atomic::AtomicU64 =
                std::sync::atomic::AtomicU64::new(1);
            let session_id = format!(
                "codex-design-{}-{}",
                std::process::id(),
                DESIGN_IMG_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            );
            let sink_buf = Arc::new(Mutex::new(Vec::<GeneratedDesignImage>::new()));
            if let Ok(mut guard) = self.image_capture_sinks.lock() {
                guard.insert(session_id.clone(), Arc::clone(&sink_buf));
            }
            let _cleanup_guard = ImageSinkGuard {
                map: Arc::clone(&self.image_capture_sinks),
                session_id: session_id.clone(),
            };

            let default_model = self
                .effective_model_catalog()
                .first()
                .map(|m| m.canonical_id.clone())
                .unwrap_or_else(|| "gpt-6.2-sol".to_owned());
            let mut image_attachments = Vec::new();
            let mut asset_hashes = Vec::new();
            if let Some(ref_img) = req.reference_image {
                asset_hashes.push(ref_img.blake3_hex.clone());
                image_attachments.push(ref_img);
            }

            let spec = TurnSpec {
                host_id: req.host_id.clone(),
                task_id: req.task_id,
                session_id,
                turn_seq: 1,
                role: RoleSlot::Designer,
                triple: ExecutorTriple {
                    harness: HarnessKind::Codex,
                    model_id: default_model,
                    effort: EffortLevel::High,
                },
                channel_id: req.channel_id.unwrap_or_else(|| "default".to_owned()),
                permission_level: PermissionLevel::ReadOnly,
                worktree_path: req.worktree_path,
                prompt: format!(
                    "Generate a high-resolution UI design mockup image using your native image generation capability for this specification:\n\n{}",
                    req.prompt.trim()
                ),
                mentions: Vec::new(),
                asset_hashes,
                expanded_context: None,
                image_attachments,
                external_thread_id: None,
                project_safe_commands: Vec::new(),
                session_trust_rules: Vec::new(),
                approval_handler: None,
                mcp_stdio: None,
            };

            let (event_tx, mut event_rx) = tokio::sync::mpsc::channel::<DomainEvent>(64);
            let (_steer_tx, steer_rx) = tokio::sync::mpsc::channel::<MidTurnSteerSignal>(4);
            let cancel = AdapterCancelToken::new();
            let drain_handle = tokio::spawn(async move {
                while event_rx.recv().await.is_some() {}
            });

            let run_res = self.run_turn(spec, event_tx, steer_rx, cancel).await;
            let _ = drain_handle.await;

            if let Ok(mut captured) = sink_buf.lock()
                && !captured.is_empty()
            {
                return Ok(captured.remove(0));
            }

            match run_res {
                Ok(TurnOutcome::Failed {
                    category,
                    mut error,
                    ..
                }) => {
                    if matches!(
                        category,
                        TurnErrorCategory::AuthExpired | TurnErrorCategory::RateLimitExhausted
                    ) {
                        error = error.with_summary(FALLBACK_SUMMARY);
                    }
                    Err(error)
                }
                Err(AdapterError::NotInstalled { .. }) => Err(AppError::from_code(
                    ErrorCode::HarnessNotInstalled,
                    Some(req.host_id),
                    Some(HarnessKind::Codex),
                )
                .with_summary(FALLBACK_SUMMARY)),
                Err(AdapterError::AuthExpired { .. }) => Err(AppError::from_code(
                    ErrorCode::HarnessAuthExpired,
                    Some(req.host_id),
                    Some(HarnessKind::Codex),
                )
                .with_summary(FALLBACK_SUMMARY)),
                Err(other) => Err(other.to_app_error(Some(req.host_id), Some(HarnessKind::Codex))),
                _ => Err(AppError::from_code(
                    ErrorCode::TurnExecutionFailed,
                    Some(req.host_id),
                    Some(HarnessKind::Codex),
                )
                .with_summary(
                    "宿主机 Codex 会话未返回有效设计稿图像，请重试或直接上传本地参考设计稿",
                )),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effort_clamping_maps_max_and_respects_model_capabilities() {
        let sol_efforts = vec![
            EffortLevel::Low,
            EffortLevel::Medium,
            EffortLevel::High,
            EffortLevel::Xhigh,
        ];
        assert_eq!(clamp_codex_effort(EffortLevel::Max, &sol_efforts), EffortLevel::Xhigh);
        assert_eq!(clamp_codex_effort(EffortLevel::Xhigh, &sol_efforts), EffortLevel::Xhigh);
        assert_eq!(effort_to_codex_wire(EffortLevel::Max), "xhigh");

        let o3_efforts = vec![EffortLevel::Low, EffortLevel::Medium, EffortLevel::High];
        assert_eq!(clamp_codex_effort(EffortLevel::Xhigh, &o3_efforts), EffortLevel::High);
        assert_eq!(clamp_codex_effort(EffortLevel::Max, &o3_efforts), EffortLevel::High);
        assert_eq!(clamp_codex_effort(EffortLevel::Low, &o3_efforts), EffortLevel::Low);

        let high_only = vec![EffortLevel::Medium, EffortLevel::High];
        assert_eq!(clamp_codex_effort(EffortLevel::Low, &high_only), EffortLevel::Medium);
    }

    #[test]
    fn model_normalization_resolves_aliases_and_passes_unknown_verbatim() {
        let catalog = default_codex_fallback_models();
        assert_eq!(normalize_codex_model_id("gpt-6-2-sol", &catalog), "gpt-6.2-sol");
        assert_eq!(normalize_codex_model_id("sol", &catalog), "gpt-6.2-sol");
        assert_eq!(normalize_codex_model_id("GPT-5-4", &catalog), "gpt-5.4");
        assert_eq!(
            normalize_codex_model_id("gpt-7.0-preview-2027", &catalog),
            "gpt-7.0-preview-2027"
        );
    }

    #[test]
    fn error_classifier_strictly_separates_rate_limit_from_transient_network() {
        let rl = CodexErrorInfoWire::Tag("rateLimitExceeded".to_owned());
        assert_eq!(
            classify_codex_error(Some(&rl), "quota reached", None, ""),
            (
                TurnErrorCategory::RateLimitExhausted,
                ErrorCode::RateLimitExhausted,
                false
            )
        );

        let overloaded = CodexErrorInfoWire::Tag("serverOverloaded".to_owned());
        assert_eq!(
            classify_codex_error(Some(&overloaded), "overloaded", None, ""),
            (
                TurnErrorCategory::TransientNetwork,
                ErrorCode::TurnExecutionFailed,
                true
            )
        );

        let http_503 = CodexErrorInfoWire::Structured(CodexErrorInfoStructured {
            http_connection_failed: Some(HttpStatusPayload {
                http_status_code: Some(503),
            }),
            response_stream_connection_failed: None,
            response_stream_disconnected: None,
            response_too_many_failed_attempts: None,
        });
        assert_eq!(
            classify_codex_error(Some(&http_503), "upstream 503", None, ""),
            (
                TurnErrorCategory::TransientNetwork,
                ErrorCode::TurnExecutionFailed,
                true
            )
        );

        let http_401 = CodexErrorInfoWire::Structured(CodexErrorInfoStructured {
            http_connection_failed: Some(HttpStatusPayload {
                http_status_code: Some(401),
            }),
            response_stream_connection_failed: None,
            response_stream_disconnected: None,
            response_too_many_failed_attempts: None,
        });
        assert_eq!(
            classify_codex_error(Some(&http_401), "unauthorized", None, ""),
            (
                TurnErrorCategory::AuthExpired,
                ErrorCode::HarnessAuthExpired,
                true
            )
        );

        let ctx = CodexErrorInfoWire::Tag("contextWindowExceeded".to_owned());
        assert_eq!(
            classify_codex_error(Some(&ctx), "context full", None, ""),
            (
                TurnErrorCategory::ContextWindowExceeded,
                ErrorCode::TurnExecutionFailed,
                false
            )
        );

        // Bare durations like `500ms` or PIDs like `pid 401` must NOT trigger false HTTP status hits.
        assert_eq!(
            classify_codex_error(None, "worker exited after 500ms (pid 401)", None, ""),
            (
                TurnErrorCategory::ProcessCrashed,
                ErrorCode::TurnExecutionFailed,
                true
            )
        );
        assert_eq!(
            classify_codex_error(None, "upstream HTTP 503 error", None, ""),
            (
                TurnErrorCategory::TransientNetwork,
                ErrorCode::TurnExecutionFailed,
                true
            )
        );
        // S-20: bare `overloaded`, `proxy timeout`, `proxy error`, `etimedout` MUST stay TransientNetwork
        // even when mixed with `429` or `rate limit` noise!
        for sample in [
            "API overloaded (429 retry later)",
            "proxy timeout while forwarding rate limit header",
            "proxy error: upstream connection dropped",
            "connect ETIMEDOUT while calling endpoint",
        ] {
            assert_eq!(
                classify_codex_error(None, sample, None, ""),
                (
                    TurnErrorCategory::TransientNetwork,
                    ErrorCode::TurnExecutionFailed,
                    true
                ),
                "expected TransientNetwork for {sample:?}"
            );
        }
    }

    #[test]
    fn readonly_command_classifier_rejects_newlines_and_background_chaining() {
        assert_eq!(
            classify_codex_command_category("ls -la", &[]),
            ToolCategory::ReadOnly
        );
        assert_eq!(
            classify_codex_command_category("ls\nrm -rf target", &[]),
            ToolCategory::ShellExec
        );
        assert_eq!(
            classify_codex_command_category("ls & rm -rf target", &[]),
            ToolCategory::ShellExec
        );
        assert_eq!(
            classify_codex_command_category("cat <(whoami)", &[]),
            ToolCategory::ShellExec
        );
    }

    #[test]
    fn codex_mcp_override_args_forward_command_args_and_env() {
        let cfg = crate::harness::McpStdioServerConfig {
            name: "cc-local-orchestrator".to_owned(),
            command: PathBuf::from("cc-daemon"),
            args: vec![
                "mcp-stdio".to_owned(),
                "--task".to_owned(),
                "task-s24".to_owned(),
                "--role".to_owned(),
                "implementer".to_owned(),
                "--socket".to_owned(),
                "/tmp/cc-mcp/m-1.sock".to_owned(),
            ],
            env: vec![
                ("CC_MCP_SOCKET".to_owned(), "/tmp/cc-mcp/m-1.sock".to_owned()),
                ("CC_MCP_TASK_ID".to_owned(), "task-s24".to_owned()),
            ],
        };
        let args = build_codex_mcp_override_args(&cfg);
        assert!(args.iter().any(|a| a == r#"mcp_servers.cc-local-orchestrator.command="cc-daemon""#));
        assert!(args.iter().any(|a| a.starts_with("mcp_servers.cc-local-orchestrator.args=[") && a.contains("mcp-stdio")));
        assert!(args.iter().any(|a| a == r#"mcp_servers.cc-local-orchestrator.env.CC_MCP_SOCKET="/tmp/cc-mcp/m-1.sock""#));
        assert!(args.iter().any(|a| a == r#"mcp_servers.cc-local-orchestrator.env.CC_MCP_TASK_ID="task-s24""#));
    }
}
