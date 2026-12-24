//! Production Antigravity ACP CLI Harness Adapter (`S-17` / `SR-05` / `UC-02` / `UC-09` / `B-03`).
//!
//! Drives local `agy acp --stdio` via standard JSON-RPC 2.0 ACP 1.26 (`agent-client-protocol-schema`)
//! strictly via the user's local subscription without touching credentials (`B-03`).
//!
//! Architectural & security invariants (`CODING_STANDARDS.md#CS-10`, `FD-2`, `FD-3`):
//! - Zero `unsafe` code and zero dynamic `serde_json::Value` on the streaming NDJSON hot path;
//!   all `_meta` extension fields are preserved verbatim via `Option<Box<serde_json::value::RawValue>>`.
//! - Bounded `4 MiB` `BoundedLineReader` prevents OOM on huge single-line responses (`TRUNCATED_OUTPUT_MARKER`).
//! - Cold-boot handshake timeout defaults to `15 s` (`>= 15 s` per `SR-05`) -> `ErrorCode::HarnessBootTimeout`.
//! - Dynamic model discovery & bidirectional alias normalization from `session/new` / `session/load`
//!   never rejects unknown upstream model identifiers (`S-17` §一 #1).
//! - Dual-track multimodal input (`FD-2` §2.3): feeds native ACP `ContentBlock::Image` alongside
//!   `.agents/task/assets/input-<blake3>.<ext>` worktree paths.
//! - Reverse `session/request_permission` runs Layer-0 `CommandSafetyGuard` (even in `FullAuto`) ->
//!   Layer-1 `SafeCommandAstEvaluator` -> `ApprovalCard` + 30-min warm hibernation (`ProcessTreeGuard`).
//! - Two-branch `SoftPreemptResume` (`FD-2` §2.1): immediate `session/cancel` + continuation during
//!   thinking/text, or up to `10 s` wait during mutating `FileEdit`/`ShellExec` with instant
//!   `force_preempt` `ProcessTreeGuard` termination + `session/load` recovery and race deduplication.
//! - Exhaustive `SecretRedactor` scrubbing on every outbound `DomainEvent`, `AppError`, and model metadata.

use crate::claude::{
    BoundedLine, BoundedLineReader, DEFAULT_MAX_LINE_BYTES, TRUNCATED_OUTPUT_MARKER,
    redact_app_error, redact_domain_event, terminate_guard_async,
};
use crate::doctor::{DoctorProbeConfig, extract_semantic_version, resolve_binary_in_paths};
use crate::harness::{
    AdapterCancelToken, AdapterError, ApprovalWaitOutcome, EventSink, HarnessAdapter,
    HarnessCapabilities, MidTurnSteerSignal, PendingToolApprovalRequest, QuotaSample,
    SteerReceiver, TurnImageAttachment, TurnOutcome, TurnSpec, env_var_for_harness,
};
use crate::process_guard::{
    ProcessTreeGuard, configure_tokio_command_process_group, create_native_process_tree_guard,
};
use crate::safe_cmd_ast::SafeCommandAstEvaluator;
use crate::safety_guard::{CommandSafetyGuard, ConstitutionalSafetyGuard, SafetyVerdict};
use agent_client_protocol_schema::v1::InitializeResponse as AcpV1InitializeResponse;
use base64::Engine as _;
use cc_crypto::SecretRedactor;
use cc_protocol::{
    AppError, DomainEvent, EffortLevel, ErrorCode, HarnessKind, HarnessModelDescriptor,
    PermissionLevel, QuotaHealth, RiskLevel, SessionTrustRule, SteerMode, ToolCategory,
    TurnErrorCategory,
};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

/// Default ACP cold-boot handshake timeout (`>= 15 s` floor per `SR-05` & `S-17`).
pub const DEFAULT_ACP_BOOT_TIMEOUT: Duration = Duration::from_secs(15);

/// Default `SoftPreemptResume` wait budget for an in-flight mutating tool (`FD-2` §2.1).
pub const DEFAULT_SOFT_PREEMPT_WAIT_BUDGET: Duration = Duration::from_secs(10);

/// Grace timeout waiting for `session/prompt` cancellation acknowledgement after `session/cancel`.
const SOFT_CANCEL_ACK_GRACE: Duration = Duration::from_millis(1500);

/// Bounded stderr tail retained for error classification (`AuthExpired`, `BootTimeout`, etc.).
const MAX_STDERR_TAIL_BYTES: usize = 16 * 1024;

/// Bounded preview slice when a single ACP JSON-RPC line exceeds `4 MiB`.
const TRUNCATED_LINE_PREVIEW_BYTES: usize = 32 * 1024;

/// Default model context window for token percentage estimation.
const DEFAULT_AGY_CONTEXT_WINDOW: f64 = 200_000.0;

/// Default capability probe timeout (`agy --version` / lightweight ACP discovery).
const DEFAULT_AGY_PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// Default read-only authoritative `/handoff` extraction timeout (`S-19` / `S-21`).
const DEFAULT_ACP_HANDOFF_TIMEOUT: Duration = Duration::from_secs(30);

const ACP_AUTHORITATIVE_HANDOFF_PROMPT: &str = "请以只读模式总结当前会话的权威交接上下文：1) 已完成改动与验证结论；2) 未完成事项与明确下一步；3) 关键约束、踩坑与待注意文件。禁止调用任何写入或命令执行工具，仅输出简洁 Markdown 摘要。";

/// Runtime configuration for [`AgyAcpAdapter`].
#[derive(Clone)]
pub struct AgyAcpAdapterConfig {
    /// Optional explicit executable path (used in vertical tests with programmable fake `agy`).
    pub binary_override: Option<PathBuf>,
    /// Candidate directories searched when `binary_override` is `None`.
    pub search_paths: Vec<PathBuf>,
    /// Optional `HOME` / `USERPROFILE` directory.
    pub home_dir: Option<PathBuf>,
    /// Optional `~/.cc-agent-rs/pids` directory for `OrphanPgidRecord` persistence (`S-10`).
    pub pids_dir: Option<PathBuf>,
    /// Layer-0 Constitutional Safety Guard (defaults to [`ConstitutionalSafetyGuard`]).
    pub safety_guard: Arc<dyn CommandSafetyGuard>,
    /// Hard single-line & per-tool output byte ceiling (defaults to `4 MiB`).
    pub max_line_bytes: usize,
    /// Cold-boot timeout covering `initialize` + `session/new` (defaults to `15 s`).
    pub boot_timeout: Duration,
    /// Maximum wait for an in-flight mutating tool during `SoftPreempt` (defaults to `10 s`).
    pub soft_preempt_wait_budget: Duration,
    /// Timeout for `probe_capabilities`.
    pub probe_timeout: Duration,
    /// Timeout for read-only `extract_authoritative_handoff`.
    pub(crate) handoff_timeout: Duration,
    /// Concrete ACP harness kind (`HarnessKind::Agy` or `HarnessKind::Droid`).
    pub(crate) harness_kind: HarnessKind,
    /// Binary basename searched on PATH (`"agy"` or `"droid"`).
    pub(crate) binary_name: &'static str,
    /// CLI arguments launching stdio ACP 1.26 mode.
    pub(crate) acp_args: &'static [&'static str],
    /// Extra environment variables forwarded to the subprocess.
    pub(crate) extra_env: Vec<(String, String)>,
    /// Multi-subscription channel config directory map (`channel_id -> config_dir`, `B-03`).
    pub(crate) channel_dirs: HashMap<String, PathBuf>,
}

impl std::fmt::Debug for AgyAcpAdapterConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgyAcpAdapterConfig")
            .field("harness_kind", &self.harness_kind)
            .field("binary_override", &self.binary_override)
            .field("search_paths_len", &self.search_paths.len())
            .field("home_dir", &self.home_dir)
            .field("pids_dir", &self.pids_dir)
            .field("max_line_bytes", &self.max_line_bytes)
            .field("boot_timeout", &self.boot_timeout)
            .field("soft_preempt_wait_budget", &self.soft_preempt_wait_budget)
            .field("channel_dirs_len", &self.channel_dirs.len())
            .finish()
    }
}

impl AgyAcpAdapterConfig {
    pub fn system_default() -> Self {
        let probe = DoctorProbeConfig::system_default();
        Self {
            binary_override: None,
            search_paths: probe.search_paths,
            home_dir: probe.home_dir,
            pids_dir: Some(crate::process_guard::default_daemon_pids_dir()),
            safety_guard: Arc::new(ConstitutionalSafetyGuard::new()),
            max_line_bytes: DEFAULT_MAX_LINE_BYTES,
            boot_timeout: DEFAULT_ACP_BOOT_TIMEOUT,
            soft_preempt_wait_budget: DEFAULT_SOFT_PREEMPT_WAIT_BUDGET,
            probe_timeout: DEFAULT_AGY_PROBE_TIMEOUT,
            handoff_timeout: DEFAULT_ACP_HANDOFF_TIMEOUT,
            harness_kind: HarnessKind::Agy,
            binary_name: "agy",
            acp_args: &["acp", "--stdio"],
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
            safety_guard: Arc::new(ConstitutionalSafetyGuard::new()),
            max_line_bytes: DEFAULT_MAX_LINE_BYTES,
            boot_timeout: DEFAULT_ACP_BOOT_TIMEOUT,
            soft_preempt_wait_budget: DEFAULT_SOFT_PREEMPT_WAIT_BUDGET,
            probe_timeout: DEFAULT_AGY_PROBE_TIMEOUT,
            handoff_timeout: DEFAULT_ACP_HANDOFF_TIMEOUT,
            harness_kind: HarnessKind::Agy,
            binary_name: "agy",
            acp_args: &["acp", "--stdio"],
            extra_env: Vec::new(),
            channel_dirs: HashMap::new(),
        }
    }

    pub fn with_pids_dir(mut self, pids_dir: PathBuf) -> Self {
        self.pids_dir = Some(pids_dir);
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

    pub fn with_soft_preempt_wait_budget(mut self, budget: Duration) -> Self {
        self.soft_preempt_wait_budget = budget;
        self
    }

    pub fn with_max_line_bytes(mut self, max_line_bytes: usize) -> Self {
        self.max_line_bytes = max_line_bytes.max(1024);
        self
    }
}

/// Production Antigravity ACP adapter implementing [`HarnessAdapter`] (`S-17`),
/// and shared ACP 1.26 transport engine powering [`crate::DroidAcpAdapter`] (`S-19`).
#[derive(Clone)]
pub struct AgyAcpAdapter {
    config: AgyAcpAdapterConfig,
    redactor: Arc<SecretRedactor>,
    latest_quotas: Arc<std::sync::Mutex<HashMap<String, QuotaSample>>>,
}

impl AgyAcpAdapter {
    pub fn new(config: AgyAcpAdapterConfig) -> Self {
        Self {
            config,
            redactor: Arc::new(SecretRedactor::new()),
            latest_quotas: Arc::new(std::sync::Mutex::new(HashMap::new())),
        }
    }

    pub fn system_default() -> Self {
        Self::new(AgyAcpAdapterConfig::system_default())
    }

    pub fn with_channel_dir(mut self, channel_id: impl Into<String>, config_dir: PathBuf) -> Self {
        let ch = channel_id.into();
        if !ch.trim().is_empty() {
            self.config.channel_dirs.insert(ch.trim().to_owned(), config_dir);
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
        resolve_binary_in_paths(self.config.binary_name, &self.config.search_paths)
    }

    fn display_harness_name(&self) -> &'static str {
        match self.config.harness_kind {
            HarnessKind::Droid => "Factory Droid ACP",
            _ => "Antigravity ACP",
        }
    }

    fn not_installed_detail(&self) -> String {
        match self.config.harness_kind {
            HarnessKind::Droid => {
                "宿主机未检测到已安装的 Factory Droid CLI，请先前往环境体检查看安装与登录命令"
                    .to_owned()
            }
            _ => "宿主机未检测到已安装的 AGY CLI，请先前往环境体检查看安装与登录命令".to_owned(),
        }
    }

    fn record_quota_sample(&self, mut sample: QuotaSample) {
        sample.channel_id = self.redactor.redact_cow(&sample.channel_id).into_owned();
        if let Ok(mut guard) = self.latest_quotas.lock() {
            guard.insert(sample.channel_id.clone(), sample);
        }
    }

    async fn emit_redacted(&self, sink: &EventSink, mut event: DomainEvent) {
        redact_domain_event(&mut event, &self.redactor);
        let _ = sink.send(event).await;
    }

    /// Probes dynamic models directly via ACP `initialize` + `session/new` (`S-17` / `S-19`).
    pub async fn probe_discovered_models(&self) -> Result<Vec<HarnessModelDescriptor>, AdapterError> {
        let Some(binary) = self.resolve_binary() else {
            return Err(AdapterError::NotInstalled {
                detail: self.not_installed_detail(),
            });
        };
        let probe_timeout = if self.config.harness_kind == HarnessKind::Droid {
            self.config.boot_timeout
        } else {
            self.config.boot_timeout.min(Duration::from_secs(5))
        };
        let models = probe_acp_models_fast(
            self.config.harness_kind,
            &binary,
            self.config.acp_args,
            self.config.home_dir.as_deref(),
            &self.config.extra_env,
            probe_timeout,
            &self.redactor,
        )
        .await;
        if models.is_empty() {
            Ok(match self.config.harness_kind {
                HarnessKind::Droid => crate::droid_acp::default_droid_fallback_models(),
                _ => default_agy_fallback_models(),
            })
        } else {
            Ok(models)
        }
    }
}

// ============================================================================
// Dynamic Model Discovery & Bidirectional Alias Normalization (`FD-2` / `S-17`)
// ============================================================================

/// Graceful fallback AGY model descriptors used only when `agy` is installed but unauthenticated
/// or omits `models` in its handshake response; never treated as a closed hardcoded allowlist.
pub fn default_agy_fallback_models() -> Vec<HarnessModelDescriptor> {
    vec![
        HarnessModelDescriptor {
            harness: HarnessKind::Agy,
            canonical_id: "claude-opus-4-6".to_owned(),
            display_name: "Claude Opus 4.6".to_owned(),
            aliases: vec![
                "opus".to_owned(),
                "opus-4-6".to_owned(),
                "opus-4.6".to_owned(),
                "claude-opus-4.6".to_owned(),
            ],
            supported_efforts: vec![EffortLevel::Medium, EffortLevel::High, EffortLevel::Max],
            supports_images: true,
        },
        HarnessModelDescriptor {
            harness: HarnessKind::Agy,
            canonical_id: "claude-sonnet-4-6".to_owned(),
            display_name: "Claude Sonnet 4.6".to_owned(),
            aliases: vec![
                "sonnet".to_owned(),
                "sonnet-4-6".to_owned(),
                "sonnet-4.6".to_owned(),
                "claude-sonnet-4.6".to_owned(),
            ],
            supported_efforts: vec![
                EffortLevel::Low,
                EffortLevel::Medium,
                EffortLevel::High,
                EffortLevel::Max,
            ],
            supports_images: true,
        },
        HarnessModelDescriptor {
            harness: HarnessKind::Agy,
            canonical_id: "gemini-3-pro".to_owned(),
            display_name: "Gemini 3 Pro".to_owned(),
            aliases: vec!["gemini-pro".to_owned(), "gemini".to_owned()],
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

fn derive_dynamic_aliases(canonical_id: &str, display_name: &str) -> Vec<String> {
    let mut aliases = Vec::new();
    let lower = canonical_id.trim().to_ascii_lowercase();
    let dotted = lower.replace('-', ".");
    if dotted != lower {
        aliases.push(dotted);
    }
    let hyphenated = lower.replace('.', "-");
    if hyphenated != lower && !aliases.contains(&hyphenated) {
        aliases.push(hyphenated);
    }
    if let Some(stripped) = lower.strip_prefix("claude-") {
        aliases.push(stripped.to_owned());
        if stripped.starts_with("opus") {
            aliases.push("opus".to_owned());
        } else if stripped.starts_with("sonnet") {
            aliases.push("sonnet".to_owned());
        }
    } else if lower.starts_with("gemini-") && lower.contains("pro") {
        aliases.push("gemini-pro".to_owned());
    }
    let disp_key = canonical_alias_key(display_name);
    if !disp_key.is_empty() && disp_key != canonical_alias_key(canonical_id) {
        aliases.push(disp_key);
    }
    aliases.sort();
    aliases.dedup();
    aliases
}

/// Bidirectionally normalizes a requested model identifier against the live dynamically discovered
/// ACP model catalog without rejecting unknown upstream identifiers (`S-17` §一 #1).
pub fn normalize_agy_model_id(requested: &str, discovered: &[HarnessModelDescriptor]) -> String {
    let trimmed = requested.trim();
    if trimmed.is_empty() {
        return discovered
            .first()
            .map(|m| m.canonical_id.clone())
            .unwrap_or_else(|| "claude-opus-4-6".to_owned());
    }
    let req_key = canonical_alias_key(trimmed);

    // 1. Exact canonical match (preserving upstream casing)
    if let Some(found) = discovered
        .iter()
        .find(|m| canonical_alias_key(&m.canonical_id) == req_key)
    {
        return found.canonical_id.clone();
    }

    // 2. Alias or display-name match (bidirectional alias <-> canonical resolution)
    if let Some(found) = discovered.iter().find(|m| {
        canonical_alias_key(&m.display_name) == req_key
            || m.aliases.iter().any(|a| canonical_alias_key(a) == req_key)
    }) {
        return found.canonical_id.clone();
    }

    // 3. Family prefix/suffix match (e.g. `opus` -> `agy/claude-opus-4-6` or vice-versa)
    if let Some(found) = discovered.iter().find(|m| {
        let canon = canonical_alias_key(&m.canonical_id);
        canon.ends_with(&format!("/{req_key}"))
            || req_key.ends_with(&format!("/{canon}"))
            || (req_key == "opus" && canon.contains("opus"))
            || (req_key == "sonnet" && canon.contains("sonnet"))
    }) {
        return found.canonical_id.clone();
    }

    // 4. Unknown future upstream model ID: forward verbatim rather than crashing (`B-03` / `FD-2`)
    trimmed.to_owned()
}

/// Fast bounded ACP model discovery used by `HostDoctorProber` & `AgyAcpAdapter::probe_discovered_models`.
pub async fn probe_agy_models_fast(
    binary: &Path,
    home_dir: Option<&Path>,
    timeout: Duration,
    redactor: &SecretRedactor,
) -> Vec<HarnessModelDescriptor> {
    probe_acp_models_fast(
        HarnessKind::Agy,
        binary,
        &["acp", "--stdio"],
        home_dir,
        &[],
        timeout,
        redactor,
    )
    .await
}

/// Shared bounded ACP 1.26 model discovery for both `Agy` and `Droid` (`S-17` / `S-19`).
pub(crate) async fn probe_acp_models_fast(
    harness: HarnessKind,
    binary: &Path,
    acp_args: &[&str],
    home_dir: Option<&Path>,
    extra_env: &[(String, String)],
    timeout: Duration,
    redactor: &SecretRedactor,
) -> Vec<HarnessModelDescriptor> {
    let cwd = std::env::temp_dir();
    let mut cmd = Command::new(binary);
    cmd.args(acp_args)
        .current_dir(&cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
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
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(_) => return Vec::new(),
    };
    let guard_box = match create_native_process_tree_guard(None) {
        Ok(g) => g,
        Err(_) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Vec::new();
        }
    };
    let guard: Arc<dyn ProcessTreeGuard> = Arc::from(guard_box);
    if let Some(pid) = child.id()
        && guard.attach(pid).is_err()
    {
        let _ = child.kill().await;
        let _ = child.wait().await;
        return Vec::new();
    }
    let Some(mut stdin) = child.stdin.take() else {
        terminate_guard_async(guard).await;
        let _ = child.wait().await;
        return Vec::new();
    };
    let Some(stdout) = child.stdout.take() else {
        drop(stdin);
        terminate_guard_async(guard).await;
        let _ = child.wait().await;
        return Vec::new();
    };
    let mut reader = BoundedLineReader::new(stdout, DEFAULT_MAX_LINE_BYTES);

    let exchange_fut = async {
        let init_req = JsonRpcRequest {
            jsonrpc: "2.0",
            id: 1,
            method: "initialize",
            params: AcpInitParams {
                protocol_version: 1,
                client_capabilities: AcpClientCapabilities {},
                client_info: AcpClientInfo {
                    name: "cc-agent-rs",
                    version: env!("CARGO_PKG_VERSION"),
                },
                meta: None,
            },
        };
        if write_jsonrpc_line(&mut stdin, &init_req).await.is_err() {
            return Vec::new();
        }
        if read_response_for_id(&mut reader, 1).await.is_err() {
            return Vec::new();
        }

        let new_req = JsonRpcRequest {
            jsonrpc: "2.0",
            id: 2,
            method: "session/new",
            params: AcpSessionNewParams {
                cwd: cwd.to_string_lossy().into_owned(),
                mcp_servers: Vec::new(),
                meta: None,
            },
        };
        if write_jsonrpc_line(&mut stdin, &new_req).await.is_err() {
            return Vec::new();
        }
        match read_response_for_id(&mut reader, 2).await {
            Ok(AcpRpcReply::Result(raw)) => {
                serde_json::from_str::<AcpSessionNewResult>(raw.get())
                    .map(|res| {
                        parse_discovered_models(
                            harness,
                            res.models.as_ref(),
                            res.meta.as_deref(),
                            redactor,
                        )
                    })
                    .unwrap_or_default()
            }
            _ => Vec::new(),
        }
    };

    let models = tokio::time::timeout(timeout, exchange_fut)
        .await
        .unwrap_or_default();

    drop(stdin);
    terminate_guard_async(guard).await;
    let _ = child.wait().await;
    models
}

// ============================================================================
// Strongly-Typed Zero-Value ACP 1.26 JSON-RPC 2.0 Frames (`CS-10`)
// ============================================================================

#[derive(Serialize)]
struct JsonRpcRequest<'a, P: Serialize> {
    jsonrpc: &'static str,
    id: u64,
    method: &'a str,
    params: P,
}

#[derive(Serialize)]
struct JsonRpcNotification<'a, P: Serialize> {
    jsonrpc: &'static str,
    method: &'a str,
    params: P,
}

#[derive(Serialize)]
struct JsonRpcResultResponse<R: Serialize> {
    jsonrpc: &'static str,
    id: Box<RawValue>,
    result: R,
}

#[derive(Serialize)]
struct AcpInitParams<'a> {
    #[serde(rename = "protocolVersion")]
    protocol_version: u32,
    #[serde(rename = "clientCapabilities")]
    client_capabilities: AcpClientCapabilities,
    #[serde(rename = "clientInfo")]
    client_info: AcpClientInfo<'a>,
    #[serde(rename = "_meta", skip_serializing_if = "Option::is_none")]
    meta: Option<Box<RawValue>>,
}

#[derive(Serialize)]
struct AcpClientCapabilities {}

#[derive(Serialize)]
struct AcpClientInfo<'a> {
    name: &'a str,
    version: &'a str,
}

#[derive(Serialize)]
struct AcpSessionNewParams {
    cwd: String,
    #[serde(rename = "mcpServers")]
    mcp_servers: Vec<AcpMcpServerEntry>,
    #[serde(rename = "_meta", skip_serializing_if = "Option::is_none")]
    meta: Option<Box<RawValue>>,
}

#[derive(Serialize)]
struct AcpMcpEnvVar {
    name: String,
    value: String,
}

#[derive(Serialize)]
struct AcpMcpServerEntry {
    name: String,
    command: String,
    args: Vec<String>,
    env: Vec<AcpMcpEnvVar>,
}

impl AcpMcpServerEntry {
    fn from_spec(cfg: &crate::harness::McpStdioServerConfig) -> Self {
        Self {
            name: cfg.name.clone(),
            command: cfg.command.to_string_lossy().into_owned(),
            args: cfg.args.clone(),
            env: cfg
                .env
                .iter()
                .map(|(k, v)| AcpMcpEnvVar {
                    name: k.clone(),
                    value: v.clone(),
                })
                .collect(),
        }
    }
}

#[derive(Serialize)]
struct AcpSessionLoadParams {
    #[serde(rename = "sessionId")]
    session_id: String,
    cwd: String,
    #[serde(rename = "mcpServers")]
    mcp_servers: Vec<AcpMcpServerEntry>,
    #[serde(rename = "_meta", skip_serializing_if = "Option::is_none")]
    meta: Option<Box<RawValue>>,
}

#[derive(Serialize)]
struct AcpSetModelParams {
    #[serde(rename = "sessionId")]
    session_id: String,
    #[serde(rename = "modelId")]
    model_id: String,
    #[serde(rename = "_meta", skip_serializing_if = "Option::is_none")]
    meta: Option<Box<RawValue>>,
}

#[derive(Serialize)]
struct AcpSessionPromptParams {
    #[serde(rename = "sessionId")]
    session_id: String,
    prompt: Vec<AcpPromptContentBlock>,
    #[serde(rename = "_meta", skip_serializing_if = "Option::is_none")]
    meta: Option<Box<RawValue>>,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum AcpPromptContentBlock {
    Text {
        text: String,
    },
    Image {
        #[serde(rename = "mimeType")]
        mime_type: String,
        data: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        uri: Option<String>,
    },
}

#[derive(Serialize)]
struct AcpSessionCancelParams {
    #[serde(rename = "sessionId")]
    session_id: String,
    #[serde(rename = "_meta", skip_serializing_if = "Option::is_none")]
    meta: Option<Box<RawValue>>,
}

#[derive(Serialize)]
struct AcpPermissionResponseResult {
    outcome: AcpPermissionOutcomePayload,
    #[serde(rename = "_meta", skip_serializing_if = "Option::is_none")]
    meta: Option<Box<RawValue>>,
}

#[derive(Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
enum AcpPermissionOutcomePayload {
    Selected {
        #[serde(rename = "optionId")]
        option_id: String,
    },
    Cancelled,
}

#[derive(Deserialize)]
struct AcpInboundFrame {
    #[serde(default)]
    id: Option<Box<RawValue>>,
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    params: Option<Box<RawValue>>,
    #[serde(default)]
    result: Option<Box<RawValue>>,
    #[serde(default)]
    error: Option<AcpRpcError>,
}

#[derive(Debug, Clone, Deserialize)]
struct AcpRpcError {
    #[serde(default)]
    code: i64,
    #[serde(default)]
    message: String,
    #[serde(default)]
    data: Option<Box<RawValue>>,
}

#[derive(Deserialize)]
struct AcpExtensibleInitResult {
    #[serde(rename = "protocolVersion", default)]
    _protocol_version: Option<u32>,
    #[serde(rename = "agentInfo", default)]
    agent_info: Option<AcpAgentInfo>,
    #[serde(rename = "_meta", default)]
    meta: Option<Box<RawValue>>,
}

#[derive(Deserialize)]
struct AcpAgentInfo {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    version: Option<String>,
}

#[derive(Deserialize)]
struct AcpSessionNewResult {
    #[serde(rename = "sessionId", default)]
    session_id: Option<String>,
    #[serde(default)]
    models: Option<AcpSessionModels>,
    #[serde(rename = "_meta", default)]
    meta: Option<Box<RawValue>>,
}

#[derive(Deserialize)]
struct AcpSessionModels {
    #[serde(rename = "currentModelId", default)]
    current_model_id: Option<String>,
    #[serde(rename = "availableModels", default)]
    available_models: Vec<AcpAvailableModel>,
}

#[derive(Deserialize)]
struct AcpAvailableModel {
    #[serde(rename = "modelId")]
    model_id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    aliases: Vec<String>,
    #[serde(rename = "supportedEfforts", default)]
    supported_efforts: Vec<EffortLevel>,
    #[serde(rename = "supportsImages", default)]
    supports_images: Option<bool>,
}

#[derive(Deserialize)]
struct AcpMetaModelsHint {
    #[serde(rename = "availableModels", default)]
    available_models: Vec<AcpAvailableModel>,
}

#[derive(Deserialize)]
struct AcpPromptResult {
    #[serde(rename = "stopReason", default)]
    stop_reason: Option<String>,
    #[serde(default)]
    usage: Option<AcpUsagePayload>,
    #[serde(rename = "_meta", default)]
    meta: Option<Box<RawValue>>,
}

#[derive(Deserialize)]
struct AcpUsagePayload {
    #[serde(rename = "inputTokens", alias = "input_tokens", default)]
    input_tokens: u64,
    #[serde(rename = "outputTokens", alias = "output_tokens", default)]
    output_tokens: u64,
}

#[derive(Deserialize)]
struct AcpSessionUpdateParams {
    #[serde(rename = "sessionId", default)]
    _session_id: Option<String>,
    update: AcpSessionUpdateFlat,
    #[serde(rename = "_meta", default)]
    _meta: Option<Box<RawValue>>,
}

/// Flat strongly-typed ACP `session/update` payload avoiding internally-tagged `serde` buffering
/// so `Option<Box<RawValue>>` fields (`rawInput`, `rawOutput`, `content`) decode with zero `Value`.
#[derive(Deserialize)]
struct AcpSessionUpdateFlat {
    #[serde(rename = "sessionUpdate", default)]
    session_update: String,
    #[serde(default)]
    content: Option<Box<RawValue>>,
    #[serde(rename = "toolCallId", default)]
    tool_call_id: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(rename = "rawInput", default)]
    raw_input: Option<Box<RawValue>>,
    #[serde(rename = "rawOutput", default)]
    raw_output: Option<Box<RawValue>>,
}

#[derive(Deserialize)]
struct AcpContentChunk {
    #[serde(default)]
    text: Option<String>,
}

#[derive(Deserialize)]
struct AcpToolContentItem {
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    content: Option<AcpContentChunk>,
    #[serde(default)]
    path: Option<String>,
    #[serde(rename = "newText", default)]
    new_text: Option<String>,
    #[serde(rename = "oldText", default)]
    old_text: Option<String>,
}

#[derive(Deserialize)]
struct AcpToolInputFields {
    #[serde(default)]
    command: Option<String>,
    #[serde(default)]
    cmd: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(rename = "filePath", alias = "file_path", default)]
    file_path: Option<String>,
}

#[derive(Deserialize)]
struct AcpToolOutputFields {
    #[serde(default)]
    output: Option<String>,
    #[serde(default)]
    stdout: Option<String>,
    #[serde(default)]
    stderr: Option<String>,
    #[serde(rename = "exitCode", alias = "exit_code", default)]
    exit_code: Option<i32>,
    #[serde(default)]
    additions: Option<u32>,
    #[serde(default)]
    deletions: Option<u32>,
}

#[derive(Deserialize)]
struct AcpPermissionRequestParams {
    #[serde(rename = "sessionId", default)]
    _session_id: Option<String>,
    #[serde(rename = "toolCall", default)]
    tool_call: Option<AcpPermissionToolCall>,
    #[serde(default)]
    options: Vec<AcpPermissionOption>,
    #[serde(rename = "_meta", default)]
    meta: Option<Box<RawValue>>,
}

#[derive(Deserialize)]
struct AcpPermissionToolCall {
    #[serde(rename = "toolCallId", default)]
    tool_call_id: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(rename = "rawInput", default)]
    raw_input: Option<Box<RawValue>>,
    #[serde(default)]
    locations: Vec<AcpToolLocation>,
}

#[derive(Deserialize)]
struct AcpToolLocation {
    #[serde(default)]
    path: Option<String>,
}

#[derive(Deserialize)]
struct AcpPermissionOption {
    #[serde(rename = "optionId")]
    option_id: String,
    #[serde(default)]
    _name: Option<String>,
    #[serde(default)]
    kind: Option<String>,
}

enum AcpRpcReply {
    Result(Box<RawValue>),
    Error(AcpRpcError),
}

// ============================================================================
// Wire Helpers & Classification
// ============================================================================

async fn write_jsonrpc_line<T: Serialize>(stdin: &mut ChildStdin, payload: &T) -> std::io::Result<()> {
    let mut line = serde_json::to_string(payload)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    line.push('\n');
    stdin.write_all(line.as_bytes()).await?;
    stdin.flush().await
}

fn json_id_matches(raw_id: &RawValue, expected: u64) -> bool {
    raw_id.get().trim().parse::<u64>().ok() == Some(expected)
}

async fn read_response_for_id(
    reader: &mut BoundedLineReader<ChildStdout>,
    expected_id: u64,
) -> Result<AcpRpcReply, String> {
    loop {
        match reader.next_line().await {
            Ok(Some(BoundedLine::Complete(bytes))) => {
                let text = String::from_utf8_lossy(&bytes);
                let trimmed = text.trim();
                if trimmed.is_empty() || !trimmed.starts_with('{') {
                    continue;
                }
                let Ok(frame) = serde_json::from_str::<AcpInboundFrame>(trimmed) else {
                    continue;
                };
                if let Some(ref id) = frame.id
                    && json_id_matches(id, expected_id)
                {
                    if let Some(err) = frame.error {
                        return Ok(AcpRpcReply::Error(err));
                    }
                    if let Some(res) = frame.result {
                        return Ok(AcpRpcReply::Result(res));
                    }
                    return Err("ACP JSON-RPC response contained neither result nor error".to_owned());
                }
            }
            Ok(Some(BoundedLine::Truncated { .. })) => {
                return Err("ACP handshake frame exceeded 4 MiB safety ceiling".to_owned());
            }
            Ok(None) => return Err("ACP stdout EOF before response".to_owned()),
            Err(e) => return Err(format!("ACP stdout read failed: {e}")),
        }
    }
}

#[derive(Deserialize)]
struct AcpMetaQuotaEnvelope {
    #[serde(default)]
    quota: Option<AcpMetaQuotaFields>,
    #[serde(rename = "rateLimits", alias = "rate_limits", default)]
    rate_limits: Option<AcpMetaRateLimitsFields>,
}

#[derive(Deserialize)]
struct AcpMetaQuotaFields {
    #[serde(rename = "usagePct", alias = "usedPercent", alias = "usage_pct", default)]
    usage_pct: Option<f64>,
    #[serde(rename = "resetsAtMs", alias = "resetsAt", alias = "resets_at_ms", default)]
    resets_at_ms: Option<i64>,
}

#[derive(Deserialize)]
struct AcpMetaRateLimitsFields {
    #[serde(default)]
    primary: Option<AcpMetaQuotaFields>,
}

fn parse_acp_meta_quota(
    harness: HarnessKind,
    channel_id: &str,
    meta: Option<&RawValue>,
) -> Option<QuotaSample> {
    let raw = meta?;
    let env: AcpMetaQuotaEnvelope = serde_json::from_str(raw.get()).ok()?;
    let q = env
        .quota
        .or_else(|| env.rate_limits.and_then(|r| r.primary))?;
    let pct_raw = q.usage_pct?;
    let usage_pct = if pct_raw.is_finite() {
        pct_raw.clamp(0.0, 100.0) as f32
    } else {
        0.0
    };
    let health = if usage_pct >= 100.0 {
        QuotaHealth::Exhausted
    } else if usage_pct >= 80.0 {
        QuotaHealth::Warning
    } else {
        QuotaHealth::Healthy
    };
    let resets_at_ms = q.resets_at_ms.and_then(|ts| {
        if ts <= 0 {
            None
        } else if ts < 10_000_000_000 {
            ts.checked_mul(1000)
        } else {
            Some(ts)
        }
    });
    Some(QuotaSample {
        harness,
        channel_id: channel_id.to_owned(),
        usage_pct,
        health,
        resets_at_ms,
    })
}

fn parse_discovered_models(
    harness: HarnessKind,
    models: Option<&AcpSessionModels>,
    meta: Option<&RawValue>,
    redactor: &SecretRedactor,
) -> Vec<HarnessModelDescriptor> {
    let mut raw_models: Vec<&AcpAvailableModel> = Vec::new();
    if let Some(m) = models {
        for item in &m.available_models {
            raw_models.push(item);
        }
    }
    let meta_parsed: Option<AcpMetaModelsHint> =
        meta.and_then(|raw| serde_json::from_str::<AcpMetaModelsHint>(raw.get()).ok());
    if raw_models.is_empty()
        && let Some(ref mh) = meta_parsed
    {
        for item in &mh.available_models {
            raw_models.push(item);
        }
    }

    let mut out = Vec::with_capacity(raw_models.len());
    for item in raw_models {
        let canonical = redactor.redact_cow(item.model_id.trim()).into_owned();
        if canonical.is_empty() {
            continue;
        }
        let display = redactor
            .redact_cow(item.name.as_deref().unwrap_or(&canonical).trim())
            .into_owned();
        let mut aliases: Vec<String> = item
            .aliases
            .iter()
            .map(|a| redactor.redact_cow(a.trim()).into_owned())
            .filter(|a| !a.is_empty())
            .collect();
        for derived in derive_dynamic_aliases(&canonical, &display) {
            if !aliases.contains(&derived) {
                aliases.push(derived);
            }
        }
        let supported_efforts = if item.supported_efforts.is_empty() {
            vec![EffortLevel::Low, EffortLevel::Medium, EffortLevel::High]
        } else {
            item.supported_efforts.clone()
        };
        out.push(HarnessModelDescriptor {
            harness,
            canonical_id: canonical,
            display_name: display,
            aliases,
            supported_efforts,
            supports_images: item.supports_images.unwrap_or(true),
        });
    }
    out
}

fn looks_like_auth_expired(code: Option<i64>, text: &str) -> bool {
    if matches!(code, Some(-32001) | Some(401) | Some(-32002)) {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    lower.contains("auth_expired")
        || lower.contains("auth required")
        || lower.contains("unauthenticated")
        || lower.contains("unauthorized")
        || lower.contains("token expired")
        || lower.contains("session expired")
        || lower.contains("not logged in")
        || lower.contains("please login")
        || lower.contains("agy login")
        || lower.contains("droid login")
        || lower.contains("factory login")
        || lower.contains("oauth")
        || lower.contains("login expired")
}

/// Strictly identifies transient upstream/proxy/5xx failures BEFORE rate-limit classification
/// so 502/503/504/overloaded/proxy blips NEVER trigger false `RateLimitExhausted` (`S-20` §一.2).
fn looks_like_transient_network(code: Option<i64>, text: &str) -> bool {
    if matches!(code, Some(502) | Some(503) | Some(504) | Some(-32053)) {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    lower.contains("overloaded")
        || lower.contains("502")
        || lower.contains("503")
        || lower.contains("504")
        || lower.contains("bad gateway")
        || lower.contains("service unavailable")
        || lower.contains("gateway timeout")
        || lower.contains("econnreset")
        || lower.contains("connection reset")
        || lower.contains("etimedout")
        || lower.contains("proxy error")
        || lower.contains("proxy timeout")
}

/// Identifies genuine subscription quota exhaustion after excluding transient 5xx/proxy errors.
fn looks_like_rate_limit_exhausted(code: Option<i64>, text: &str) -> bool {
    if looks_like_transient_network(code, text) {
        return false;
    }
    if matches!(code, Some(429) | Some(-32029)) {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    lower.contains("rate_limit")
        || lower.contains("rate limit")
        || lower.contains("quota exceeded")
        || lower.contains("usage limit")
        || lower.contains("resource_exhausted")
        || lower.contains("429")
}

fn classify_acp_tool_category(kind: Option<&str>, title: &str) -> ToolCategory {
    if let Some(k) = kind {
        match k.trim().to_ascii_lowercase().as_str() {
            "read" | "search" | "fetch" | "think" | "list" | "glob" | "grep" => {
                return ToolCategory::ReadOnly;
            }
            "edit" | "write" | "delete" | "move" | "patch" | "file_edit" => {
                return ToolCategory::FileEdit;
            }
            "execute" | "shell" | "bash" | "terminal" | "command" | "shell_exec" => {
                return ToolCategory::ShellExec;
            }
            "mcp" | "mcp_call" => return ToolCategory::McpCall,
            _ => {}
        }
    }
    let lower = title.to_ascii_lowercase();
    if lower.contains("edit") || lower.contains("write") || lower.contains("patch") {
        ToolCategory::FileEdit
    } else if lower.contains("shell")
        || lower.contains("bash")
        || lower.contains("exec")
        || lower.contains("run ")
        || lower.contains("command")
    {
        ToolCategory::ShellExec
    } else if lower.contains("mcp") {
        ToolCategory::McpCall
    } else {
        ToolCategory::ReadOnly
    }
}

fn extract_tool_input_summary(
    raw_input: Option<&RawValue>,
    title: &str,
    category: ToolCategory,
) -> (Option<String>, Option<String>, String) {
    let parsed = raw_input.and_then(|r| serde_json::from_str::<AcpToolInputFields>(r.get()).ok());
    let command = parsed
        .as_ref()
        .and_then(|p| p.command.clone().or_else(|| p.cmd.clone()));
    let path = parsed
        .as_ref()
        .and_then(|p| p.file_path.clone().or_else(|| p.path.clone()));
    let summary = match category {
        ToolCategory::ShellExec => command.clone().unwrap_or_else(|| title.to_owned()),
        ToolCategory::FileEdit => path.clone().unwrap_or_else(|| title.to_owned()),
        _ => path
            .clone()
            .or_else(|| command.clone())
            .unwrap_or_else(|| title.to_owned()),
    };
    (command, path, summary)
}

fn build_prompt_blocks(
    spec: &TurnSpec,
    override_text: Option<&str>,
    include_attachments: bool,
) -> Vec<AcpPromptContentBlock> {
    let mut blocks = Vec::new();
    let full_text = if let Some(steer_text) = override_text {
        steer_text.to_owned()
    } else {
        match spec.expanded_context.as_deref() {
            Some(ctx) if !ctx.trim().is_empty() => format!("{ctx}\n\n{}", spec.prompt),
            _ => spec.prompt.clone(),
        }
    };
    blocks.push(AcpPromptContentBlock::Text { text: full_text });

    if include_attachments {
        for img in &spec.image_attachments {
            blocks.push(encode_acp_image_block(img, &spec.worktree_path));
        }
    }
    blocks
}

fn encode_acp_image_block(img: &TurnImageAttachment, worktree: &Path) -> AcpPromptContentBlock {
    let encoded = base64::engine::general_purpose::STANDARD.encode(&img.bytes);
    let abs = worktree.join(&img.rel_path);
    AcpPromptContentBlock::Image {
        mime_type: img.mime.clone(),
        data: encoded,
        uri: Some(format!("file://{}", abs.to_string_lossy())),
    }
}

fn choose_permission_option(options: &[AcpPermissionOption], allow: bool, always: bool) -> Option<String> {
    if allow {
        if always
            && let Some(opt) = options
                .iter()
                .find(|o| o.kind.as_deref() == Some("allow_always"))
        {
            return Some(opt.option_id.clone());
        }
        options
            .iter()
            .find(|o| o.kind.as_deref() == Some("allow_once"))
            .or_else(|| {
                options
                    .iter()
                    .find(|o| o.kind.as_deref() == Some("allow_always"))
            })
            .or_else(|| options.first())
            .map(|o| o.option_id.clone())
    } else {
        options
            .iter()
            .find(|o| o.kind.as_deref() == Some("reject_once"))
            .or_else(|| {
                options
                    .iter()
                    .find(|o| o.kind.as_deref() == Some("reject_always"))
            })
            .map(|o| o.option_id.clone())
    }
}

// ============================================================================
// Live ACP Process & Turn Runtime State
// ============================================================================

struct LiveAcpProcess {
    child: Child,
    stdin: ChildStdin,
    reader: BoundedLineReader<ChildStdout>,
    guard: Arc<dyn ProcessTreeGuard>,
    stderr_handle: tokio::task::JoinHandle<String>,
    session_id: String,
    preserved_meta: Option<Box<RawValue>>,
    next_req_id: u64,
}

impl LiveAcpProcess {
    async fn shutdown(mut self) -> String {
        drop(self.stdin);
        terminate_guard_async(Arc::clone(&self.guard)).await;
        let _ = self.child.wait().await;
        self.stderr_handle.await.unwrap_or_default()
    }
}

struct ActiveToolTrack {
    category: ToolCategory,
    started_at: Instant,
    output_bytes: usize,
    truncated: bool,
    command: Option<String>,
    rel_path: Option<String>,
}

struct PendingSoftPreempt {
    text: String,
    waiting_call_id: String,
    deadline: tokio::time::Instant,
}

struct AcpTurnRuntime {
    started_at: Instant,
    thinking_open: bool,
    thinking_lines: u32,
    thinking_started_at: Option<Instant>,
    message_buf: String,
    message_started_at: Option<Instant>,
    active_tools: HashMap<String, ActiveToolTrack>,
    in_flight_mutating_tool: Option<String>,
    pending_soft_preempt: Option<PendingSoftPreempt>,
    live_trust_rules: Vec<SessionTrustRule>,
    total_token_in: u64,
    total_token_out: u64,
}

impl AcpTurnRuntime {
    fn new(trust_rules: Vec<SessionTrustRule>) -> Self {
        Self {
            started_at: Instant::now(),
            thinking_open: false,
            thinking_lines: 0,
            thinking_started_at: None,
            message_buf: String::new(),
            message_started_at: None,
            active_tools: HashMap::new(),
            in_flight_mutating_tool: None,
            pending_soft_preempt: None,
            live_trust_rules: trust_rules,
            total_token_in: 0,
            total_token_out: 0,
        }
    }
}

impl AgyAcpAdapter {
    async fn spawn_and_handshake(
        &self,
        binary: &Path,
        spec: &TurnSpec,
        resume_session_id: Option<&str>,
        sink: &EventSink,
        cancel: &AdapterCancelToken,
    ) -> Result<LiveAcpProcess, TurnOutcome> {
        let mut cmd = Command::new(binary);
        cmd.args(self.config.acp_args)
            .current_dir(&spec.worktree_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("NO_COLOR", "1")
            .kill_on_drop(true);
        if let Some(ref home) = self.config.home_dir {
            cmd.env("HOME", home);
            cmd.env("USERPROFILE", home);
        }
        for (k, v) in &self.config.extra_env {
            cmd.env(k, v);
        }
        if let Some(ch_dir) = crate::harness::resolve_channel_config_dir(
            self.config.harness_kind,
            &spec.channel_id,
            &self.config.channel_dirs,
            self.config.home_dir.as_deref(),
        ) {
            cmd.env(env_var_for_harness(self.config.harness_kind), ch_dir);
        }
        configure_tokio_command_process_group(&mut cmd);

        let preserved_resume_id = resume_session_id.map(str::to_owned);
        let handshake_started = Instant::now();
        let harness_kind = self.config.harness_kind;
        let display_name = self.display_harness_name();
        let mut child = cmd.spawn().map_err(|e| {
            let mut err = AppError::from_code(
                ErrorCode::HarnessNotInstalled,
                Some(spec.host_id.clone()),
                Some(harness_kind),
            )
            .with_summary(format!("无法启动 {display_name} 进程：{e}"));
            redact_app_error(&mut err, &self.redactor);
            TurnOutcome::Failed {
                category: TurnErrorCategory::ProcessCrashed,
                error: err,
                retryable: true,
                external_thread_id: preserved_resume_id.clone(),
            }
        })?;

        let guard_box = match create_native_process_tree_guard(self.config.pids_dir.clone()) {
            Ok(g) => g,
            Err(e) => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                let mut err = AppError::from_code(
                    ErrorCode::TurnExecutionFailed,
                    Some(spec.host_id.clone()),
                    Some(harness_kind),
                )
                .with_summary(format!("创建 ProcessTreeGuard 失败：{e}"));
                redact_app_error(&mut err, &self.redactor);
                return Err(TurnOutcome::Failed {
                    category: TurnErrorCategory::ProcessCrashed,
                    error: err,
                    retryable: true,
                    external_thread_id: preserved_resume_id.clone(),
                });
            }
        };
        let guard: Arc<dyn ProcessTreeGuard> = Arc::from(guard_box);
        if let Some(pid) = child.id()
            && let Err(attach_err) = guard.attach(pid)
        {
            let _ = child.kill().await;
            let _ = child.wait().await;
            let mut err = AppError::from_code(
                ErrorCode::TurnExecutionFailed,
                Some(spec.host_id.clone()),
                Some(harness_kind),
            )
            .with_summary(format!("绑定 ProcessTreeGuard 失败：{attach_err}"));
            redact_app_error(&mut err, &self.redactor);
            return Err(TurnOutcome::Failed {
                category: TurnErrorCategory::ProcessCrashed,
                error: err,
                retryable: true,
                external_thread_id: preserved_resume_id.clone(),
            });
        }

        let Some(mut stdin) = child.stdin.take() else {
            terminate_guard_async(Arc::clone(&guard)).await;
            let _ = child.wait().await;
            return Err(TurnOutcome::Failed {
                category: TurnErrorCategory::ProcessCrashed,
                error: AppError::from_code(
                    ErrorCode::TurnExecutionFailed,
                    Some(spec.host_id.clone()),
                    Some(harness_kind),
                ),
                retryable: true,
                external_thread_id: preserved_resume_id.clone(),
            });
        };
        let Some(stdout) = child.stdout.take() else {
            drop(stdin);
            terminate_guard_async(Arc::clone(&guard)).await;
            let _ = child.wait().await;
            return Err(TurnOutcome::Failed {
                category: TurnErrorCategory::ProcessCrashed,
                error: AppError::from_code(
                    ErrorCode::TurnExecutionFailed,
                    Some(spec.host_id.clone()),
                    Some(harness_kind),
                ),
                retryable: true,
                external_thread_id: preserved_resume_id.clone(),
            });
        };
        let stderr = child.stderr.take();
        let stderr_handle = tokio::spawn(async move {
            let Some(mut err_stream) = stderr else {
                return String::new();
            };
            let mut buf = [0u8; 4096];
            let mut tail = Vec::new();
            while let Ok(n) = err_stream.read(&mut buf).await {
                if n == 0 {
                    break;
                }
                tail.extend_from_slice(&buf[..n]);
                if tail.len() > MAX_STDERR_TAIL_BYTES {
                    let excess = tail.len() - MAX_STDERR_TAIL_BYTES;
                    tail.drain(..excess);
                }
            }
            String::from_utf8_lossy(&tail).into_owned()
        });

        let mut reader = BoundedLineReader::new(stdout, self.config.max_line_bytes);
        let mut next_req_id: u64 = 1;

        let handshake_fut = async {
            // 1. Standard JSON-RPC 2.0 `initialize`
            let init_id = next_req_id;
            next_req_id += 1;
            let init_req = JsonRpcRequest {
                jsonrpc: "2.0",
                id: init_id,
                method: "initialize",
                params: AcpInitParams {
                    protocol_version: 1,
                    client_capabilities: AcpClientCapabilities {},
                    client_info: AcpClientInfo {
                        name: "cc-agent-rs",
                        version: env!("CARGO_PKG_VERSION"),
                    },
                    meta: None,
                },
            };
            write_jsonrpc_line(&mut stdin, &init_req)
                .await
                .map_err(|e| format!("write initialize: {e}"))?;
            let init_reply = read_response_for_id(&mut reader, init_id).await?;
            let init_raw = match init_reply {
                AcpRpcReply::Result(raw) => raw,
                AcpRpcReply::Error(rpc_err) => {
                    return Err(format!("RPC_ERR:{}:{}", rpc_err.code, rpc_err.message));
                }
            };
            // Validate official ACP 1.26 schema compatibility while preserving `_meta` losslessly
            let _schema_check =
                serde_json::from_str::<AcpV1InitializeResponse>(init_raw.get()).ok();
            let init_ext: AcpExtensibleInitResult = serde_json::from_str(init_raw.get())
                .map_err(|e| format!("decode initialize result: {e}"))?;
            let _agent_summary = init_ext.agent_info.as_ref().and_then(|a| {
                a.name
                    .as_deref()
                    .map(|n| format!("{n} {}", a.version.as_deref().unwrap_or("")))
            });
            let mut preserved_meta = init_ext.meta;

            // 2. `session/load` (if resuming an anchor) or `session/new`
            let cwd_str = spec.worktree_path.to_string_lossy().into_owned();
            let mut session_res: Option<AcpSessionNewResult> = None;
            let mut active_session_id = String::new();

            if let Some(existing_sid) = resume_session_id.filter(|s| !s.trim().is_empty()) {
                let load_id = next_req_id;
                next_req_id += 1;
                let load_req = JsonRpcRequest {
                    jsonrpc: "2.0",
                    id: load_id,
                    method: "session/load",
                    params: AcpSessionLoadParams {
                        session_id: existing_sid.to_owned(),
                        cwd: cwd_str.clone(),
                        mcp_servers: spec
                            .mcp_stdio
                            .as_ref()
                            .map(|cfg| vec![AcpMcpServerEntry::from_spec(cfg)])
                            .unwrap_or_default(),
                        meta: preserved_meta.clone(),
                    },
                };
                write_jsonrpc_line(&mut stdin, &load_req)
                    .await
                    .map_err(|e| format!("write session/load: {e}"))?;
                match read_response_for_id(&mut reader, load_id).await? {
                    AcpRpcReply::Result(raw) => {
                        let parsed = serde_json::from_str::<AcpSessionNewResult>(raw.get())
                            .unwrap_or(AcpSessionNewResult {
                                session_id: Some(existing_sid.to_owned()),
                                models: None,
                                meta: None,
                            });
                        active_session_id = parsed
                            .session_id
                            .clone()
                            .unwrap_or_else(|| existing_sid.to_owned());
                        if parsed.meta.is_some() {
                            preserved_meta = parsed.meta.clone();
                        }
                        session_res = Some(parsed);
                    }
                    AcpRpcReply::Error(rpc_err) => {
                        if looks_like_auth_expired(Some(rpc_err.code), &rpc_err.message) {
                            return Err(format!("RPC_ERR:{}:{}", rpc_err.code, rpc_err.message));
                        }
                        // Session not found on disk: fall back cleanly to `session/new`
                    }
                }
            }

            if session_res.is_none() {
                let new_id = next_req_id;
                next_req_id += 1;
                let new_req = JsonRpcRequest {
                    jsonrpc: "2.0",
                    id: new_id,
                    method: "session/new",
                    params: AcpSessionNewParams {
                        cwd: cwd_str,
                        mcp_servers: spec
                            .mcp_stdio
                            .as_ref()
                            .map(|cfg| vec![AcpMcpServerEntry::from_spec(cfg)])
                            .unwrap_or_default(),
                        meta: preserved_meta.clone(),
                    },
                };
                write_jsonrpc_line(&mut stdin, &new_req)
                    .await
                    .map_err(|e| format!("write session/new: {e}"))?;
                match read_response_for_id(&mut reader, new_id).await? {
                    AcpRpcReply::Result(raw) => {
                        let parsed: AcpSessionNewResult = serde_json::from_str(raw.get())
                            .map_err(|e| format!("decode session/new: {e}"))?;
                        active_session_id = parsed
                            .session_id
                            .clone()
                            .filter(|s| !s.trim().is_empty())
                            .ok_or_else(|| "session/new missing sessionId".to_owned())?;
                        if parsed.meta.is_some() {
                            preserved_meta = parsed.meta.clone();
                        }
                        session_res = Some(parsed);
                    }
                    AcpRpcReply::Error(rpc_err) => {
                        return Err(format!("RPC_ERR:{}:{}", rpc_err.code, rpc_err.message));
                    }
                }
            }

            // 3. Bidirectional dynamic model alias normalization & optional `session/set_model`
            if let Some(ref res) = session_res {
                let discovered = parse_discovered_models(
                    harness_kind,
                    res.models.as_ref(),
                    res.meta.as_deref(),
                    &self.redactor,
                );
                let normalized_model = match harness_kind {
                    HarnessKind::Droid => {
                        let fallback = if discovered.is_empty() {
                            crate::droid_acp::default_droid_fallback_models()
                        } else {
                            discovered
                        };
                        crate::droid_acp::normalize_droid_model_id(&spec.triple.model_id, &fallback)
                    }
                    _ => normalize_agy_model_id(&spec.triple.model_id, &discovered),
                };
                let current_model = res
                    .models
                    .as_ref()
                    .and_then(|m| m.current_model_id.as_deref())
                    .unwrap_or("");
                if !normalized_model.is_empty() && current_model != normalized_model {
                    let set_id = next_req_id;
                    next_req_id += 1;
                    let set_req = JsonRpcRequest {
                        jsonrpc: "2.0",
                        id: set_id,
                        method: "session/set_model",
                        params: AcpSetModelParams {
                            session_id: active_session_id.clone(),
                            model_id: normalized_model,
                            meta: preserved_meta.clone(),
                        },
                    };
                    if write_jsonrpc_line(&mut stdin, &set_req).await.is_ok() {
                        // Ignore `-32601` Method Not Found if upstream ACP agent does not implement set_model
                        let _ = read_response_for_id(&mut reader, set_id).await;
                    }
                }
            }

            Ok::<(String, Option<Box<RawValue>>, u64), String>((
                active_session_id,
                preserved_meta,
                next_req_id,
            ))
        };

        let handshake_outcome = tokio::select! {
            biased;
            _ = cancel.cancelled() => None,
            res = tokio::time::timeout(self.config.boot_timeout, handshake_fut) => Some(res),
        };

        match handshake_outcome {
            None => {
                drop(stdin);
                terminate_guard_async(Arc::clone(&guard)).await;
                let _ = child.wait().await;
                let _ = stderr_handle.await;
                Err(TurnOutcome::Interrupted {
                    duration_ms: handshake_started.elapsed().as_millis() as u64,
                })
            }
            Some(Ok(Ok((session_id, preserved_meta, next_id)))) => Ok(LiveAcpProcess {
                child,
                stdin,
                reader,
                guard,
                stderr_handle,
                session_id,
                preserved_meta,
                next_req_id: next_id,
            }),
            Some(Ok(Err(detail))) => {
                drop(stdin);
                terminate_guard_async(Arc::clone(&guard)).await;
                let _ = child.wait().await;
                let stderr_tail = stderr_handle.await.unwrap_or_default();
                let combined = format!("{detail}\n{stderr_tail}");
                let code_opt = detail
                    .strip_prefix("RPC_ERR:")
                    .and_then(|s| s.split(':').next())
                    .and_then(|n| n.parse::<i64>().ok());
                if looks_like_auth_expired(code_opt, &combined) {
                    let mut err = AppError::from_code(
                        ErrorCode::HarnessAuthExpired,
                        Some(spec.host_id.clone()),
                        Some(harness_kind),
                    );
                    redact_app_error(&mut err, &self.redactor);
                    Err(TurnOutcome::Failed {
                        category: TurnErrorCategory::AuthExpired,
                        error: err,
                        retryable: true,
                        external_thread_id: preserved_resume_id,
                    })
                } else if looks_like_transient_network(code_opt, &combined) {
                    let mut err = AppError::from_code(
                        ErrorCode::TurnExecutionFailed,
                        Some(spec.host_id.clone()),
                        Some(harness_kind),
                    )
                    .with_summary(format!("{display_name} 上游或代理瞬时波动：{detail}"));
                    redact_app_error(&mut err, &self.redactor);
                    Err(TurnOutcome::Failed {
                        category: TurnErrorCategory::TransientNetwork,
                        error: err,
                        retryable: true,
                        external_thread_id: preserved_resume_id,
                    })
                } else if looks_like_rate_limit_exhausted(code_opt, &combined) {
                    let norm_ch = if spec.channel_id.trim().is_empty() {
                        "default".to_owned()
                    } else {
                        spec.channel_id.trim().to_owned()
                    };
                    self.emit_redacted(
                        sink,
                        DomainEvent::QuotaUpdated {
                            harness: harness_kind,
                            channel_id: norm_ch,
                            usage_pct: 100.0,
                            health: QuotaHealth::Exhausted,
                            resets_at_ms: None,
                        },
                    )
                    .await;
                    let mut err = AppError::from_code(
                        ErrorCode::RateLimitExhausted,
                        Some(spec.host_id.clone()),
                        Some(harness_kind),
                    );
                    redact_app_error(&mut err, &self.redactor);
                    Err(TurnOutcome::Failed {
                        category: TurnErrorCategory::RateLimitExhausted,
                        error: err,
                        retryable: false,
                        external_thread_id: preserved_resume_id,
                    })
                } else {
                    let mut err = AppError::from_code(
                        ErrorCode::TurnExecutionFailed,
                        Some(spec.host_id.clone()),
                        Some(harness_kind),
                    )
                    .with_summary(format!("{display_name} 初始化失败：{detail}"));
                    redact_app_error(&mut err, &self.redactor);
                    Err(TurnOutcome::Failed {
                        category: TurnErrorCategory::ProcessCrashed,
                        error: err,
                        retryable: true,
                        external_thread_id: preserved_resume_id,
                    })
                }
            }
            Some(Err(_)) => {
                drop(stdin);
                terminate_guard_async(Arc::clone(&guard)).await;
                let _ = child.wait().await;
                let _ = stderr_handle.await;
                let mut err = AppError::from_code(
                    ErrorCode::HarnessBootTimeout,
                    Some(spec.host_id.clone()),
                    Some(harness_kind),
                );
                if harness_kind == HarnessKind::Droid {
                    err = err.with_summary(
                        "执行器启动超时（已超 15s 冷启动预算），本地工作区未受影响",
                    );
                }
                redact_app_error(&mut err, &self.redactor);
                Err(TurnOutcome::Failed {
                    category: TurnErrorCategory::BootTimeout,
                    error: err,
                    retryable: true,
                    external_thread_id: preserved_resume_id,
                })
            }
        }
    }

    async fn flush_open_thinking(&self, sink: &EventSink, rt: &mut AcpTurnRuntime) {
        if rt.thinking_open {
            rt.thinking_open = false;
            let dur = rt
                .thinking_started_at
                .take()
                .map(|t| t.elapsed().as_millis() as u64)
                .unwrap_or(0);
            self.emit_redacted(
                sink,
                DomainEvent::ThinkingCompleted {
                    summary_lines: rt.thinking_lines.max(1),
                    duration_ms: dur,
                },
            )
            .await;
            rt.thinking_lines = 0;
        }
    }

    async fn flush_open_message(&self, sink: &EventSink, rt: &mut AcpTurnRuntime) {
        if !rt.message_buf.is_empty() {
            let full_text = std::mem::take(&mut rt.message_buf);
            let secs = rt
                .message_started_at
                .take()
                .map(|t| t.elapsed().as_secs_f32().max(0.05))
                .unwrap_or(0.2);
            let est_tokens = (full_text.chars().count() as f32 / 3.5).max(1.0);
            self.emit_redacted(
                sink,
                DomainEvent::MessageCompleted {
                    full_text,
                    tps: est_tokens / secs,
                },
            )
            .await;
        }
    }

    async fn handle_session_update(
        &self,
        params: AcpSessionUpdateParams,
        sink: &EventSink,
        rt: &mut AcpTurnRuntime,
    ) -> Option<String> {
        let mut settled_mutating_call_id: Option<String> = None;
        let u = params.update;
        match u.session_update.as_str() {
            "agent_thought_chunk" => {
                let text = u
                    .content
                    .as_deref()
                    .and_then(|r| serde_json::from_str::<AcpContentChunk>(r.get()).ok())
                    .and_then(|c| c.text);
                if let Some(text) = text
                    && !text.is_empty()
                {
                    if !rt.thinking_open {
                        rt.thinking_open = true;
                        rt.thinking_started_at = Some(Instant::now());
                    }
                    rt.thinking_lines = rt
                        .thinking_lines
                        .saturating_add(text.lines().count().max(1) as u32);
                    self.emit_redacted(sink, DomainEvent::ThinkingDelta { text })
                        .await;
                }
            }
            "agent_message_chunk" => {
                let text = u
                    .content
                    .as_deref()
                    .and_then(|r| serde_json::from_str::<AcpContentChunk>(r.get()).ok())
                    .and_then(|c| c.text);
                if let Some(text) = text
                    && !text.is_empty()
                {
                    self.flush_open_thinking(sink, rt).await;
                    if rt.message_started_at.is_none() {
                        rt.message_started_at = Some(Instant::now());
                    }
                    rt.message_buf.push_str(&text);
                    self.emit_redacted(sink, DomainEvent::MessageDelta { text })
                        .await;
                }
            }
            "tool_call" => {
                self.flush_open_thinking(sink, rt).await;
                let title = u.title.unwrap_or_default();
                let call_id = if u.tool_call_id.trim().is_empty() {
                    format!("acp-tool-{}", rt.active_tools.len() + 1)
                } else {
                    u.tool_call_id
                };
                let category = classify_acp_tool_category(u.kind.as_deref(), &title);
                let (cmd, path, summary) =
                    extract_tool_input_summary(u.raw_input.as_deref(), &title, category);
                let is_mutating = matches!(category, ToolCategory::FileEdit | ToolCategory::ShellExec);
                if !rt.active_tools.contains_key(&call_id) {
                    rt.active_tools.insert(
                        call_id.clone(),
                        ActiveToolTrack {
                            category,
                            started_at: Instant::now(),
                            output_bytes: 0,
                            truncated: false,
                            command: cmd.filter(|s| !s.trim().is_empty()),
                            rel_path: path.clone(),
                        },
                    );
                    if is_mutating {
                        rt.in_flight_mutating_tool = Some(call_id.clone());
                    }
                    self.emit_redacted(
                        sink,
                        DomainEvent::ToolCallStarted {
                            call_id: call_id.clone(),
                            category,
                            title: if title.is_empty() {
                                "Tool".to_owned()
                            } else {
                                title
                            },
                            summary,
                        },
                    )
                    .await;
                }
                let content: Vec<AcpToolContentItem> = u
                    .content
                    .as_deref()
                    .and_then(|r| serde_json::from_str(r.get()).ok())
                    .unwrap_or_default();
                self.emit_tool_content_chunks(&call_id, &content, sink, rt)
                    .await;
                if let Some(st) = u.status.as_deref()
                    && is_terminal_tool_status(st)
                {
                    settled_mutating_call_id =
                        self.finish_tool_call(&call_id, st, None, sink, rt).await;
                }
            }
            "tool_call_update" => {
                let tool_call_id = u.tool_call_id;
                if !rt.active_tools.contains_key(&tool_call_id) && !tool_call_id.is_empty() {
                    let t = u.title.unwrap_or_else(|| "Tool".to_owned());
                    let category = classify_acp_tool_category(u.kind.as_deref(), &t);
                    let (cmd, path, summary) =
                        extract_tool_input_summary(u.raw_input.as_deref(), &t, category);
                    if matches!(category, ToolCategory::FileEdit | ToolCategory::ShellExec) {
                        rt.in_flight_mutating_tool = Some(tool_call_id.clone());
                    }
                    rt.active_tools.insert(
                        tool_call_id.clone(),
                        ActiveToolTrack {
                            category,
                            started_at: Instant::now(),
                            output_bytes: 0,
                            truncated: false,
                            rel_path: path,
                            command: cmd,
                        },
                    );
                    self.emit_redacted(
                        sink,
                        DomainEvent::ToolCallStarted {
                            call_id: tool_call_id.clone(),
                            category,
                            title: t,
                            summary,
                        },
                    )
                    .await;
                }
                let content: Vec<AcpToolContentItem> = u
                    .content
                    .as_deref()
                    .and_then(|r| serde_json::from_str(r.get()).ok())
                    .unwrap_or_default();
                self.emit_tool_content_chunks(&tool_call_id, &content, sink, rt)
                    .await;
                let parsed_out = u
                    .raw_output
                    .as_deref()
                    .and_then(|r| serde_json::from_str::<AcpToolOutputFields>(r.get()).ok());
                if let Some(ref out) = parsed_out {
                    let text = out
                        .output
                        .as_deref()
                        .or(out.stdout.as_deref())
                        .or(out.stderr.as_deref());
                    if let Some(chunk) = text
                        && !chunk.is_empty()
                    {
                        self.emit_bounded_tool_delta(&tool_call_id, chunk, sink, rt)
                            .await;
                    }
                }
                if let Some(st) = u.status.as_deref()
                    && is_terminal_tool_status(st)
                {
                    settled_mutating_call_id = self
                        .finish_tool_call(&tool_call_id, st, parsed_out.as_ref(), sink, rt)
                        .await;
                }
            }
            _ => {}
        }
        settled_mutating_call_id
    }

    async fn emit_tool_content_chunks(
        &self,
        call_id: &str,
        items: &[AcpToolContentItem],
        sink: &EventSink,
        rt: &mut AcpTurnRuntime,
    ) {
        for item in items {
            if let Some(ref path) = item.path {
                if let Some(track) = rt.active_tools.get_mut(call_id)
                    && track.rel_path.is_none()
                {
                    track.rel_path = Some(path.clone());
                }
                if item.new_text.is_some() || item.old_text.is_some() {
                    let add = item
                        .new_text
                        .as_deref()
                        .map(|s| s.lines().count() as u32)
                        .unwrap_or(0);
                    let del = item
                        .old_text
                        .as_deref()
                        .map(|s| s.lines().count() as u32)
                        .unwrap_or(0);
                    self.emit_redacted(
                        sink,
                        DomainEvent::FileEdited {
                            rel_path: path.clone(),
                            additions: add,
                            deletions: del,
                        },
                    )
                    .await;
                }
            }
            let chunk = item
                .text
                .as_deref()
                .or_else(|| item.content.as_ref().and_then(|c| c.text.as_deref()));
            if let Some(txt) = chunk
                && !txt.is_empty()
            {
                self.emit_bounded_tool_delta(call_id, txt, sink, rt).await;
            }
        }
    }

    async fn emit_bounded_tool_delta(
        &self,
        call_id: &str,
        raw_chunk: &str,
        sink: &EventSink,
        rt: &mut AcpTurnRuntime,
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

    async fn finish_tool_call(
        &self,
        call_id: &str,
        status: &str,
        parsed_out: Option<&AcpToolOutputFields>,
        sink: &EventSink,
        rt: &mut AcpTurnRuntime,
    ) -> Option<String> {
        let track = rt.active_tools.remove(call_id);
        let ok = matches!(
            status.trim().to_ascii_lowercase().as_str(),
            "completed" | "success" | "succeeded" | "ok"
        );
        let (duration_ms, truncated, was_mutating, rel_path, cat) = match track {
            Some(t) => (
                t.started_at.elapsed().as_millis() as u64,
                t.truncated,
                matches!(t.category, ToolCategory::FileEdit | ToolCategory::ShellExec),
                t.rel_path,
                t.category,
            ),
            None => (0, false, false, None, ToolCategory::ReadOnly),
        };
        if cat == ToolCategory::FileEdit
            && ok
            && let Some(path) = rel_path
            && let Some(out) = parsed_out
            && (out.additions.is_some() || out.deletions.is_some())
        {
            self.emit_redacted(
                sink,
                DomainEvent::FileEdited {
                    rel_path: path,
                    additions: out.additions.unwrap_or(0),
                    deletions: out.deletions.unwrap_or(0),
                },
            )
            .await;
        }
        self.emit_redacted(
            sink,
            DomainEvent::ToolCallCompleted {
                call_id: call_id.to_owned(),
                ok,
                duration_ms,
                exit_code: parsed_out.and_then(|o| o.exit_code).or(if ok {
                    Some(0)
                } else {
                    Some(1)
                }),
                output_truncated: truncated,
            },
        )
        .await;

        if rt.in_flight_mutating_tool.as_deref() == Some(call_id) {
            rt.in_flight_mutating_tool = rt
                .active_tools
                .iter()
                .find(|(_, t)| matches!(t.category, ToolCategory::FileEdit | ToolCategory::ShellExec))
                .map(|(id, _)| id.clone());
        }
        if was_mutating {
            Some(call_id.to_owned())
        } else {
            None
        }
    }

    async fn handle_reverse_permission_request(
        &self,
        req_id: Box<RawValue>,
        params: AcpPermissionRequestParams,
        spec: &TurnSpec,
        proc: &mut LiveAcpProcess,
        io: (&EventSink, &AdapterCancelToken),
        rt: &mut AcpTurnRuntime,
    ) -> Result<Option<TurnOutcome>, String> {
        let (sink, cancel) = io;
        let session_id = proc.session_id.as_str();
        let stdin = &mut proc.stdin;
        let tool_call = params.tool_call.as_ref();
        let call_id = tool_call
            .and_then(|tc| tc.tool_call_id.clone())
            .unwrap_or_else(|| "acp-perm-tool".to_owned());
        let title = tool_call
            .and_then(|tc| tc.title.clone())
            .unwrap_or_else(|| "Tool".to_owned());
        let category = classify_acp_tool_category(
            tool_call.and_then(|tc| tc.kind.as_deref()),
            &title,
        );
        let (raw_cmd_opt, path_opt, _summary) = extract_tool_input_summary(
            tool_call.and_then(|tc| tc.raw_input.as_deref()),
            &title,
            category,
        );
        let cmd_opt = raw_cmd_opt
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                rt.active_tools
                    .get(&call_id)
                    .and_then(|t| t.command.clone())
            });
        let resolved_path = path_opt.or_else(|| {
            tool_call
                .and_then(|tc| tc.locations.first())
                .and_then(|loc| loc.path.clone())
        });

        // Layer 0 Constitutional Safety Guard (UNBYPASSABLE even in FullAuto, `FD-3` §3.1)
        if category == ToolCategory::ShellExec || cmd_opt.is_some() {
            let cmd_text = cmd_opt.as_deref().unwrap_or(&title);
            if let SafetyVerdict::Block {
                decoded_preview,
                reason_code,
                ..
            } = self.config.safety_guard.evaluate(cmd_text)
            {
                let reject_payload = build_permission_response(
                    req_id,
                    &params.options,
                    false,
                    false,
                    params.meta,
                );
                let _ = write_jsonrpc_line(stdin, &reject_payload).await;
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
                    Some(self.config.harness_kind),
                )
                .with_summary(format!(
                    "系统安全护栏已硬拦截高危系统命令（即使在 full_auto 模式下亦不可执行）：{decoded_preview}"
                ));
                redact_app_error(&mut err, &self.redactor);
                return Ok(Some(TurnOutcome::Failed {
                    category: TurnErrorCategory::GuardBlocked,
                    error: err,
                    retryable: false,
                    external_thread_id: Some(session_id.to_owned()),
                }));
            }
        }

        // Layer 1 & 2 permission adjudication
        let allow: bool;
        let mut allow_always = false;

        match spec.permission_level {
            PermissionLevel::ReadOnly => {
                allow = category == ToolCategory::ReadOnly;
            }
            PermissionLevel::FullAuto => {
                // Fail-closed: if a shell command permission request provides neither a command
                // payload nor a non-generic title to inspect with Layer-0, decline it.
                allow = !(category == ToolCategory::ShellExec
                    && cmd_opt.as_deref().is_none_or(|s| s.trim().is_empty())
                    && (title.trim().is_empty() || title == "Tool"));
            }
            PermissionLevel::Supervised => {
                let eval_needs_approval: Option<(RiskLevel, Option<String>)> = match category {
                    ToolCategory::ReadOnly => None,
                    ToolCategory::ShellExec => {
                        let cmd_text = cmd_opt.as_deref().unwrap_or(&title);
                        let verdict = SafeCommandAstEvaluator::evaluate_shell_command(
                            cmd_text,
                            &spec.worktree_path,
                            &spec.worktree_path,
                            &spec.project_safe_commands,
                            &rt.live_trust_rules,
                        );
                        if verdict.auto_allow {
                            None
                        } else {
                            Some((verdict.risk, verdict.session_trust_prefix))
                        }
                    }
                    ToolCategory::FileEdit => {
                        let rel = resolved_path.as_deref().unwrap_or(&title);
                        let verdict = SafeCommandAstEvaluator::evaluate_file_edit_trust(
                            rel,
                            &spec.worktree_path,
                            &rt.live_trust_rules,
                        );
                        if verdict.auto_allow {
                            None
                        } else {
                            Some((verdict.risk, verdict.session_trust_prefix))
                        }
                    }
                    ToolCategory::McpCall => Some((RiskLevel::Medium, None)),
                };

                if let Some((risk, session_trust_prefix)) = eval_needs_approval {
                    if let Some(ref handler) = spec.approval_handler {
                        let input_json = tool_call
                            .and_then(|tc| tc.raw_input.as_deref())
                            .map(|r| r.get().to_owned())
                            .unwrap_or_else(|| {
                                serde_json::to_string(&AcpFallbackApprovalInput {
                                    title: &title,
                                    command: cmd_opt.as_deref(),
                                    path: resolved_path.as_deref(),
                                })
                                .unwrap_or_else(|_| "{}".to_owned())
                            });
                        let redacted_input = self.redactor.redact_cow(&input_json).into_owned();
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
                                tool_name: self.redactor.redact_cow(&title).into_owned(),
                                input_json: redacted_input,
                                supports_updated_input: false,
                                session_trust_prefix: redacted_trust_prefix,
                                external_thread_id: Some(session_id.to_owned()),
                            }) => outcome,
                        };
                        match outcome {
                            ApprovalWaitOutcome::Approved {
                                added_trust_rule, ..
                            } => {
                                allow = true;
                                if let Some(rule) = added_trust_rule {
                                    allow_always = true;
                                    rt.live_trust_rules.push(rule);
                                }
                            }
                            ApprovalWaitOutcome::Rejected { .. } => {
                                allow = false;
                            }
                            ApprovalWaitOutcome::Hibernated { approval_id } => {
                                return Ok(Some(TurnOutcome::Hibernated {
                                    approval_id,
                                    external_thread_id: Some(session_id.to_owned()),
                                    duration_ms: rt.started_at.elapsed().as_millis() as u64,
                                }));
                            }
                        }
                    } else {
                        allow = false;
                    }
                } else {
                    allow = true;
                }
            }
        }

        let resp = build_permission_response(req_id, &params.options, allow, allow_always, params.meta);
        write_jsonrpc_line(stdin, &resp)
            .await
            .map_err(|e| format!("write permission response: {e}"))?;
        Ok(None)
    }

    async fn execute_prompt_cycle(
        &self,
        proc: &mut LiveAcpProcess,
        spec: &TurnSpec,
        prompt_input: PromptCycleInput<'_>,
        io: &mut PromptCycleIo<'_>,
        rt: &mut AcpTurnRuntime,
    ) -> PromptCycleResult {
        let prompt_text_override = prompt_input.prompt_override;
        let include_attachments = prompt_input.include_attachments;
        let sink = io.sink;
        let steer_rx = &mut *io.steer_rx;
        let cancel = io.cancel;
        let prompt_req_id = proc.next_req_id;
        proc.next_req_id += 1;
        let prompt_req = JsonRpcRequest {
            jsonrpc: "2.0",
            id: prompt_req_id,
            method: "session/prompt",
            params: AcpSessionPromptParams {
                session_id: proc.session_id.clone(),
                prompt: build_prompt_blocks(spec, prompt_text_override, include_attachments),
                meta: proc.preserved_meta.clone(),
            },
        };
        if let Err(e) = write_jsonrpc_line(&mut proc.stdin, &prompt_req).await {
            return PromptCycleResult::Failed(TurnOutcome::Failed {
                category: TurnErrorCategory::ProcessCrashed,
                error: {
                    let mut err = AppError::from_code(
                        ErrorCode::TurnExecutionFailed,
                        Some(spec.host_id.clone()),
                        Some(self.config.harness_kind),
                    )
                    .with_summary(format!("发送 ACP session/prompt 失败：{e}"));
                    redact_app_error(&mut err, &self.redactor);
                    err
                },
                retryable: true,
                external_thread_id: Some(proc.session_id.clone()),
            });
        }

        let mut steer_open = true;
        let mut soft_cancel_sent_for_text: Option<(String, tokio::time::Instant)> = None;

        loop {
            let next_deadline: Option<tokio::time::Instant> =
                if let Some((_, cancel_dl)) = &soft_cancel_sent_for_text {
                    Some(*cancel_dl)
                } else {
                    rt.pending_soft_preempt.as_ref().map(|p| p.deadline)
                };

            tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    return PromptCycleResult::Interrupted;
                }
                _ = async {
                    if let Some(dl) = next_deadline {
                        tokio::time::sleep_until(dl).await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                }, if next_deadline.is_some() => {
                    if let Some((steer_text, _)) = soft_cancel_sent_for_text.take() {
                        // Agent did not acknowledge `session/cancel` within grace -> flush open blocks,
                        // emit final SoftPreempt anchor, and respawn cleanly on same session via `session/load`.
                        self.flush_open_thinking(sink, rt).await;
                        self.flush_open_message(sink, rt).await;
                        self.emit_redacted(
                            sink,
                            DomainEvent::TurnSteered {
                                turn_seq: spec.turn_seq,
                                mode: SteerMode::SoftPreempt,
                                text: steer_text.clone(),
                                waiting_tool_call_id: None,
                            },
                        )
                        .await;
                        return PromptCycleResult::ForceRespawnWithSteer(steer_text);
                    }
                    if let Some(pending) = rt.pending_soft_preempt.take() {
                        // `10 s` SoftPreempt budget expired while mutating tool still in flight -> force kill & resume
                        let _ = self.finish_tool_call(&pending.waiting_call_id, "cancelled", None, sink, rt).await;
                        self.flush_open_thinking(sink, rt).await;
                        self.flush_open_message(sink, rt).await;
                        self.emit_redacted(
                            sink,
                            DomainEvent::TurnSteered {
                                turn_seq: spec.turn_seq,
                                mode: SteerMode::SoftPreempt,
                                text: pending.text.clone(),
                                waiting_tool_call_id: None,
                            },
                        ).await;
                        return PromptCycleResult::ForceRespawnWithSteer(pending.text);
                    }
                }
                maybe_steer = steer_rx.recv(), if steer_open => {
                    match maybe_steer {
                        Some(MidTurnSteerSignal { text, force_preempt }) => {
                            let clean_text = self.redactor.redact_cow(&text).into_owned();
                            if force_preempt {
                                // Race deduplication (`S-17` §4.2 row 1): whenever no mutating tool is waiting
                                // (whether tool already settled into `session/cancel` ack window OR continuation
                                // is already streaming), idempotently ignore late `force_preempt: true`!
                                if rt.pending_soft_preempt.is_none()
                                    && rt.in_flight_mutating_tool.is_none()
                                {
                                    continue;
                                }
                                let effective_text = if clean_text.trim().is_empty() {
                                    rt.pending_soft_preempt
                                        .take()
                                        .map(|p| p.text)
                                        .unwrap_or_default()
                                } else {
                                    rt.pending_soft_preempt = None;
                                    clean_text
                                };
                                if let Some(call_id) = rt.in_flight_mutating_tool.clone() {
                                    let _ = self.finish_tool_call(&call_id, "cancelled", None, sink, rt).await;
                                }
                                self.flush_open_thinking(sink, rt).await;
                                self.flush_open_message(sink, rt).await;
                                self.emit_redacted(
                                    sink,
                                    DomainEvent::TurnSteered {
                                        turn_seq: spec.turn_seq,
                                        mode: SteerMode::SoftPreempt,
                                        text: effective_text.clone(),
                                        waiting_tool_call_id: None,
                                    },
                                ).await;
                                return PromptCycleResult::ForceRespawnWithSteer(effective_text);
                            }

                            // Non-force SoftPreempt: Branch ② (mutating tool in flight) vs Branch ① (immediate cancel)
                            if let Some(active_call_id) = rt.in_flight_mutating_tool.clone() {
                                self.emit_redacted(
                                    sink,
                                    DomainEvent::TurnSteered {
                                        turn_seq: spec.turn_seq,
                                        mode: SteerMode::SoftPreempt,
                                        text: clean_text.clone(),
                                        waiting_tool_call_id: Some(active_call_id.clone()),
                                    },
                                ).await;
                                rt.pending_soft_preempt = Some(PendingSoftPreempt {
                                    text: clean_text,
                                    waiting_call_id: active_call_id,
                                    deadline: tokio::time::Instant::now() + self.config.soft_preempt_wait_budget,
                                });
                            } else if soft_cancel_sent_for_text.is_none() {
                                let cancel_notif = JsonRpcNotification {
                                    jsonrpc: "2.0",
                                    method: "session/cancel",
                                    params: AcpSessionCancelParams {
                                        session_id: proc.session_id.clone(),
                                        meta: proc.preserved_meta.clone(),
                                    },
                                };
                                let _ = write_jsonrpc_line(&mut proc.stdin, &cancel_notif).await;
                                soft_cancel_sent_for_text = Some((
                                    clean_text,
                                    tokio::time::Instant::now() + SOFT_CANCEL_ACK_GRACE,
                                ));
                            }
                        }
                        None => {
                            steer_open = false;
                        }
                    }
                }
                line_res = proc.reader.next_line() => {
                    match line_res {
                        Ok(Some(BoundedLine::Complete(bytes))) => {
                            let text = String::from_utf8_lossy(&bytes);
                            let trimmed = text.trim();
                            if trimmed.is_empty() || !trimmed.starts_with('{') {
                                continue;
                            }
                            let Ok(frame) = serde_json::from_str::<AcpInboundFrame>(trimmed) else {
                                continue;
                            };

                            // 1. Response to active `session/prompt`
                            if let Some(ref id) = frame.id
                                && frame.method.is_none()
                                && json_id_matches(id, prompt_req_id)
                            {
                                if let Some((steer_text, _)) = soft_cancel_sent_for_text.take() {
                                    self.flush_open_thinking(sink, rt).await;
                                    self.flush_open_message(sink, rt).await;
                                    self.emit_redacted(
                                        sink,
                                        DomainEvent::TurnSteered {
                                            turn_seq: spec.turn_seq,
                                            mode: SteerMode::SoftPreempt,
                                            text: steer_text.clone(),
                                            waiting_tool_call_id: None,
                                        },
                                    ).await;
                                    return PromptCycleResult::ContinueSameProcess(steer_text);
                                }
                                if let Some(err) = frame.error {
                                    let combined = format!(
                                        "{} {}",
                                        err.message,
                                        err.data.as_deref().map(|d| d.get()).unwrap_or("")
                                    );
                                    if looks_like_auth_expired(Some(err.code), &combined) {
                                        let mut app_err = AppError::from_code(
                                            ErrorCode::HarnessAuthExpired,
                                            Some(spec.host_id.clone()),
                                            Some(self.config.harness_kind),
                                        );
                                        redact_app_error(&mut app_err, &self.redactor);
                                        return PromptCycleResult::Failed(TurnOutcome::Failed {
                                            category: TurnErrorCategory::AuthExpired,
                                            error: app_err,
                                            retryable: true,
                                            external_thread_id: Some(proc.session_id.clone()),
                                        });
                                    }
                                    if looks_like_transient_network(Some(err.code), &combined) {
                                        let mut app_err = AppError::from_code(
                                            ErrorCode::TurnExecutionFailed,
                                            Some(spec.host_id.clone()),
                                            Some(self.config.harness_kind),
                                        )
                                        .with_summary(err.message);
                                        redact_app_error(&mut app_err, &self.redactor);
                                        return PromptCycleResult::Failed(TurnOutcome::Failed {
                                            category: TurnErrorCategory::TransientNetwork,
                                            error: app_err,
                                            retryable: true,
                                            external_thread_id: Some(proc.session_id.clone()),
                                        });
                                    }
                                    if looks_like_rate_limit_exhausted(Some(err.code), &combined) {
                                        let ch = if spec.channel_id.trim().is_empty() {
                                            "default".to_owned()
                                        } else {
                                            spec.channel_id.trim().to_owned()
                                        };
                                        self.emit_redacted(
                                            sink,
                                            DomainEvent::QuotaUpdated {
                                                harness: self.config.harness_kind,
                                                channel_id: ch,
                                                usage_pct: 100.0,
                                                health: QuotaHealth::Exhausted,
                                                resets_at_ms: None,
                                            },
                                        )
                                        .await;
                                        let mut app_err = AppError::from_code(
                                            ErrorCode::RateLimitExhausted,
                                            Some(spec.host_id.clone()),
                                            Some(self.config.harness_kind),
                                        );
                                        redact_app_error(&mut app_err, &self.redactor);
                                        return PromptCycleResult::Failed(TurnOutcome::Failed {
                                            category: TurnErrorCategory::RateLimitExhausted,
                                            error: app_err,
                                            retryable: false,
                                            external_thread_id: Some(proc.session_id.clone()),
                                        });
                                    }
                                    let mut app_err = AppError::from_code(
                                        ErrorCode::TurnExecutionFailed,
                                        Some(spec.host_id.clone()),
                                        Some(self.config.harness_kind),
                                    )
                                    .with_summary(err.message);
                                    redact_app_error(&mut app_err, &self.redactor);
                                    return PromptCycleResult::Failed(TurnOutcome::Failed {
                                        category: TurnErrorCategory::Other,
                                        error: app_err,
                                        retryable: true,
                                        external_thread_id: Some(proc.session_id.clone()),
                                    });
                                }
                                if let Some(res_raw) = frame.result
                                    && let Ok(parsed) = serde_json::from_str::<AcpPromptResult>(res_raw.get())
                                {
                                    if let Some(u) = parsed.usage {
                                        rt.total_token_in = rt.total_token_in.saturating_add(u.input_tokens);
                                        rt.total_token_out = rt.total_token_out.saturating_add(u.output_tokens);
                                    }
                                    let active_channel = if spec.channel_id.trim().is_empty() {
                                        "default"
                                    } else {
                                        spec.channel_id.trim()
                                    };
                                    if let Some(sample) = parse_acp_meta_quota(
                                        self.config.harness_kind,
                                        active_channel,
                                        parsed.meta.as_deref(),
                                    ) {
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
                                    if parsed.meta.is_some() {
                                        proc.preserved_meta = parsed.meta;
                                    }
                                    let _ = parsed.stop_reason;
                                }
                                self.flush_open_thinking(sink, rt).await;
                                self.flush_open_message(sink, rt).await;
                                // If a SoftPreempt was still pending when the whole prompt naturally finished,
                                // honor it immediately as a continuation on the same session!
                                if let Some(pending) = rt.pending_soft_preempt.take() {
                                    self.emit_redacted(
                                        sink,
                                        DomainEvent::TurnSteered {
                                            turn_seq: spec.turn_seq,
                                            mode: SteerMode::SoftPreempt,
                                            text: pending.text.clone(),
                                            waiting_tool_call_id: None,
                                        },
                                    ).await;
                                    return PromptCycleResult::ContinueSameProcess(pending.text);
                                }
                                return PromptCycleResult::Completed;
                            }

                            // 2. Notification `session/update`
                            if frame.method.as_deref() == Some("session/update")
                                && let Some(ref params_raw) = frame.params
                                && let Ok(update_params) = serde_json::from_str::<AcpSessionUpdateParams>(params_raw.get())
                            {
                                let active_channel = if spec.channel_id.trim().is_empty() {
                                    "default"
                                } else {
                                    spec.channel_id.trim()
                                };
                                if let Some(sample) = parse_acp_meta_quota(
                                    self.config.harness_kind,
                                    active_channel,
                                    update_params._meta.as_deref(),
                                ) {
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
                                let settled = self.handle_session_update(update_params, sink, rt).await;
                                if let Some(settled_id) = settled
                                    && rt.pending_soft_preempt.as_ref().is_some_and(|p| p.waiting_call_id == settled_id)
                                    && let Some(pending) = rt.pending_soft_preempt.take()
                                {
                                    // Tool settled cleanly within 10s budget -> issue soft `session/cancel`
                                    let cancel_notif = JsonRpcNotification {
                                        jsonrpc: "2.0",
                                        method: "session/cancel",
                                        params: AcpSessionCancelParams {
                                            session_id: proc.session_id.clone(),
                                            meta: proc.preserved_meta.clone(),
                                        },
                                    };
                                    let _ = write_jsonrpc_line(&mut proc.stdin, &cancel_notif).await;
                                    soft_cancel_sent_for_text = Some((
                                        pending.text,
                                        tokio::time::Instant::now() + SOFT_CANCEL_ACK_GRACE,
                                    ));
                                }
                                continue;
                            }

                            // 3. Reverse JSON-RPC Request `session/request_permission`
                            if frame.method.as_deref() == Some("session/request_permission")
                                && let Some(req_id) = frame.id
                                && let Some(params_raw) = frame.params
                                && let Ok(perm_params) = serde_json::from_str::<AcpPermissionRequestParams>(params_raw.get())
                            {
                                match self
                                    .handle_reverse_permission_request(
                                        req_id,
                                        perm_params,
                                        spec,
                                        proc,
                                        (sink, cancel),
                                        rt,
                                    )
                                    .await
                                {
                                    Ok(Some(early)) => return PromptCycleResult::EarlyOutcome(early),
                                    Ok(None) => {}
                                    Err(detail) => {
                                        let mut err = AppError::from_code(
                                            ErrorCode::TurnExecutionFailed,
                                            Some(spec.host_id.clone()),
                                            Some(self.config.harness_kind),
                                        )
                                        .with_summary(detail);
                                        redact_app_error(&mut err, &self.redactor);
                                        return PromptCycleResult::Failed(TurnOutcome::Failed {
                                            category: TurnErrorCategory::ProcessCrashed,
                                            error: err,
                                            retryable: true,
                                            external_thread_id: Some(proc.session_id.clone()),
                                        });
                                    }
                                }
                            }
                        }
                        Ok(Some(BoundedLine::Truncated { prefix, .. })) => {
                            let preview_end = prefix.len().min(TRUNCATED_LINE_PREVIEW_BYTES);
                            let mut preview = String::from_utf8_lossy(&prefix[..preview_end]).into_owned();
                            preview.push('\n');
                            preview.push_str(TRUNCATED_OUTPUT_MARKER);
                            if let Some((active_id, track)) = rt.active_tools.iter_mut().next() {
                                track.truncated = true;
                                self.emit_redacted(
                                    sink,
                                    DomainEvent::ToolCallOutputDelta {
                                        call_id: active_id.clone(),
                                        chunk: preview,
                                    },
                                ).await;
                            } else {
                                self.emit_redacted(sink, DomainEvent::MessageDelta { text: preview }).await;
                            }
                        }
                        Ok(None) | Err(_) => {
                            return PromptCycleResult::UnexpectedEof;
                        }
                    }
                }
            }
        }
    }
}

#[derive(Serialize)]
struct AcpFallbackApprovalInput<'a> {
    title: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    command: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<&'a str>,
}

fn build_permission_response(
    id: Box<RawValue>,
    options: &[AcpPermissionOption],
    allow: bool,
    always: bool,
    meta: Option<Box<RawValue>>,
) -> JsonRpcResultResponse<AcpPermissionResponseResult> {
    let outcome = match choose_permission_option(options, allow, always) {
        Some(option_id) => AcpPermissionOutcomePayload::Selected { option_id },
        None => AcpPermissionOutcomePayload::Cancelled,
    };
    JsonRpcResultResponse {
        jsonrpc: "2.0",
        id,
        result: AcpPermissionResponseResult { outcome, meta },
    }
}

fn is_terminal_tool_status(status: &str) -> bool {
    matches!(
        status.trim().to_ascii_lowercase().as_str(),
        "completed" | "success" | "succeeded" | "ok" | "failed" | "error" | "cancelled" | "canceled"
    )
}

struct PromptCycleInput<'a> {
    prompt_override: Option<&'a str>,
    include_attachments: bool,
}

struct PromptCycleIo<'a> {
    sink: &'a EventSink,
    steer_rx: &'a mut SteerReceiver,
    cancel: &'a AdapterCancelToken,
}

enum PromptCycleResult {
    Completed,
    Interrupted,
    EarlyOutcome(TurnOutcome),
    Failed(TurnOutcome),
    ContinueSameProcess(String),
    ForceRespawnWithSteer(String),
    UnexpectedEof,
}

impl HarnessAdapter for AgyAcpAdapter {
    fn kind(&self) -> HarnessKind {
        self.config.harness_kind
    }

    async fn probe_capabilities(&self) -> Result<HarnessCapabilities, AdapterError> {
        let Some(binary) = self.resolve_binary() else {
            return Err(AdapterError::NotInstalled {
                detail: self.not_installed_detail(),
            });
        };

        let mut cmd = Command::new(&binary);
        cmd.arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("NO_COLOR", "1")
            .kill_on_drop(true);
        if let Some(ref home) = self.config.home_dir {
            cmd.env("HOME", home);
            cmd.env("USERPROFILE", home);
        }
        for (k, v) in &self.config.extra_env {
            cmd.env(k, v);
        }

        let version = match tokio::time::timeout(self.config.probe_timeout, cmd.output()).await {
            Ok(Ok(out)) => {
                let raw = format!(
                    "{}\n{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                );
                let scrubbed = self.redactor.redact_cow(&raw);
                extract_semantic_version(&scrubbed).unwrap_or_else(|| "unknown".to_owned())
            }
            _ => "unknown".to_owned(),
        };

        let discovered = self
            .probe_discovered_models()
            .await
            .unwrap_or_else(|_| match self.config.harness_kind {
                HarnessKind::Droid => crate::droid_acp::default_droid_fallback_models(),
                _ => default_agy_fallback_models(),
            });

        Ok(HarnessCapabilities {
            harness: self.config.harness_kind,
            cli_version: version,
            models: discovered.into_iter().map(|m| m.canonical_id).collect(),
            steer_mode: SteerMode::SoftPreempt,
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
                detail: self.not_installed_detail(),
            });
        };

        let mut rt = AcpTurnRuntime::new(spec.session_trust_rules.clone());
        let mut proc = match self
            .spawn_and_handshake(
                &binary,
                &spec,
                spec.external_thread_id.as_deref(),
                &sink,
                &cancel,
            )
            .await
        {
            Ok(p) => p,
            Err(failed_outcome) => return Ok(failed_outcome),
        };

        let mut next_override: Option<String> = None;
        let mut include_attachments = true;

        loop {
            let mut cycle_io = PromptCycleIo {
                sink: &sink,
                steer_rx: &mut steer_rx,
                cancel: &cancel,
            };
            let cycle = self
                .execute_prompt_cycle(
                    &mut proc,
                    &spec,
                    PromptCycleInput {
                        prompt_override: next_override.as_deref(),
                        include_attachments,
                    },
                    &mut cycle_io,
                    &mut rt,
                )
                .await;
            include_attachments = false;

            match cycle {
                PromptCycleResult::Completed => {
                    let ext_id = proc.session_id.clone();
                    let _ = proc.shutdown().await;
                    let total_tokens = rt.total_token_in.saturating_add(rt.total_token_out) as f64;
                    let ctx_pct = ((total_tokens / DEFAULT_AGY_CONTEXT_WINDOW) * 100.0)
                        .clamp(0.0, 100.0) as f32;
                    return Ok(TurnOutcome::Completed {
                        token_in: rt.total_token_in,
                        token_out: rt.total_token_out,
                        context_usage_pct: ctx_pct,
                        duration_ms: rt.started_at.elapsed().as_millis() as u64,
                        external_thread_id: Some(ext_id),
                    });
                }
                PromptCycleResult::Interrupted => {
                    let _ = proc.shutdown().await;
                    return Ok(TurnOutcome::Interrupted {
                        duration_ms: rt.started_at.elapsed().as_millis() as u64,
                    });
                }
                PromptCycleResult::EarlyOutcome(outcome) | PromptCycleResult::Failed(outcome) => {
                    let _ = proc.shutdown().await;
                    return Ok(outcome);
                }
                PromptCycleResult::ContinueSameProcess(steer_text) => {
                    next_override = Some(steer_text);
                }
                PromptCycleResult::ForceRespawnWithSteer(steer_text) => {
                    // Drain any remaining active tool calls from the dying process before respawn
                    // so zombie rows / stale `in_flight_mutating_tool` never leak across `session/load`.
                    let leftover_ids: Vec<String> = rt.active_tools.keys().cloned().collect();
                    for call_id in leftover_ids {
                        let _ = self
                            .finish_tool_call(&call_id, "cancelled", None, &sink, &mut rt)
                            .await;
                    }
                    rt.in_flight_mutating_tool = None;
                    rt.pending_soft_preempt = None;

                    let saved_session_id = proc.session_id.clone();
                    let _ = proc.shutdown().await;
                    proc = match self
                        .spawn_and_handshake(
                            &binary,
                            &spec,
                            Some(&saved_session_id),
                            &sink,
                            &cancel,
                        )
                        .await
                    {
                        Ok(p) => p,
                        Err(failed_outcome) => return Ok(failed_outcome),
                    };
                    next_override = Some(steer_text);
                }
                PromptCycleResult::UnexpectedEof => {
                    let saved_session_id = proc.session_id.clone();
                    let stderr_tail = proc.shutdown().await;
                    if looks_like_auth_expired(None, &stderr_tail) {
                        let mut err = AppError::from_code(
                            ErrorCode::HarnessAuthExpired,
                            Some(spec.host_id.clone()),
                            Some(self.config.harness_kind),
                        );
                        redact_app_error(&mut err, &self.redactor);
                        return Ok(TurnOutcome::Failed {
                            category: TurnErrorCategory::AuthExpired,
                            error: err,
                            retryable: true,
                            external_thread_id: Some(saved_session_id),
                        });
                    }
                    if looks_like_transient_network(None, &stderr_tail) {
                        let mut err = AppError::from_code(
                            ErrorCode::TurnExecutionFailed,
                            Some(spec.host_id.clone()),
                            Some(self.config.harness_kind),
                        )
                        .with_summary(format!("上游网络或代理瞬时中断：{}", stderr_tail.trim()));
                        redact_app_error(&mut err, &self.redactor);
                        return Ok(TurnOutcome::Failed {
                            category: TurnErrorCategory::TransientNetwork,
                            error: err,
                            retryable: true,
                            external_thread_id: Some(saved_session_id),
                        });
                    }
                    if looks_like_rate_limit_exhausted(None, &stderr_tail) {
                        let ch = if spec.channel_id.trim().is_empty() {
                            "default".to_owned()
                        } else {
                            spec.channel_id.trim().to_owned()
                        };
                        self.emit_redacted(
                            &sink,
                            DomainEvent::QuotaUpdated {
                                harness: self.config.harness_kind,
                                channel_id: ch,
                                usage_pct: 100.0,
                                health: QuotaHealth::Exhausted,
                                resets_at_ms: None,
                            },
                        )
                        .await;
                        let mut err = AppError::from_code(
                            ErrorCode::RateLimitExhausted,
                            Some(spec.host_id.clone()),
                            Some(self.config.harness_kind),
                        );
                        redact_app_error(&mut err, &self.redactor);
                        return Ok(TurnOutcome::Failed {
                            category: TurnErrorCategory::RateLimitExhausted,
                            error: err,
                            retryable: false,
                            external_thread_id: Some(saved_session_id),
                        });
                    }
                    let display_name = self.display_harness_name();
                    let summary = if stderr_tail.trim().is_empty() {
                        format!("{display_name} 子进程意外退出，本地工作区未受影响")
                    } else {
                        format!("{display_name} 子进程异常退出：{}", stderr_tail.trim())
                    };
                    let mut err = AppError::from_code(
                        ErrorCode::TurnExecutionFailed,
                        Some(spec.host_id.clone()),
                        Some(self.config.harness_kind),
                    )
                    .with_summary(summary);
                    redact_app_error(&mut err, &self.redactor);
                    return Ok(TurnOutcome::Failed {
                        category: TurnErrorCategory::ProcessCrashed,
                        error: err,
                        retryable: true,
                        external_thread_id: Some(saved_session_id),
                    });
                }
            }
        }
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
                detail: self.not_installed_detail(),
            });
        };

        let mut cmd = Command::new(&binary);
        cmd.args(self.config.acp_args)
            .current_dir(worktree)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("NO_COLOR", "1")
            .kill_on_drop(true);
        if let Some(ref home) = self.config.home_dir {
            cmd.env("HOME", home);
            cmd.env("USERPROFILE", home);
        }
        for (k, v) in &self.config.extra_env {
            cmd.env(k, v);
        }
        configure_tokio_command_process_group(&mut cmd);

        let mut child = cmd.spawn().map_err(|e| AdapterError::ExecutionFailed {
            detail: self
                .redactor
                .redact(&format!("启动只读交接 ACP 进程失败：{e}")),
        })?;
        let guard_box = create_native_process_tree_guard(self.config.pids_dir.clone())
            .map_err(|e| AdapterError::ExecutionFailed {
                detail: format!("创建 ProcessTreeGuard 失败：{e}"),
            })?;
        let guard: Arc<dyn ProcessTreeGuard> = Arc::from(guard_box);
        if let Some(pid) = child.id()
            && let Err(attach_err) = guard.attach(pid)
        {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err(AdapterError::ExecutionFailed {
                detail: format!("绑定 ProcessTreeGuard 失败：{attach_err}"),
            });
        }
        let Some(mut stdin) = child.stdin.take() else {
            terminate_guard_async(guard).await;
            let _ = child.wait().await;
            return Ok(None);
        };
        let Some(stdout) = child.stdout.take() else {
            drop(stdin);
            terminate_guard_async(guard).await;
            let _ = child.wait().await;
            return Ok(None);
        };
        let mut reader = BoundedLineReader::new(stdout, self.config.max_line_bytes);
        let cwd_str = worktree.to_string_lossy().into_owned();
        let anchor_owned = session_anchor.to_owned();

        let extracted = tokio::time::timeout(self.config.handoff_timeout, async {
            let init_req = JsonRpcRequest {
                jsonrpc: "2.0",
                id: 1,
                method: "initialize",
                params: AcpInitParams {
                    protocol_version: 1,
                    client_capabilities: AcpClientCapabilities {},
                    client_info: AcpClientInfo {
                        name: "cc-agent-rs",
                        version: env!("CARGO_PKG_VERSION"),
                    },
                    meta: None,
                },
            };
            write_jsonrpc_line(&mut stdin, &init_req)
                .await
                .map_err(|e| AdapterError::ExecutionFailed {
                    detail: format!("write initialize: {e}"),
                })?;
            let init_meta = match read_response_for_id(&mut reader, 1)
                .await
                .map_err(|detail| AdapterError::ExecutionFailed { detail })?
            {
                AcpRpcReply::Result(raw) => serde_json::from_str::<AcpExtensibleInitResult>(raw.get())
                    .ok()
                    .and_then(|r| r.meta),
                AcpRpcReply::Error(e) => {
                    return Err(AdapterError::ExecutionFailed {
                        detail: self.redactor.redact(&e.message),
                    });
                }
            };

            let load_req = JsonRpcRequest {
                jsonrpc: "2.0",
                id: 2,
                method: "session/load",
                params: AcpSessionLoadParams {
                    session_id: anchor_owned.clone(),
                    cwd: cwd_str,
                    mcp_servers: Vec::new(),
                    meta: init_meta.clone(),
                },
            };
            write_jsonrpc_line(&mut stdin, &load_req)
                .await
                .map_err(|e| AdapterError::ExecutionFailed {
                    detail: format!("write session/load: {e}"),
                })?;
            let (session_id, meta) = match read_response_for_id(&mut reader, 2)
                .await
                .map_err(|detail| AdapterError::ExecutionFailed { detail })?
            {
                AcpRpcReply::Result(raw) => {
                    let parsed = serde_json::from_str::<AcpSessionNewResult>(raw.get()).ok();
                    let sid = parsed
                        .as_ref()
                        .and_then(|p| p.session_id.clone())
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(anchor_owned);
                    let m = parsed.and_then(|p| p.meta).or(init_meta);
                    (sid, m)
                }
                AcpRpcReply::Error(e) => {
                    return Err(AdapterError::ExecutionFailed {
                        detail: self.redactor.redact(&e.message),
                    });
                }
            };

            let prompt_req = JsonRpcRequest {
                jsonrpc: "2.0",
                id: 3,
                method: "session/prompt",
                params: AcpSessionPromptParams {
                    session_id,
                    prompt: vec![AcpPromptContentBlock::Text {
                        text: ACP_AUTHORITATIVE_HANDOFF_PROMPT.to_owned(),
                    }],
                    meta,
                },
            };
            write_jsonrpc_line(&mut stdin, &prompt_req)
                .await
                .map_err(|e| AdapterError::ExecutionFailed {
                    detail: format!("write session/prompt: {e}"),
                })?;

            let mut collected = String::new();
            loop {
                match reader.next_line().await {
                    Ok(None) => break,
                    Ok(Some(BoundedLine::Truncated { .. })) => continue,
                    Ok(Some(BoundedLine::Complete(bytes))) => {
                        let line = String::from_utf8_lossy(&bytes);
                        let trimmed = line.trim();
                        if !trimmed.starts_with('{') {
                            continue;
                        }
                        let Ok(frame) = serde_json::from_str::<AcpInboundFrame>(trimmed) else {
                            continue;
                        };
                        // Fail-closed: reject ANY tool permission during read-only handoff extraction
                        if frame.method.as_deref() == Some("session/request_permission")
                            && let Some(ref req_id) = frame.id
                            && let Some(ref params_raw) = frame.params
                            && let Ok(perm_params) =
                                serde_json::from_str::<AcpPermissionRequestParams>(params_raw.get())
                        {
                            let reject = build_permission_response(
                                req_id.clone(),
                                &perm_params.options,
                                false,
                                false,
                                perm_params.meta,
                            );
                            let _ = write_jsonrpc_line(&mut stdin, &reject).await;
                            continue;
                        }
                        if let Some(ref id) = frame.id
                            && json_id_matches(id, 3)
                        {
                            if let Some(err) = frame.error {
                                return Err(AdapterError::ExecutionFailed {
                                    detail: self.redactor.redact(&err.message),
                                });
                            }
                            break;
                        }
                        if frame.method.as_deref() == Some("session/update")
                            && let Some(ref params_raw) = frame.params
                            && let Ok(update_params) =
                                serde_json::from_str::<AcpSessionUpdateParams>(params_raw.get())
                            && update_params.update.session_update == "agent_message_chunk"
                            && let Some(text) = update_params
                                .update
                                .content
                                .as_deref()
                                .and_then(|r| serde_json::from_str::<AcpContentChunk>(r.get()).ok())
                                .and_then(|c| c.text)
                        {
                            collected.push_str(&text);
                        }
                    }
                    Err(e) => {
                        return Err(AdapterError::ExecutionFailed {
                            detail: format!("handoff read failed: {e}"),
                        });
                    }
                }
            }

            let trimmed = collected.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Ok(Some(self.redactor.redact(trimmed)))
            }
        })
        .await;

        drop(stdin);
        terminate_guard_async(guard).await;
        let _ = child.wait().await;

        match extracted {
            Ok(res) => res,
            Err(_) => Err(AdapterError::BootTimeout {
                detail: "提取 ACP 权威 /handoff 摘要超时".to_owned(),
            }),
        }
    }

    async fn probe_quota(&self) -> Result<Vec<QuotaSample>, AdapterError> {
        let mut samples = Vec::new();
        if let Ok(guard) = self.latest_quotas.lock() {
            for sample in guard.values() {
                samples.push(sample.clone());
            }
        }
        if samples.is_empty() {
            let mut channel_ids: Vec<String> = self
                .config
                .channel_dirs
                .keys()
                .map(|c| self.redactor.redact_cow(c).into_owned())
                .collect();
            if !channel_ids.iter().any(|c| c == "default") {
                channel_ids.push("default".to_owned());
            }
            channel_ids.sort();
            channel_ids.dedup();
            for ch in channel_ids {
                samples.push(QuotaSample {
                    harness: self.config.harness_kind,
                    channel_id: ch,
                    usage_pct: 0.0,
                    health: QuotaHealth::Healthy,
                    resets_at_ms: None,
                });
            }
        } else {
            samples.sort_by(|a, b| a.channel_id.cmp(&b.channel_id));
        }
        Ok(samples)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dynamic_model_normalization_maps_aliases_bidirectionally_and_preserves_unknown_ids() {
        let discovered = vec![
            HarnessModelDescriptor {
                harness: HarnessKind::Agy,
                canonical_id: "claude-opus-4-6".to_owned(),
                display_name: "Claude Opus 4.6".to_owned(),
                aliases: vec!["opus".to_owned(), "opus-4-6".to_owned(), "opus-4.6".to_owned()],
                supported_efforts: vec![EffortLevel::Medium, EffortLevel::High, EffortLevel::Max],
                supports_images: true,
            },
            HarnessModelDescriptor {
                harness: HarnessKind::Agy,
                canonical_id: "gemini-3.5-pro-preview".to_owned(),
                display_name: "Gemini 3.5 Pro".to_owned(),
                aliases: vec!["gemini-pro".to_owned()],
                supported_efforts: vec![EffortLevel::Low, EffortLevel::Medium, EffortLevel::High],
                supports_images: true,
            },
        ];

        assert_eq!(normalize_agy_model_id("opus", &discovered), "claude-opus-4-6");
        assert_eq!(
            normalize_agy_model_id("opus-4.6", &discovered),
            "claude-opus-4-6"
        );
        assert_eq!(
            normalize_agy_model_id("Claude Opus 4.6", &discovered),
            "claude-opus-4-6"
        );
        assert_eq!(
            normalize_agy_model_id("gemini-pro", &discovered),
            "gemini-3.5-pro-preview"
        );
        // Never rejects brand-new upstream models (`B-03` / `FD-2`)
        assert_eq!(
            normalize_agy_model_id("future-frontier-v9", &discovered),
            "future-frontier-v9"
        );
    }

    #[test]
    fn acp_mcp_server_entry_serializes_command_args_and_env_for_agy_and_droid() {
        let cfg = crate::harness::McpStdioServerConfig {
            name: "cc-local-orchestrator".to_owned(),
            command: PathBuf::from("cc-daemon"),
            args: vec![
                "mcp-stdio".to_owned(),
                "--task".to_owned(),
                "task-s24".to_owned(),
                "--role".to_owned(),
                "implementer".to_owned(),
            ],
            env: vec![("CC_MCP_SOCKET".to_owned(), "/tmp/cc.sock".to_owned())],
        };
        let entry = AcpMcpServerEntry::from_spec(&cfg);
        let serialized = serde_json::to_value(&entry).expect("serialize acp mcp entry");
        assert_eq!(serialized["name"], "cc-local-orchestrator");
        assert_eq!(serialized["command"], "cc-daemon");
        assert_eq!(serialized["args"][0], "mcp-stdio");
        assert_eq!(serialized["env"][0]["name"], "CC_MCP_SOCKET");
        assert_eq!(serialized["env"][0]["value"], "/tmp/cc.sock");
    }
}
