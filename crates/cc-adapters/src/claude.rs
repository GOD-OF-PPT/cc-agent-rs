//! Production Claude Code CLI Harness Adapter (`S-11` / `SR-06` / `UC-05` / `UC-09` / `B-03`).
//!
//! Drives local `claude -p --verbose --input-format stream-json --output-format stream-json`
//! (plus `--resume <external_thread_id>` for multi-turn continuation) strictly via the user's
//! existing local subscription without touching `~/.claude/` config files (`B-03`).
//!
//! Security & performance invariants (`CODING_STANDARDS.md#CS-10`):
//! - Zero `unsafe` code and zero `serde_json::Value` allocations on the streaming NDJSON hot path.
//! - Bounded `4 MiB` streaming line reader prevents OOM on huge single-line `tool_result` frames
//!   and sets `DomainEvent::ToolCallCompleted { output_truncated: true, .. }`.
//! - Every `ShellExec` command passes `S-10` Layer-0 `CommandSafetyGuard` (even in `FullAuto`).
//! - Every child process tree binds to `S-10` `ProcessTreeGuard` (`<= 300 ms` atomic reaping).
//! - Every outbound string passes `cc_crypto::SecretRedactor` before entering `EventSink`.

use crate::doctor::{DoctorProbeConfig, extract_semantic_version, resolve_binary_in_paths};
use crate::harness::{
    AdapterCancelToken, AdapterError, ApprovalWaitOutcome, EventSink, HarnessAdapter,
    HarnessCapabilities, PendingToolApprovalRequest, QuotaSample, SteerReceiver,
    TurnImageAttachment, TurnOutcome, TurnSpec,
};
use crate::process_guard::{
    configure_tokio_command_process_group, create_native_process_tree_guard,
};
use crate::safe_cmd_ast::SafeCommandAstEvaluator;
use crate::safety_guard::{CommandSafetyGuard, ConstitutionalSafetyGuard, SafetyVerdict};
use base64::Engine as _;
use cc_crypto::SecretRedactor;
use cc_protocol::{
    AppError, DomainEvent, ErrorCode, HarnessKind, PermissionLevel, QuotaHealth, RecoveryAction,
    RiskLevel, SessionTrustRule, SteerMode, ToolCategory, TurnErrorCategory,
};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::{ChildStdin, Command};

/// Hard `4 MiB` upper bound for any single NDJSON line or cumulative per-tool output (`S-11` §一 #2).
pub const DEFAULT_MAX_LINE_BYTES: usize = 4 * 1024 * 1024;
/// Canonical truncation suffix appended when output exceeds `4 MiB` (`S-11` §一 #2).
pub const TRUNCATED_OUTPUT_MARKER: &str = "[内容超过 4 MiB 已截断]";
/// Bounded preview window extracted from a `> 4 MiB` truncated single NDJSON line so wire frames stay compact.
const TRUNCATED_LINE_PREVIEW_BYTES: usize = 32 * 1024;
/// Chunk size for `BoundedLineReader`.
const READER_CHUNK_BYTES: usize = 64 * 1024;
/// Bounded `stderr` tail retained for error classification (`AuthExpired`, `RateLimitExhausted`, etc.).
const MAX_STDERR_TAIL_BYTES: usize = 16 * 1024;
/// Default model context window for estimating `context_usage_pct`.
const DEFAULT_CLAUDE_CONTEXT_WINDOW: f64 = 200_000.0;
/// Grace timeout after closing `stdin` on `"result"` before forcefully terminating the child tree.
const POST_RESULT_EXIT_GRACE: Duration = Duration::from_secs(2);
/// Default capability probe timeout (`claude --version`).
const DEFAULT_CAPABILITY_PROBE_TIMEOUT: Duration = Duration::from_secs(3);
/// Default read-only `/handoff` extraction timeout (`S-21` §一 Step 2).
const DEFAULT_HANDOFF_TIMEOUT: Duration = Duration::from_secs(25);

/// Runtime configuration for [`ClaudeAdapter`].
#[derive(Clone)]
pub struct ClaudeAdapterConfig {
    /// Optional explicit executable path (used in tests or custom installations).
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
    /// Pass `--include-partial-messages` for token-level streaming deltas.
    pub include_partial_messages: bool,
    /// Timeout for `probe_capabilities` (`claude --version`).
    pub probe_timeout: Duration,
    /// Timeout for read-only `extract_authoritative_handoff` (`/handoff` extraction).
    pub handoff_timeout: Duration,
    /// Per-subscription isolated `CLAUDE_CONFIG_DIR` mapping (`channel_id -> PathBuf`, `S-19` / `B-03`).
    pub channel_dirs: HashMap<String, PathBuf>,
}

impl std::fmt::Debug for ClaudeAdapterConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClaudeAdapterConfig")
            .field("binary_override", &self.binary_override)
            .field("search_paths_len", &self.search_paths.len())
            .field("home_dir", &self.home_dir)
            .field("pids_dir", &self.pids_dir)
            .field("max_line_bytes", &self.max_line_bytes)
            .field("include_partial_messages", &self.include_partial_messages)
            .field("channel_dirs_len", &self.channel_dirs.len())
            .finish()
    }
}

impl ClaudeAdapterConfig {
    /// Production defaults inheriting OS `PATH` + standard user bins + [`ConstitutionalSafetyGuard`].
    pub fn system_default() -> Self {
        let probe = DoctorProbeConfig::system_default();
        Self {
            binary_override: None,
            search_paths: probe.search_paths,
            home_dir: probe.home_dir,
            pids_dir: Some(crate::process_guard::default_daemon_pids_dir()),
            safety_guard: Arc::new(ConstitutionalSafetyGuard::new()),
            max_line_bytes: DEFAULT_MAX_LINE_BYTES,
            include_partial_messages: true,
            probe_timeout: DEFAULT_CAPABILITY_PROBE_TIMEOUT,
            handoff_timeout: DEFAULT_HANDOFF_TIMEOUT,
            channel_dirs: HashMap::new(),
        }
    }

    /// Hermetic configuration pinning an explicit executable (for vertical tests with fake `claude`).
    pub fn with_binary(binary: PathBuf) -> Self {
        Self {
            binary_override: Some(binary),
            search_paths: Vec::new(),
            home_dir: None,
            pids_dir: None,
            safety_guard: Arc::new(ConstitutionalSafetyGuard::new()),
            max_line_bytes: DEFAULT_MAX_LINE_BYTES,
            include_partial_messages: true,
            probe_timeout: DEFAULT_CAPABILITY_PROBE_TIMEOUT,
            handoff_timeout: DEFAULT_HANDOFF_TIMEOUT,
            channel_dirs: HashMap::new(),
        }
    }

    pub fn with_handoff_timeout(mut self, timeout: Duration) -> Self {
        self.handoff_timeout = timeout;
        self
    }

    pub fn with_pids_dir(mut self, pids_dir: PathBuf) -> Self {
        self.pids_dir = Some(pids_dir);
        self
    }

    pub fn with_safety_guard(mut self, guard: Arc<dyn CommandSafetyGuard>) -> Self {
        self.safety_guard = guard;
        self
    }

    pub fn with_max_line_bytes(mut self, max_line_bytes: usize) -> Self {
        self.max_line_bytes = max_line_bytes.max(1024);
        self
    }

    /// Registers an isolated `CLAUDE_CONFIG_DIR` for a subscription `channel_id` (`S-19` / `B-03`).
    pub fn with_channel_dir(mut self, channel_id: impl Into<String>, config_dir: PathBuf) -> Self {
        let ch = channel_id.into();
        if !ch.trim().is_empty() {
            self.channel_dirs.insert(ch.trim().to_owned(), config_dir);
        }
        self
    }
}

/// Production Claude Code CLI adapter implementing [`HarnessAdapter`] (`S-11`).
#[derive(Clone)]
pub struct ClaudeAdapter {
    config: ClaudeAdapterConfig,
    redactor: Arc<SecretRedactor>,
}

impl ClaudeAdapter {
    pub fn new(config: ClaudeAdapterConfig) -> Self {
        Self {
            config,
            redactor: Arc::new(SecretRedactor::new()),
        }
    }

    pub fn system_default() -> Self {
        Self::new(ClaudeAdapterConfig::system_default())
    }

    /// Resolves the `claude` CLI executable without touching `~/.claude/` config files (`B-03`).
    pub fn resolve_binary(&self) -> Option<PathBuf> {
        if let Some(ref explicit) = self.config.binary_override {
            if explicit.is_file() {
                return Some(explicit.clone());
            }
            return None;
        }
        resolve_binary_in_paths("claude", &self.config.search_paths)
    }

    fn redact(&self, text: &str) -> String {
        self.redactor.redact_cow(text).into_owned()
    }

    async fn emit_redacted(&self, sink: &EventSink, mut event: DomainEvent) {
        redact_domain_event(&mut event, &self.redactor);
        let _ = sink.send(event).await;
    }
}

// ============================================================================
// Bounded Streaming NDJSON Line Reader (Zero OOM on > 4 MiB Single Lines)
// ============================================================================

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum BoundedLine {
    Complete(Vec<u8>),
    Truncated { prefix: Vec<u8>, total_bytes: usize },
}

pub(crate) struct BoundedLineReader<R> {
    reader: R,
    max_line_bytes: usize,
    chunk: Vec<u8>,
    pos: usize,
    len: usize,
    eof: bool,
    pending_line: Vec<u8>,
    pending_truncated: bool,
    pending_total_bytes: usize,
}

impl<R: AsyncRead + Unpin> BoundedLineReader<R> {
    pub(crate) fn new(reader: R, max_line_bytes: usize) -> Self {
        Self {
            reader,
            max_line_bytes: max_line_bytes.max(1024),
            chunk: vec![0u8; READER_CHUNK_BYTES],
            pos: 0,
            len: 0,
            eof: false,
            pending_line: Vec::new(),
            pending_truncated: false,
            pending_total_bytes: 0,
        }
    }

    /// Cancel-safe bounded line reader: partial line accumulation lives on `self`, so dropping
    /// the returned future inside `tokio::select!` never loses buffered prefix bytes.
    pub(crate) async fn next_line(&mut self) -> std::io::Result<Option<BoundedLine>> {
        loop {
            if self.pos >= self.len {
                if self.eof {
                    break;
                }
                let n = self.reader.read(&mut self.chunk).await?;
                if n == 0 {
                    self.eof = true;
                    break;
                }
                self.pos = 0;
                self.len = n;
            }

            let available = &self.chunk[self.pos..self.len];
            if let Some(nl_idx) = available.iter().position(|&b| b == b'\n') {
                let slice = &available[..nl_idx];
                self.pending_total_bytes = self.pending_total_bytes.saturating_add(slice.len());
                if !self.pending_truncated {
                    let remaining = self.max_line_bytes.saturating_sub(self.pending_line.len());
                    if slice.len() <= remaining {
                        self.pending_line.extend_from_slice(slice);
                    } else {
                        self.pending_line.extend_from_slice(&slice[..remaining]);
                        self.pending_truncated = true;
                    }
                }
                self.pos += nl_idx + 1;
                let mut line = std::mem::take(&mut self.pending_line);
                let truncated = std::mem::take(&mut self.pending_truncated);
                let total_bytes = std::mem::take(&mut self.pending_total_bytes);
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                return Ok(Some(if truncated {
                    BoundedLine::Truncated {
                        prefix: line,
                        total_bytes,
                    }
                } else {
                    BoundedLine::Complete(line)
                }));
            }

            self.pending_total_bytes = self.pending_total_bytes.saturating_add(available.len());
            if !self.pending_truncated {
                let remaining = self.max_line_bytes.saturating_sub(self.pending_line.len());
                if available.len() <= remaining {
                    self.pending_line.extend_from_slice(available);
                } else {
                    self.pending_line.extend_from_slice(&available[..remaining]);
                    self.pending_truncated = true;
                }
            }
            self.pos = self.len;
        }

        if self.pending_total_bytes == 0 && self.pending_line.is_empty() {
            Ok(None)
        } else {
            let mut line = std::mem::take(&mut self.pending_line);
            let truncated = std::mem::take(&mut self.pending_truncated);
            let total_bytes = std::mem::take(&mut self.pending_total_bytes);
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            Ok(Some(if truncated {
                BoundedLine::Truncated {
                    prefix: line,
                    total_bytes,
                }
            } else {
                BoundedLine::Complete(line)
            }))
        }
    }
}

// ============================================================================
// Strongly-Typed Zero-Value Serde Models for Claude `stream-json` Protocol
// ============================================================================

#[derive(Serialize)]
struct ClaudeStdinUserFrame<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    message: ClaudeStdinUserMessage<'a>,
}

#[derive(Serialize)]
struct ClaudeStdinUserMessage<'a> {
    role: &'static str,
    content: Vec<ClaudeStdinContentPart<'a>>,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ClaudeStdinContentPart<'a> {
    Text {
        text: &'a str,
    },
    Image {
        source: ClaudeStdinImageSource<'a>,
    },
}

#[derive(Serialize)]
struct ClaudeStdinImageSource<'a> {
    #[serde(rename = "type")]
    source_type: &'static str,
    media_type: &'a str,
    data: String,
}

#[derive(Serialize)]
struct ClaudeControlResponseEnvelope<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    response: ClaudeControlResponseOuter<'a>,
}

#[derive(Serialize)]
struct ClaudeControlResponseOuter<'a> {
    subtype: &'static str,
    request_id: &'a str,
    response: ClaudePermissionDecision<'a>,
}

#[derive(Serialize)]
#[serde(tag = "behavior", rename_all = "lowercase")]
enum ClaudePermissionDecision<'a> {
    Allow {
        #[serde(rename = "updatedInput", skip_serializing_if = "Option::is_none")]
        updated_input: Option<&'a RawValue>,
    },
    Deny {
        message: &'a str,
    },
}

#[derive(Deserialize)]
struct ClaudeStreamEnvelope<'a> {
    #[serde(rename = "type", borrow)]
    kind: Cow<'a, str>,
    #[serde(default, borrow)]
    subtype: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    session_id: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    request_id: Option<Cow<'a, str>>,
    #[serde(default)]
    is_error: bool,
    #[serde(default)]
    duration_ms: Option<u64>,
    #[serde(default, borrow)]
    result: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    error: Option<Cow<'a, str>>,
    #[serde(default)]
    usage: Option<ClaudeUsage>,
    #[serde(default, borrow)]
    message: Option<ClaudeMessageBody<'a>>,
    #[serde(default, borrow)]
    event: Option<ClaudeAnthropicStreamEvent<'a>>,
    #[serde(default, borrow)]
    request: Option<ClaudeControlRequestBody<'a>>,
    #[serde(default, borrow)]
    tool_use_result: Option<ClaudeToolUseResultMeta<'a>>,
    // Streaming tool_progress fields (optional)
    #[serde(default, borrow)]
    tool_use_id: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    content: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    output: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    delta: Option<Cow<'a, str>>,
}

#[derive(Deserialize)]
struct ClaudeUsage {
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    cache_creation_input_tokens: u64,
    #[serde(default)]
    cache_read_input_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
}

#[derive(Deserialize)]
struct ClaudeMessageBody<'a> {
    #[serde(default, borrow)]
    content: Vec<ClaudeMessageBlock<'a>>,
    #[serde(default)]
    usage: Option<ClaudeUsage>,
}

#[derive(Deserialize)]
struct ClaudeMessageBlock<'a> {
    #[serde(rename = "type", borrow)]
    kind: Cow<'a, str>,
    #[serde(default, borrow)]
    thinking: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    text: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    id: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    name: Option<Cow<'a, str>>,
    #[serde(default)]
    input: Option<&'a RawValue>,
    #[serde(default, borrow)]
    tool_use_id: Option<Cow<'a, str>>,
    #[serde(default, deserialize_with = "deserialize_tool_result_content")]
    content: Option<String>,
    #[serde(default)]
    is_error: bool,
}

#[derive(Deserialize)]
struct ClaudeToolResultPart {
    #[serde(default)]
    text: Option<String>,
}

fn deserialize_tool_result_content<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct ContentVisitor;

    impl<'de> serde::de::Visitor<'de> for ContentVisitor {
        type Value = Option<String>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a string, an array of text content parts, or null")
        }

        fn visit_none<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
            Ok(Some(v.to_owned()))
        }

        fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
            Ok(Some(v))
        }

        fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
        where
            A: serde::de::SeqAccess<'de>,
        {
            let mut joined = String::new();
            while let Some(part) = seq.next_element::<ClaudeToolResultPart>()? {
                if let Some(t) = part.text {
                    if !joined.is_empty() {
                        joined.push('\n');
                    }
                    joined.push_str(&t);
                }
            }
            Ok(Some(joined))
        }
    }

    deserializer.deserialize_any(ContentVisitor)
}

#[derive(Deserialize)]
struct ClaudeAnthropicStreamEvent<'a> {
    #[serde(rename = "type", borrow)]
    kind: Cow<'a, str>,
    #[serde(default, borrow)]
    delta: Option<ClaudeStreamDelta<'a>>,
}

#[derive(Deserialize)]
struct ClaudeStreamDelta<'a> {
    #[serde(rename = "type", borrow)]
    kind: Cow<'a, str>,
    #[serde(default, borrow)]
    thinking: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    text: Option<Cow<'a, str>>,
}

#[derive(Deserialize)]
struct ClaudeControlRequestBody<'a> {
    #[serde(default, borrow)]
    subtype: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    tool_name: Option<Cow<'a, str>>,
    #[serde(default)]
    input: Option<&'a RawValue>,
}

#[derive(Deserialize)]
struct ClaudeToolUseResultMeta<'a> {
    #[serde(default, borrow)]
    stdout: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    stderr: Option<Cow<'a, str>>,
    #[serde(default)]
    exit_code: Option<i32>,
    #[serde(default)]
    return_code: Option<i32>,
    #[serde(default)]
    interrupted: bool,
}

#[derive(Deserialize, Default)]
struct ClaudeToolInput<'a> {
    #[serde(default, borrow)]
    file_path: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    path: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    notebook_path: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    pattern: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    command: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    description: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    old_string: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    new_string: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    content: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    edits: Option<Vec<ClaudeMultiEditItem<'a>>>,
    #[serde(default, borrow)]
    query: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    url: Option<Cow<'a, str>>,
}

#[derive(Deserialize)]
struct ClaudeMultiEditItem<'a> {
    #[serde(default, borrow)]
    old_string: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    new_string: Option<Cow<'a, str>>,
}

// ============================================================================
// Turn Runtime State & Tool Normalization Helpers
// ============================================================================

struct ActiveToolState {
    category: ToolCategory,
    started_at: Instant,
    emitted_bytes: usize,
    truncated: bool,
    file_edit_meta: Option<FileEditMeta>,
}

struct FileEditMeta {
    rel_path: String,
    additions: u32,
    deletions: u32,
    preview_summary: String,
}

struct ParsedToolCall {
    category: ToolCategory,
    title: String,
    summary: String,
    shell_command: Option<String>,
    file_edit_meta: Option<FileEditMeta>,
}

struct TurnStreamRuntime {
    started_at: Instant,
    external_thread_id: Option<String>,
    thinking_started_at: Option<Instant>,
    thinking_open: bool,
    thinking_lines: u32,
    message_started_at: Option<Instant>,
    streamed_text: String,
    emitted_any_message_completed: bool,
    active_tools: HashMap<String, ActiveToolState>,
    active_tool_order: Vec<String>,
    result_seen: bool,
    result_is_error: bool,
    result_error_text: Option<String>,
    result_success_text: Option<String>,
    token_in: u64,
    token_out: u64,
    result_duration_ms: Option<u64>,
    active_trust_rules: Vec<SessionTrustRule>,
}

impl TurnStreamRuntime {
    fn new(
        initial_external_thread_id: Option<String>,
        initial_trust_rules: Vec<SessionTrustRule>,
    ) -> Self {
        Self {
            started_at: Instant::now(),
            external_thread_id: initial_external_thread_id,
            thinking_started_at: None,
            thinking_open: false,
            thinking_lines: 0,
            message_started_at: None,
            streamed_text: String::new(),
            emitted_any_message_completed: false,
            active_tools: HashMap::new(),
            active_tool_order: Vec::new(),
            result_seen: false,
            result_is_error: false,
            result_error_text: None,
            result_success_text: None,
            token_in: 0,
            token_out: 0,
            result_duration_ms: None,
            active_trust_rules: initial_trust_rules,
        }
    }

    fn note_usage(&mut self, usage: &ClaudeUsage) {
        let total_in = usage
            .input_tokens
            .saturating_add(usage.cache_creation_input_tokens)
            .saturating_add(usage.cache_read_input_tokens);
        if total_in > 0 {
            self.token_in = self.token_in.max(total_in);
        }
        if usage.output_tokens > 0 {
            self.token_out = self.token_out.max(usage.output_tokens);
        }
    }

    fn context_usage_pct(&self) -> f32 {
        if self.token_in == 0 {
            return 0.0;
        }
        let pct = (self.token_in as f64 / DEFAULT_CLAUDE_CONTEXT_WINDOW) * 100.0;
        pct.clamp(0.0, 100.0) as f32
    }

    fn latest_active_call_id(&self) -> Option<String> {
        self.active_tool_order
            .iter()
            .rev()
            .find(|id| self.active_tools.contains_key(*id))
            .cloned()
    }
}

fn relativize_path(raw: &str, worktree: &Path) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return ".".to_owned();
    }
    let path = Path::new(trimmed);
    if let Ok(rel) = path.strip_prefix(worktree) {
        let s = rel.to_string_lossy().replace('\\', "/");
        if !s.is_empty() {
            return s;
        }
    }
    trimmed.replace('\\', "/")
}

fn count_lines_non_empty(text: &str) -> u32 {
    if text.is_empty() {
        return 0;
    }
    text.lines().count().max(1) as u32
}

fn compute_edit_line_delta(input: &ClaudeToolInput<'_>) -> (u32, u32) {
    if let Some(ref edits) = input.edits {
        let mut add = 0u32;
        let mut del = 0u32;
        for item in edits {
            let old_s = item.old_string.as_deref().unwrap_or("");
            let new_s = item.new_string.as_deref().unwrap_or("");
            del = del.saturating_add(count_lines_non_empty(old_s));
            add = add.saturating_add(count_lines_non_empty(new_s));
        }
        return (add, del);
    }
    if input.old_string.is_some() || input.new_string.is_some() {
        let old_s = input.old_string.as_deref().unwrap_or("");
        let new_s = input.new_string.as_deref().unwrap_or("");
        return (count_lines_non_empty(new_s), count_lines_non_empty(old_s));
    }
    if let Some(ref content) = input.content {
        return (count_lines_non_empty(content), 0);
    }
    (0, 0)
}

fn parse_tool_call(name: &str, raw_input: Option<&RawValue>, worktree: &Path) -> ParsedToolCall {
    let input: ClaudeToolInput<'_> = raw_input
        .and_then(|raw| serde_json::from_str(raw.get()).ok())
        .unwrap_or_default();
    let lower = name.to_ascii_lowercase();

    match lower.as_str() {
        "read" | "read_file" | "notebookread" => {
            let target = input
                .file_path
                .as_deref()
                .or(input.path.as_deref())
                .map(|p| relativize_path(p, worktree))
                .unwrap_or_else(|| "文件".to_owned());
            ParsedToolCall {
                category: ToolCategory::ReadOnly,
                title: "Read".to_owned(),
                summary: format!("读取 {target}"),
                shell_command: None,
                file_edit_meta: None,
            }
        }
        "grep" | "search" => {
            let pat = input.pattern.as_deref().unwrap_or("*");
            let scope = input
                .path
                .as_deref()
                .map(|p| format!(" ({})", relativize_path(p, worktree)))
                .unwrap_or_default();
            ParsedToolCall {
                category: ToolCategory::ReadOnly,
                title: "Grep".to_owned(),
                summary: format!("搜索 {pat}{scope}"),
                shell_command: None,
                file_edit_meta: None,
            }
        }
        "glob" => {
            let pat = input.pattern.as_deref().unwrap_or("**/*");
            ParsedToolCall {
                category: ToolCategory::ReadOnly,
                title: "Glob".to_owned(),
                summary: format!("匹配 {pat}"),
                shell_command: None,
                file_edit_meta: None,
            }
        }
        "ls" | "list_dir" => {
            let dir = input
                .path
                .as_deref()
                .map(|p| relativize_path(p, worktree))
                .unwrap_or_else(|| ".".to_owned());
            ParsedToolCall {
                category: ToolCategory::ReadOnly,
                title: "LS".to_owned(),
                summary: format!("列出 {dir}"),
                shell_command: None,
                file_edit_meta: None,
            }
        }
        "websearch" | "webfetch" | "todoread" => {
            let detail = input
                .query
                .as_deref()
                .or(input.url.as_deref())
                .unwrap_or(name);
            ParsedToolCall {
                category: ToolCategory::ReadOnly,
                title: name.to_owned(),
                summary: format!("查询 {detail}"),
                shell_command: None,
                file_edit_meta: None,
            }
        }
        "edit" | "multiedit" | "write" | "notebookedit" => {
            let rel_path = input
                .file_path
                .as_deref()
                .or(input.path.as_deref())
                .or(input.notebook_path.as_deref())
                .map(|p| relativize_path(p, worktree))
                .unwrap_or_else(|| "unknown".to_owned());
            let (additions, deletions) = compute_edit_line_delta(&input);
            let preview_summary = format!("已修改 {rel_path} (+{additions} -{deletions})");
            ParsedToolCall {
                category: ToolCategory::FileEdit,
                title: name.to_owned(),
                summary: rel_path.clone(),
                shell_command: None,
                file_edit_meta: Some(FileEditMeta {
                    rel_path,
                    additions,
                    deletions,
                    preview_summary,
                }),
            }
        }
        "bash" | "sh" | "shell" | "execute_command" | "run_command" => {
            let command = input
                .command
                .as_deref()
                .unwrap_or("")
                .trim()
                .to_owned();
            let summary = if !command.is_empty() {
                command.clone()
            } else {
                input
                    .description
                    .as_deref()
                    .unwrap_or("shell command")
                    .to_owned()
            };
            ParsedToolCall {
                category: ToolCategory::ShellExec,
                title: "Bash".to_owned(),
                summary,
                shell_command: Some(command),
                file_edit_meta: None,
            }
        }
        _ => {
            let summary = input
                .description
                .as_deref()
                .or(input.path.as_deref())
                .or(input.query.as_deref())
                .unwrap_or(name)
                .to_owned();
            ParsedToolCall {
                category: ToolCategory::McpCall,
                title: name.to_owned(),
                summary,
                shell_command: None,
                file_edit_meta: None,
            }
        }
    }
}

fn parse_exit_code_from_text(text: &str) -> Option<i32> {
    for line in text.lines().rev().take(6) {
        let trimmed = line.trim();
        for prefix in ["Exit code ", "exit code ", "Exit status ", "exit status "] {
            if let Some(rest) = trimmed.strip_prefix(prefix)
                && let Some(num_tok) = rest.split_whitespace().next()
                && let Ok(code) = num_tok
                    .trim_end_matches(|c: char| !c.is_ascii_digit() && c != '-')
                    .parse::<i32>()
            {
                return Some(code);
            }
        }
    }
    None
}

fn extract_json_string_field<'a>(haystack: &'a str, field_name: &str) -> Option<&'a str> {
    let needle = format!("\"{field_name}\"");
    let idx = haystack.find(&needle)?;
    let rest = &haystack[idx + needle.len()..];
    let colon = rest.find(':')?;
    let after_colon = rest[colon + 1..].trim_start();
    let body = after_colon.strip_prefix('"')?;
    let mut escaped = false;
    for (i, ch) in body.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '"' {
            return Some(&body[..i]);
        }
    }
    None
}

fn extract_truncated_content_preview(prefix: &[u8]) -> (Option<String>, bool, String) {
    let header_len = prefix.len().min(2048);
    let header = String::from_utf8_lossy(&prefix[..header_len]);
    let tool_use_id = extract_json_string_field(&header, "tool_use_id")
        .or_else(|| extract_json_string_field(&header, "id"))
        .map(str::to_owned);
    let is_error = header.contains("\"is_error\":true") || header.contains("\"is_error\": true");

    let preview_window = &prefix[..prefix.len().min(TRUNCATED_LINE_PREVIEW_BYTES)];
    let preview_str = String::from_utf8_lossy(preview_window);
    let raw_excerpt = if let Some(idx) = preview_str.find("\"content\":\"") {
        &preview_str[idx + "\"content\":\"".len()..]
    } else if let Some(idx) = preview_str.find("\"content\": \"") {
        &preview_str[idx + "\"content\": \"".len()..]
    } else if let Some(idx) = preview_str.find("\"stdout\":\"") {
        &preview_str[idx + "\"stdout\":\"".len()..]
    } else {
        preview_str.as_ref()
    };

    // Unescape common JSON escape sequences cleanly for human-readable truncated terminal logs
    let mut cleaned = String::with_capacity(raw_excerpt.len().min(8192) + 64);
    let mut chars = raw_excerpt.chars();
    let max_chars = 4096usize;
    while cleaned.len() < max_chars {
        let Some(ch) = chars.next() else {
            break;
        };
        if ch == '\\' {
            match chars.next() {
                Some('n') => cleaned.push('\n'),
                Some('r') => cleaned.push('\r'),
                Some('t') => cleaned.push('\t'),
                Some('"') => cleaned.push('"'),
                Some('\\') => cleaned.push('\\'),
                Some(other) => {
                    cleaned.push('\\');
                    cleaned.push(other);
                }
                None => break,
            }
        } else {
            cleaned.push(ch);
        }
    }
    (tool_use_id, is_error, cleaned)
}

fn classify_claude_error(
    raw_detail: &str,
    host_id: &str,
    redactor: &SecretRedactor,
) -> (TurnErrorCategory, AppError, bool) {
    let scrubbed = redactor.redact_cow(raw_detail).into_owned();
    let safe_host = redactor.redact_cow(host_id).into_owned();
    let lower = scrubbed.to_ascii_lowercase();

    if lower.contains("not logged in")
        || lower.contains("oauth")
        || lower.contains("token expired")
        || lower.contains("authentication")
        || lower.contains("invalid api key")
        || lower.contains("please run /login")
        || lower.contains("claude login")
        || lower.contains("unauthorized")
        || lower.contains("401")
    {
        return (
            TurnErrorCategory::AuthExpired,
            AppError {
                code: ErrorCode::HarnessAuthExpired,
                host_id: Some(safe_host.clone()),
                harness: Some(HarnessKind::Claude),
                summary: format!(
                    "Claude Code 订阅登录已过期，请在本机重新登录（{safe_host} · Claude）"
                ),
                recovery: RecoveryAction {
                    kind: "open_host_doctor".to_owned(),
                    label: "打开环境体检".to_owned(),
                },
                drift_conflict: None,
                conflict_files: None,
            },
            true,
        );
    }

    // Strictly check transient network / proxy / 5xx overload BEFORE rate-limit markers
    // so false rate-limit mis-switches stay at 0% (`S-20` §一.2 / `domain-spec.md` §3.2).
    if lower.contains("overloaded")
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
    {
        let mut err = AppError::from_code(
            ErrorCode::TurnExecutionFailed,
            Some(safe_host.clone()),
            Some(HarnessKind::Claude),
        );
        err.summary = format!("网络或上游服务瞬时波动，本地工作区未受影响（{safe_host} · Claude）");
        return (TurnErrorCategory::TransientNetwork, err, true);
    }

    if lower.contains("rate limit")
        || lower.contains("rate_limit")
        || lower.contains("429")
        || lower.contains("quota")
        || lower.contains("usage limit")
        || lower.contains("resource_exhausted")
    {
        let mut err = AppError::from_code(
            ErrorCode::RateLimitExhausted,
            Some(safe_host.clone()),
            Some(HarnessKind::Claude),
        );
        err.summary = format!("当前执行器订阅配额已耗尽，任务已安全挂起（{safe_host} · Claude）");
        return (TurnErrorCategory::RateLimitExhausted, err, false);
    }

    let mut err = AppError::from_code(
        ErrorCode::TurnExecutionFailed,
        Some(safe_host.clone()),
        Some(HarnessKind::Claude),
    );
    let compact = scrubbed
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    if !compact.is_empty() {
        let preview: String = compact.chars().take(160).collect();
        err.summary = format!("Claude Code 执行异常：{preview}（{safe_host} · Claude）");
    }
    (TurnErrorCategory::ProcessCrashed, err, true)
}

async fn write_stdin_user_frame(stdin: &mut ChildStdin, text: &str) -> std::io::Result<()> {
    write_stdin_multimodal_user_frame(stdin, text, None, &[]).await
}

async fn write_stdin_multimodal_user_frame(
    stdin: &mut ChildStdin,
    prompt_text: &str,
    expanded_context: Option<&str>,
    attachments: &[TurnImageAttachment],
) -> std::io::Result<()> {
    let mut parts: Vec<ClaudeStdinContentPart<'_>> = Vec::with_capacity(attachments.len() + 1);
    for att in attachments {
        let b64 = base64::engine::general_purpose::STANDARD.encode(&att.bytes);
        parts.push(ClaudeStdinContentPart::Image {
            source: ClaudeStdinImageSource {
                source_type: "base64",
                media_type: &att.mime,
                data: b64,
            },
        });
    }

    let mut text_sections: Vec<String> = Vec::new();
    if let Some(ctx) = expanded_context.map(str::trim).filter(|s| !s.is_empty()) {
        text_sections.push(ctx.to_owned());
    }
    // Dual-track self-sufficiency (`FD-2` §2.3): always ensure every attached workspace relative path
    // is visible in the text track even if `ClaudeAdapter::run_turn` is invoked without `expanded_context`.
    let existing_ctx = text_sections.first().map(String::as_str).unwrap_or("");
    let fallback_paths: Vec<String> = attachments
        .iter()
        .filter(|att| !existing_ctx.contains(&att.rel_path))
        .map(|att| format!("- 附件图片工作区路径：{}（{}）", att.rel_path, att.mime))
        .collect();
    if !fallback_paths.is_empty() {
        text_sections.push(format!(
            "<attached_image_assets>\n{}\n</attached_image_assets>",
            fallback_paths.join("\n")
        ));
    }
    if !prompt_text.trim().is_empty() {
        text_sections.push(prompt_text.to_owned());
    }
    let combined_owned = text_sections.join("\n\n");
    let final_text: &str = if combined_owned.is_empty() {
        prompt_text
    } else {
        &combined_owned
    };
    parts.push(ClaudeStdinContentPart::Text { text: final_text });

    let frame = ClaudeStdinUserFrame {
        kind: "user",
        message: ClaudeStdinUserMessage {
            role: "user",
            content: parts,
        },
    };
    let mut encoded = serde_json::to_vec(&frame)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    encoded.push(b'\n');
    stdin.write_all(&encoded).await?;
    stdin.flush().await
}

async fn write_control_response(
    stdin: &mut ChildStdin,
    request_id: &str,
    decision: ClaudePermissionDecision<'_>,
) -> std::io::Result<()> {
    let envelope = ClaudeControlResponseEnvelope {
        kind: "control_response",
        response: ClaudeControlResponseOuter {
            subtype: "success",
            request_id,
            response: decision,
        },
    };
    let mut encoded = serde_json::to_vec(&envelope)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    encoded.push(b'\n');
    stdin.write_all(&encoded).await?;
    stdin.flush().await
}

pub(crate) async fn terminate_guard_async(guard: Arc<dyn crate::process_guard::ProcessTreeGuard>) {
    let _ = tokio::task::spawn_blocking(move || {
        let _ = guard.terminate_tree();
    })
    .await;
}

pub(crate) fn redact_in_place(s: &mut String, redactor: &SecretRedactor) {
    if let Cow::Owned(cleaned) = redactor.redact_cow(s) {
        *s = cleaned;
    }
}

fn redact_goal_state_in_place(
    gs: &mut cc_protocol::GoalStateSnapshot,
    redactor: &SecretRedactor,
) {
    redact_in_place(&mut gs.contract.objective, redactor);
    if let Some(cmd) = &mut gs.contract.verify_command {
        redact_in_place(cmd, redactor);
    }
    redact_in_place(&mut gs.contract.completion_promise, redactor);
    for ac in &mut gs.contract.acceptance_criteria {
        redact_in_place(&mut ac.id, redactor);
        redact_in_place(&mut ac.title, redactor);
        redact_in_place(&mut ac.evidence, redactor);
    }
    if let Some(excerpt) = &mut gs.last_verify_output_excerpt {
        redact_in_place(excerpt, redactor);
    }
    if let Some(reason) = &mut gs.status_reason {
        redact_in_place(reason, redactor);
    }
}

pub(crate) fn redact_app_error(err: &mut AppError, redactor: &SecretRedactor) {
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

pub(crate) fn redact_domain_event(event: &mut DomainEvent, redactor: &SecretRedactor) {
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
            if let cc_protocol::RoleSlot::Custom(custom_role) = role {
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
        DomainEvent::ThinkingDelta { text } | DomainEvent::MessageDelta { text } => {
            redact_in_place(text, redactor)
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
        DomainEvent::MessageCompleted { full_text, .. } => redact_in_place(full_text, redactor),
        DomainEvent::ToolCallStarted { title, summary, .. } => {
            redact_in_place(title, redactor);
            redact_in_place(summary, redactor);
        }
        DomainEvent::ToolCallOutputDelta { chunk, .. } => redact_in_place(chunk, redactor),
        DomainEvent::FileEdited { rel_path, .. } => redact_in_place(rel_path, redactor),
        DomainEvent::TurnFailed { error, .. } => {
            redact_app_error(error, redactor);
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
                if let Some(ps) = &mut p.summary {
                    redact_in_place(ps, redactor);
                }
                if let Some(fb) = &mut p.feedback {
                    redact_in_place(fb, redactor);
                }
                if let Some(by) = &mut p.decided_by {
                    redact_in_place(by, redactor);
                }
                for step in &mut p.steps {
                    redact_in_place(&mut step.title, redactor);
                    redact_in_place(&mut step.goal, redactor);
                    if let Some(art) = &mut step.design_artifact_id {
                        redact_in_place(art, redactor);
                    }
                    if let cc_protocol::RoleSlot::Custom(custom_role) = &mut step.role {
                        redact_in_place(custom_role, redactor);
                    }
                }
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
                if let Some(cc_protocol::RoleSlot::Custom(custom_role)) = &mut esc.raised_by {
                    redact_in_place(custom_role, redactor);
                }
                redact_in_place(&mut esc.summary, redactor);
                if let Some(action) = &mut esc.suggested_action {
                    redact_in_place(action, redactor);
                }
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
                redact_goal_state_in_place(gs, redactor);
            }
            if let Some(p) = &mut task.active_plan {
                if let Some(ps) = &mut p.summary {
                    redact_in_place(ps, redactor);
                }
                if let Some(fb) = &mut p.feedback {
                    redact_in_place(fb, redactor);
                }
                if let Some(by) = &mut p.decided_by {
                    redact_in_place(by, redactor);
                }
                for step in &mut p.steps {
                    redact_in_place(&mut step.title, redactor);
                    redact_in_place(&mut step.goal, redactor);
                    if let Some(art) = &mut step.design_artifact_id {
                        redact_in_place(art, redactor);
                    }
                    if let cc_protocol::RoleSlot::Custom(custom_role) = &mut step.role {
                        redact_in_place(custom_role, redactor);
                    }
                }
            }
            if let Some(topo) = &mut task.team_topology {
                redact_in_place(&mut topo.template_id, redactor);
                redact_in_place(&mut topo.template_name, redactor);
                for r in &mut topo.roles {
                    if let cc_protocol::RoleSlot::Custom(custom_role) = &mut r.role {
                        redact_in_place(custom_role, redactor);
                    }
                    redact_in_place(&mut r.resolved_triple.model_id, redactor);
                }
                for sub in &mut topo.subtasks {
                    if let cc_protocol::RoleSlot::Custom(custom_role) = &mut sub.role {
                        redact_in_place(custom_role, redactor);
                    }
                    redact_in_place(&mut sub.resolved_triple.model_id, redactor);
                    if let Some(s) = &mut sub.summary {
                        redact_in_place(s, redactor);
                    }
                }
                for prop in &mut topo.agents_md_proposals {
                    if let cc_protocol::RoleSlot::Custom(custom_role) = &mut prop.proposed_by {
                        redact_in_place(custom_role, redactor);
                    }
                    redact_in_place(&mut prop.rationale, redactor);
                    redact_in_place(&mut prop.unified_diff, redactor);
                    redact_in_place(&mut prop.proposed_content, redactor);
                    if let Some(by) = &mut prop.decided_by {
                        redact_in_place(by, redactor);
                    }
                }
                if let Some(sup) = &mut topo.supervisor {
                    if let Some(esc) = &mut sup.active_escalation {
                        if let Some(cc_protocol::RoleSlot::Custom(custom_role)) = &mut esc.raised_by
                        {
                            redact_in_place(custom_role, redactor);
                        }
                        redact_in_place(&mut esc.summary, redactor);
                        if let Some(action) = &mut esc.suggested_action {
                            redact_in_place(action, redactor);
                        }
                    }
                    for note in &mut sup.recent_notes {
                        redact_in_place(&mut note.summary, redactor);
                    }
                }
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
        DomainEvent::TurnCompleted { .. }
        | DomainEvent::ThinkingCompleted { .. }
        | DomainEvent::ToolCallCompleted { .. } => {}
        DomainEvent::AssetProduced {
            role,
            rel_path,
            prompt,
            ..
        } => {
            if let cc_protocol::RoleSlot::Custom(custom_role) = role {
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
        DomainEvent::SelfEvolutionConfigUpdated { config } => {
            if let Some(p) = &mut config.primary_distiller {
                redact_in_place(&mut p.model_id, redactor);
            }
            for fb in &mut config.fallback_distillers {
                redact_in_place(&mut fb.model_id, redactor);
            }
            redact_in_place(&mut config.cron_expr, redactor);
        }
        DomainEvent::MemoryDistillationStarted {
            selected_triple, ..
        } => {
            redact_in_place(&mut selected_triple.model_id, redactor);
        }
        DomainEvent::MemoryDistillationCompleted { summary } => {
            if let Some(t) = &mut summary.selected_triple {
                redact_in_place(&mut t.model_id, redactor);
            }
            redact_in_place(&mut summary.stage_label, redactor);
        }
        DomainEvent::OptimizationFeatureTreeUpdated { project_id, .. } => {
            redact_in_place(project_id, redactor);
        }
        DomainEvent::OptimizationConfigUpdated { config } => {
            redact_in_place(&mut config.project_id, redactor);
            redact_in_place(&mut config.cron_expr, redactor);
            for ro in &mut config.role_overrides {
                redact_in_place(&mut ro.triple.model_id, redactor);
            }
            for fb in &mut config.fallback_triples {
                redact_in_place(&mut fb.model_id, redactor);
            }
        }
        DomainEvent::OptimizationFindingUpserted { finding, .. } => {
            redact_in_place(&mut finding.finding_id, redactor);
            redact_in_place(&mut finding.project_id, redactor);
            redact_in_place(&mut finding.node_key, redactor);
            redact_in_place(&mut finding.file_path, redactor);
            redact_in_place(&mut finding.fingerprint, redactor);
            redact_in_place(&mut finding.title, redactor);
            redact_in_place(&mut finding.evidence, redactor);
            if let Some(run_id) = &mut finding.claimed_by_run_id {
                redact_in_place(run_id, redactor);
            }
        }
        DomainEvent::OptimizationRunUpdated { run } => {
            redact_in_place(&mut run.run_id, redactor);
            redact_in_place(&mut run.project_id, redactor);
            redact_in_place(&mut run.node_key, redactor);
            if let Some(v) = &mut run.parent_l2_key {
                redact_in_place(v, redactor);
            }
            if let Some(v) = &mut run.parent_l1_key {
                redact_in_place(v, redactor);
            }
            if let Some(v) = &mut run.base_commit_sha {
                redact_in_place(v, redactor);
            }
            if let Some(v) = &mut run.worktree_branch {
                redact_in_place(v, redactor);
            }
            for id in &mut run.claimed_finding_ids {
                redact_in_place(id, redactor);
            }
            for p in &mut run.touched_paths {
                redact_in_place(p, redactor);
            }
            for rc in &mut run.role_receipts {
                redact_in_place(&mut rc.triple.model_id, redactor);
                if let Some(v) = &mut rc.blake3_before {
                    redact_in_place(v, redactor);
                }
                if let Some(v) = &mut rc.blake3_after {
                    redact_in_place(v, redactor);
                }
                redact_in_place(&mut rc.summary, redactor);
            }
            if let Some(ge) = &mut run.gate_evaluation {
                for chk in &mut ge.checks {
                    redact_in_place(&mut chk.gate_name, redactor);
                    redact_in_place(&mut chk.detail, redactor);
                }
                if let Some(v) = &mut ge.root_cause_excerpt {
                    redact_in_place(v, redactor);
                }
            }
            if let Some(v) = &mut run.merge_commit_sha {
                redact_in_place(v, redactor);
            }
            if let Some(v) = &mut run.pending_approval_id {
                redact_in_place(v, redactor);
            }
            if let Some(v) = &mut run.root_cause_excerpt {
                redact_in_place(v, redactor);
            }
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
            if let Some(gs) = goal_state {
                redact_goal_state_in_place(gs, redactor);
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
        DomainEvent::ExecutorSwitched { to, channel_id, .. } => {
            redact_in_place(&mut to.model_id, redactor);
            if let Some(ch) = channel_id {
                redact_in_place(ch, redactor);
            }
        }
        DomainEvent::QuotaUpdated { channel_id, .. } => {
            redact_in_place(channel_id, redactor);
        }
        DomainEvent::TeamTemplatesUpdated { templates } => {
            for tpl in templates {
                redact_in_place(&mut tpl.template_id, redactor);
                redact_in_place(&mut tpl.name, redactor);
                for b in &mut tpl.bindings {
                    if let cc_protocol::RoleSlot::Custom(custom_role) = &mut b.role {
                        redact_in_place(custom_role, redactor);
                    }
                    redact_in_place(&mut b.primary_triple.model_id, redactor);
                    if let Some(ch) = &mut b.channel_id {
                        redact_in_place(ch, redactor);
                    }
                    for fb in &mut b.fallback_triples {
                        redact_in_place(&mut fb.model_id, redactor);
                    }
                }
            }
        }
        DomainEvent::TeamTopologyUpdated { topology } => {
            redact_in_place(&mut topology.template_id, redactor);
            redact_in_place(&mut topology.template_name, redactor);
            for r in &mut topology.roles {
                if let cc_protocol::RoleSlot::Custom(custom_role) = &mut r.role {
                    redact_in_place(custom_role, redactor);
                }
                redact_in_place(&mut r.resolved_triple.model_id, redactor);
            }
            for sub in &mut topology.subtasks {
                if let cc_protocol::RoleSlot::Custom(custom_role) = &mut sub.role {
                    redact_in_place(custom_role, redactor);
                }
                redact_in_place(&mut sub.resolved_triple.model_id, redactor);
                if let Some(s) = &mut sub.summary {
                    redact_in_place(s, redactor);
                }
            }
            for prop in &mut topology.agents_md_proposals {
                if let cc_protocol::RoleSlot::Custom(custom_role) = &mut prop.proposed_by {
                    redact_in_place(custom_role, redactor);
                }
                redact_in_place(&mut prop.rationale, redactor);
                redact_in_place(&mut prop.unified_diff, redactor);
                redact_in_place(&mut prop.proposed_content, redactor);
                if let Some(by) = &mut prop.decided_by {
                    redact_in_place(by, redactor);
                }
            }
            if let Some(sup) = &mut topology.supervisor {
                if let Some(esc) = &mut sup.active_escalation {
                    if let Some(cc_protocol::RoleSlot::Custom(custom_role)) = &mut esc.raised_by {
                        redact_in_place(custom_role, redactor);
                    }
                    redact_in_place(&mut esc.summary, redactor);
                    if let Some(action) = &mut esc.suggested_action {
                        redact_in_place(action, redactor);
                    }
                }
                for note in &mut sup.recent_notes {
                    redact_in_place(&mut note.summary, redactor);
                }
            }
        }
        DomainEvent::AgentsMdSyncProposed { proposal } => {
            if let cc_protocol::RoleSlot::Custom(custom_role) = &mut proposal.proposed_by {
                redact_in_place(custom_role, redactor);
            }
            redact_in_place(&mut proposal.rationale, redactor);
            redact_in_place(&mut proposal.unified_diff, redactor);
            redact_in_place(&mut proposal.proposed_content, redactor);
            if let Some(by) = &mut proposal.decided_by {
                redact_in_place(by, redactor);
            }
        }
        DomainEvent::AgentsMdSyncDecided { decided_by, .. } => {
            if let Some(by) = decided_by {
                redact_in_place(by, redactor);
            }
        }
    }
}

fn guard_blocked_outcome(
    verdict: &SafetyVerdict,
    host_id: &str,
    redactor: &SecretRedactor,
) -> TurnOutcome {
    let safe_host = redactor.redact_cow(host_id).into_owned();
    let mut error = verdict
        .to_app_error(Some(safe_host.clone()), Some(HarnessKind::Claude))
        .unwrap_or_else(|| {
            AppError::from_code(
                ErrorCode::CommandBlockedByHostGuard,
                Some(safe_host),
                Some(HarnessKind::Claude),
            )
        });
    redact_in_place(&mut error.summary, redactor);
    if let Some(host) = &mut error.host_id {
        redact_in_place(host, redactor);
    }
    TurnOutcome::Failed {
        category: TurnErrorCategory::GuardBlocked,
        error,
        retryable: false,
        external_thread_id: None,
    }
}

fn readonly_violation_outcome(
    host_id: &str,
    tool_name: &str,
    redactor: &SecretRedactor,
) -> TurnOutcome {
    let safe_host = redactor.redact_cow(host_id).into_owned();
    let safe_tool = redactor.redact_cow(tool_name).into_owned();
    TurnOutcome::Failed {
        category: TurnErrorCategory::GuardBlocked,
        error: AppError {
            code: ErrorCode::CommandBlockedByHostGuard,
            host_id: Some(safe_host.clone()),
            harness: Some(HarnessKind::Claude),
            summary: format!(
                "当前任务处于只读审查模式，已阻断变更类工具调用：{safe_tool}（{safe_host} · Claude）"
            ),
            recovery: RecoveryAction {
                kind: "view_guard_detail".to_owned(),
                label: "查看拦截详情".to_owned(),
            },
            drift_conflict: None,
            conflict_files: None,
        },
        retryable: false,
        external_thread_id: None,
    }
}

impl ClaudeAdapter {
    async fn handle_complete_line(
        &self,
        line_bytes: &[u8],
        spec: &TurnSpec,
        sink: &EventSink,
        stdin: &mut Option<ChildStdin>,
        rt: &mut TurnStreamRuntime,
        cancel: &AdapterCancelToken,
    ) -> Option<TurnOutcome> {
        let Ok(line_str) = std::str::from_utf8(line_bytes) else {
            return None;
        };
        let trimmed = line_str.trim();
        if trimmed.is_empty() || !trimmed.starts_with('{') {
            return None;
        }
        let Ok(env) = serde_json::from_str::<ClaudeStreamEnvelope<'_>>(trimmed) else {
            return None;
        };

        if let Some(sid) = env.session_id.as_deref()
            && !sid.trim().is_empty()
        {
            rt.external_thread_id = Some(sid.trim().to_owned());
        }

        match env.kind.as_ref() {
            "system" => {
                // `system/init` already captured `session_id` above
            }
            "stream_event" => {
                if let Some(ev) = env.event
                    && ev.kind.as_ref() == "content_block_delta"
                    && let Some(delta) = ev.delta
                {
                    match delta.kind.as_ref() {
                        "thinking_delta" => {
                            if let Some(text) = delta.thinking
                                && !text.is_empty()
                            {
                                if !rt.thinking_open {
                                    rt.thinking_open = true;
                                    rt.thinking_started_at = Some(Instant::now());
                                }
                                rt.thinking_lines = rt
                                    .thinking_lines
                                    .saturating_add(text.matches('\n').count() as u32);
                                self.emit_redacted(
                                    sink,
                                    DomainEvent::ThinkingDelta {
                                        text: text.into_owned(),
                                    },
                                )
                                .await;
                            }
                        }
                        "text_delta" => {
                            if let Some(text) = delta.text
                                && !text.is_empty()
                            {
                                self.close_open_thinking(sink, rt).await;
                                if rt.message_started_at.is_none() {
                                    rt.message_started_at = Some(Instant::now());
                                }
                                rt.streamed_text.push_str(&text);
                                self.emit_redacted(
                                    sink,
                                    DomainEvent::MessageDelta {
                                        text: text.into_owned(),
                                    },
                                )
                                .await;
                            }
                        }
                        _ => {}
                    }
                }
            }
            "control_request" => {
                if let Some(req) = env.request
                    && req.subtype.as_deref() == Some("can_use_tool")
                {
                    let req_id = env.request_id.as_deref().unwrap_or("");
                    let tool_name = req.tool_name.as_deref().unwrap_or("");
                    let parsed = parse_tool_call(tool_name, req.input, &spec.worktree_path);

                    // 1. Layer-0 Constitutional Safety Guard (overrides even FullAuto, `S-10` + `S-11`)
                    if let Some(ref shell_cmd) = parsed.shell_command {
                        let verdict = self.config.safety_guard.evaluate(shell_cmd);
                        if verdict.is_blocked() {
                            if let Some(child_stdin) = stdin.as_mut() {
                                let _ = write_control_response(
                                    child_stdin,
                                    req_id,
                                    ClaudePermissionDecision::Deny {
                                        message: "Blocked by Layer-0 CommandSafetyGuard",
                                    },
                                )
                                .await;
                            }
                            return Some(guard_blocked_outcome(
                                &verdict,
                                &spec.host_id,
                                &self.redactor,
                            ));
                        }
                    }

                    // 2. ReadOnly task enforcement
                    if spec.permission_level == PermissionLevel::ReadOnly
                        && matches!(
                            parsed.category,
                            ToolCategory::FileEdit | ToolCategory::ShellExec
                        )
                    {
                        if let Some(child_stdin) = stdin.as_mut() {
                            let _ = write_control_response(
                                child_stdin,
                                req_id,
                                ClaudePermissionDecision::Deny {
                                    message: "Blocked: task permission_level is read_only",
                                },
                            )
                            .await;
                        }
                        return Some(readonly_violation_outcome(
                            &spec.host_id,
                            tool_name,
                            &self.redactor,
                        ));
                    }

                    // 3. Layer-1 `SafeCommandAstEvaluator` + `TurnApprovalHandler` in `Supervised` mode (`FD-3` / `S-13`)
                    if spec.permission_level == PermissionLevel::Supervised
                        && let Some(handler) = spec.approval_handler.as_ref()
                    {
                        let raw_input_json = req
                            .input
                            .map(|r| r.get().to_owned())
                            .unwrap_or_else(|| "{}".to_owned());

                        let (needs_approval, risk, session_trust_prefix) = match parsed.category {
                            ToolCategory::ReadOnly => (false, RiskLevel::Low, None),
                            ToolCategory::ShellExec => {
                                let cmd = parsed.shell_command.as_deref().unwrap_or("");
                                let ast = SafeCommandAstEvaluator::evaluate_shell_command(
                                    cmd,
                                    &spec.worktree_path,
                                    &spec.worktree_path,
                                    &spec.project_safe_commands,
                                    &rt.active_trust_rules,
                                );
                                (!ast.auto_allow, ast.risk, ast.session_trust_prefix)
                            }
                            ToolCategory::FileEdit => {
                                let raw_target = req
                                    .input
                                    .and_then(|r| {
                                        serde_json::from_str::<ClaudeToolInput<'_>>(r.get()).ok()
                                    })
                                    .and_then(|ti| {
                                        ti.file_path
                                            .or(ti.path)
                                            .or(ti.notebook_path)
                                            .map(|c| c.into_owned())
                                    })
                                    .unwrap_or_default();
                                let ast = SafeCommandAstEvaluator::evaluate_file_edit_trust(
                                    &raw_target,
                                    &spec.worktree_path,
                                    &rt.active_trust_rules,
                                );
                                (!ast.auto_allow, ast.risk, ast.session_trust_prefix)
                            }
                            ToolCategory::McpCall => (true, RiskLevel::Medium, None),
                        };

                        if needs_approval {
                            let req_payload = PendingToolApprovalRequest {
                                task_id: spec.task_id.clone(),
                                session_id: spec.session_id.clone(),
                                risk,
                                tool_name: tool_name.to_owned(),
                                input_json: raw_input_json,
                                supports_updated_input: true,
                                session_trust_prefix,
                                external_thread_id: rt.external_thread_id.clone(),
                            };
                            let wait_outcome = tokio::select! {
                                biased;
                                _ = cancel.cancelled() => {
                                    return Some(TurnOutcome::Interrupted {
                                        duration_ms: rt.started_at.elapsed().as_millis() as u64,
                                    });
                                }
                                res = handler.request_approval(req_payload) => res,
                            };

                            match wait_outcome {
                                ApprovalWaitOutcome::Approved {
                                    updated_input_json,
                                    added_trust_rule,
                                } => {
                                    if let Some(rule) = added_trust_rule {
                                        rt.active_trust_rules.push(rule);
                                    }
                                    if let Some(updated_str) = updated_input_json {
                                        // Defense-in-depth Layer-0 re-check on rewritten command before forwarding to CLI.
                                        if parsed.category == ToolCategory::ShellExec
                                            && let Ok(ti) = serde_json::from_str::<ClaudeToolInput<'_>>(&updated_str)
                                            && let Some(cmd) = ti.command.as_deref()
                                        {
                                            let verdict = self.config.safety_guard.evaluate(cmd);
                                            if verdict.is_blocked() {
                                                if let Some(child_stdin) = stdin.as_mut() {
                                                    let _ = write_control_response(
                                                        child_stdin,
                                                        req_id,
                                                        ClaudePermissionDecision::Deny {
                                                            message: "Blocked rewritten command by Layer-0 CommandSafetyGuard",
                                                        },
                                                    )
                                                    .await;
                                                }
                                                return Some(guard_blocked_outcome(
                                                    &verdict,
                                                    &spec.host_id,
                                                    &self.redactor,
                                                ));
                                            }
                                        }
                                        let boxed_raw = serde_json::value::RawValue::from_string(updated_str).ok();
                                        if let Some(child_stdin) = stdin.as_mut() {
                                            let _ = write_control_response(
                                                child_stdin,
                                                req_id,
                                                ClaudePermissionDecision::Allow {
                                                    updated_input: boxed_raw.as_deref().or(req.input),
                                                },
                                            )
                                            .await;
                                        }
                                    } else if let Some(child_stdin) = stdin.as_mut() {
                                        let _ = write_control_response(
                                            child_stdin,
                                            req_id,
                                            ClaudePermissionDecision::Allow {
                                                updated_input: req.input,
                                            },
                                        )
                                        .await;
                                    }
                                    return None;
                                }
                                ApprovalWaitOutcome::Rejected { reason } => {
                                    if let Some(child_stdin) = stdin.as_mut() {
                                        let _ = write_control_response(
                                            child_stdin,
                                            req_id,
                                            ClaudePermissionDecision::Deny { message: &reason },
                                        )
                                        .await;
                                    }
                                    return None;
                                }
                                ApprovalWaitOutcome::Hibernated { approval_id } => {
                                    // Trigger clean `ProcessTreeGuard` reap of the idle CLI child (`FD-3` §3.3).
                                    return Some(TurnOutcome::Hibernated {
                                        approval_id,
                                        external_thread_id: rt.external_thread_id.clone(),
                                        duration_ms: rt.started_at.elapsed().as_millis() as u64,
                                    });
                                }
                            }
                        }
                    }

                    // 4. Auto-allow (ReadOnly / safe_commands / session trust / FullAuto / standalone S-11)
                    if let Some(child_stdin) = stdin.as_mut() {
                        let _ = write_control_response(
                            child_stdin,
                            req_id,
                            ClaudePermissionDecision::Allow {
                                updated_input: req.input,
                            },
                        )
                        .await;
                    }
                }
            }
            "assistant" => {
                if let Some(msg) = env.message {
                    if let Some(ref usage) = msg.usage {
                        rt.note_usage(usage);
                    }
                    for block in msg.content {
                        match block.kind.as_ref() {
                            "thinking" => {
                                let thinking = block.thinking.unwrap_or_default();
                                if !thinking.is_empty() && !rt.thinking_open {
                                    rt.thinking_open = true;
                                    rt.thinking_started_at = Some(Instant::now());
                                    rt.thinking_lines = count_lines_non_empty(&thinking).max(1);
                                    self.emit_redacted(
                                        sink,
                                        DomainEvent::ThinkingDelta {
                                            text: thinking.into_owned(),
                                        },
                                    )
                                    .await;
                                }
                                self.close_open_thinking(sink, rt).await;
                            }
                            "tool_use" => {
                                let Some(id) = block.id else { continue };
                                let Some(name) = block.name else { continue };
                                self.close_open_thinking(sink, rt).await;
                                let parsed =
                                    parse_tool_call(&name, block.input, &spec.worktree_path);

                                // Layer-0 Safety Guard check even if Claude did not send `control_request`
                                // (e.g. `FullAuto` / `--permission-mode bypassPermissions`, `S-11` §一 #1).
                                if let Some(ref shell_cmd) = parsed.shell_command {
                                    let verdict = self.config.safety_guard.evaluate(shell_cmd);
                                    if verdict.is_blocked() {
                                        return Some(guard_blocked_outcome(
                                            &verdict,
                                            &spec.host_id,
                                            &self.redactor,
                                        ));
                                    }
                                }

                                if spec.permission_level == PermissionLevel::ReadOnly
                                    && matches!(
                                        parsed.category,
                                        ToolCategory::FileEdit | ToolCategory::ShellExec
                                    )
                                {
                                    return Some(readonly_violation_outcome(
                                        &spec.host_id,
                                        &name,
                                        &self.redactor,
                                    ));
                                }

                                let call_id = id.into_owned();
                                if !rt.active_tools.contains_key(&call_id) {
                                    rt.active_tool_order.push(call_id.clone());
                                    rt.active_tools.insert(
                                        call_id.clone(),
                                        ActiveToolState {
                                            category: parsed.category,
                                            started_at: Instant::now(),
                                            emitted_bytes: 0,
                                            truncated: false,
                                            file_edit_meta: parsed.file_edit_meta,
                                        },
                                    );
                                    self.emit_redacted(
                                        sink,
                                        DomainEvent::ToolCallStarted {
                                            call_id,
                                            category: parsed.category,
                                            title: parsed.title,
                                            summary: parsed.summary,
                                        },
                                    )
                                    .await;
                                }
                            }
                            "text" => {
                                let text = block.text.unwrap_or_default();
                                self.close_open_thinking(sink, rt).await;
                                let full_text = if !text.is_empty() {
                                    text.into_owned()
                                } else {
                                    std::mem::take(&mut rt.streamed_text)
                                };
                                if !full_text.is_empty() {
                                    if rt.streamed_text.is_empty() {
                                        self.emit_redacted(
                                            sink,
                                            DomainEvent::MessageDelta {
                                                text: full_text.clone(),
                                            },
                                        )
                                        .await;
                                    } else {
                                        rt.streamed_text.clear();
                                    }
                                    let elapsed_sec = rt
                                        .message_started_at
                                        .take()
                                        .map(|t| t.elapsed().as_secs_f32())
                                        .unwrap_or(0.25)
                                        .max(0.25);
                                    let approx_tokens = (full_text.len() as f32 / 3.2).max(1.0);
                                    let tps = ((approx_tokens / elapsed_sec) * 10.0).round() / 10.0;
                                    rt.emitted_any_message_completed = true;
                                    self.emit_redacted(
                                        sink,
                                        DomainEvent::MessageCompleted { full_text, tps },
                                    )
                                    .await;
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            "tool_progress" => {
                let maybe_chunk = env.delta.or(env.output).or(env.content);
                if let Some(chunk) = maybe_chunk
                    && !chunk.is_empty()
                    && let Some(call_id) = env
                        .tool_use_id
                        .map(Cow::into_owned)
                        .or_else(|| rt.latest_active_call_id())
                {
                    self.emit_bounded_tool_chunk(sink, rt, &call_id, &chunk)
                        .await;
                }
            }
            "user" => {
                let meta_exit = env
                    .tool_use_result
                    .as_ref()
                    .and_then(|m| m.exit_code.or(m.return_code));
                let meta_interrupted = env
                    .tool_use_result
                    .as_ref()
                    .is_some_and(|m| m.interrupted);
                let meta_combined = env.tool_use_result.as_ref().map(|m| {
                    let mut combined = String::new();
                    if let Some(ref out) = m.stdout
                        && !out.is_empty()
                    {
                        combined.push_str(out);
                    }
                    if let Some(ref err) = m.stderr
                        && !err.is_empty()
                    {
                        if !combined.is_empty() && !combined.ends_with('\n') {
                            combined.push('\n');
                        }
                        combined.push_str(err);
                    }
                    combined
                });

                if let Some(msg) = env.message {
                    for block in msg.content {
                        if block.kind.as_ref() == "tool_result"
                            && let Some(tool_use_id) = block.tool_use_id
                        {
                            let call_id = tool_use_id.into_owned();
                            let is_error = block.is_error;
                            let mut output_text = block.content.unwrap_or_default();
                            if output_text.is_empty()
                                && let Some(ref fallback) = meta_combined
                                && !fallback.is_empty()
                            {
                                output_text = fallback.clone();
                            }

                            let is_shell = rt
                                .active_tools
                                .get(&call_id)
                                .is_some_and(|st| st.category == ToolCategory::ShellExec);
                            let fallback_exit = if is_shell {
                                Some(if is_error || meta_interrupted { 1 } else { 0 })
                            } else {
                                None
                            };
                            let parsed_exit = meta_exit
                                .or_else(|| parse_exit_code_from_text(&output_text))
                                .or(fallback_exit);
                            let ok = !is_error
                                && !meta_interrupted
                                && parsed_exit.map(|c| c == 0).unwrap_or(true);

                            if !output_text.is_empty() {
                                self.emit_bounded_tool_chunk(sink, rt, &call_id, &output_text)
                                    .await;
                            }

                            let (duration_ms, output_truncated, file_meta) =
                                if let Some(state) = rt.active_tools.remove(&call_id) {
                                    (
                                        state.started_at.elapsed().as_millis() as u64,
                                        state.truncated,
                                        state.file_edit_meta,
                                    )
                                } else {
                                    (0, false, None)
                                };

                            if let Some(meta) = file_meta {
                                if output_text.is_empty() {
                                    self.emit_redacted(
                                        sink,
                                        DomainEvent::ToolCallOutputDelta {
                                            call_id: call_id.clone(),
                                            chunk: meta.preview_summary,
                                        },
                                    )
                                    .await;
                                }
                                if ok {
                                    self.emit_redacted(
                                        sink,
                                        DomainEvent::FileEdited {
                                            rel_path: meta.rel_path,
                                            additions: meta.additions,
                                            deletions: meta.deletions,
                                        },
                                    )
                                    .await;
                                }
                            }

                            self.emit_redacted(
                                sink,
                                DomainEvent::ToolCallCompleted {
                                    call_id,
                                    ok,
                                    duration_ms,
                                    exit_code: parsed_exit,
                                    output_truncated,
                                },
                            )
                            .await;
                        }
                    }
                }
            }
            "result" => {
                self.close_open_thinking(sink, rt).await;
                if let Some(ref usage) = env.usage {
                    rt.note_usage(usage);
                }
                rt.result_seen = true;
                rt.result_duration_ms = env.duration_ms;
                let subtype = env.subtype.as_deref().unwrap_or("success");
                let is_err = env.is_error || subtype != "success";
                rt.result_is_error = is_err;
                if is_err {
                    let detail = env
                        .error
                        .as_deref()
                        .or(env.result.as_deref())
                        .unwrap_or(subtype);
                    rt.result_error_text = Some(detail.to_owned());
                } else if let Some(res_text) = env.result
                    && !res_text.trim().is_empty()
                {
                    rt.result_success_text = Some(res_text.into_owned());
                }
            }
            _ => {}
        }

        None
    }

    async fn handle_truncated_line(
        &self,
        prefix: &[u8],
        sink: &EventSink,
        rt: &mut TurnStreamRuntime,
    ) {
        let (parsed_call_id, is_error, excerpt) = extract_truncated_content_preview(prefix);
        let Some(call_id) = parsed_call_id.or_else(|| rt.latest_active_call_id()) else {
            return;
        };

        let mut chunk = self.redact(&excerpt);
        if !chunk.is_empty() && !chunk.ends_with('\n') {
            chunk.push('\n');
        }
        chunk.push_str(TRUNCATED_OUTPUT_MARKER);

        self.emit_redacted(
            sink,
            DomainEvent::ToolCallOutputDelta {
                call_id: call_id.clone(),
                chunk,
            },
        )
        .await;

        let (duration_ms, is_shell) = if let Some(state) = rt.active_tools.remove(&call_id) {
            (
                state.started_at.elapsed().as_millis() as u64,
                state.category == ToolCategory::ShellExec,
            )
        } else {
            (0, false)
        };
        let exit_code = if is_shell {
            Some(if is_error { 1 } else { 0 })
        } else {
            None
        };

        self.emit_redacted(
            sink,
            DomainEvent::ToolCallCompleted {
                call_id,
                ok: !is_error,
                duration_ms,
                exit_code,
                output_truncated: true,
            },
        )
        .await;
    }

    async fn emit_bounded_tool_chunk(
        &self,
        sink: &EventSink,
        rt: &mut TurnStreamRuntime,
        call_id: &str,
        raw_chunk: &str,
    ) {
        let limit = self.config.max_line_bytes;
        let Some(state) = rt.active_tools.get_mut(call_id) else {
            // Tool was not pre-tracked; still apply single-chunk byte cap & redaction
            if raw_chunk.len() > limit {
                let mut end = limit.min(TRUNCATED_LINE_PREVIEW_BYTES);
                while end > 0 && !raw_chunk.is_char_boundary(end) {
                    end -= 1;
                }
                let truncated = format!("{}\n{TRUNCATED_OUTPUT_MARKER}", &raw_chunk[..end]);
                self.emit_redacted(
                    sink,
                    DomainEvent::ToolCallOutputDelta {
                        call_id: call_id.to_owned(),
                        chunk: truncated,
                    },
                )
                .await;
            } else {
                self.emit_redacted(
                    sink,
                    DomainEvent::ToolCallOutputDelta {
                        call_id: call_id.to_owned(),
                        chunk: raw_chunk.to_owned(),
                    },
                )
                .await;
            }
            return;
        };

        if state.truncated {
            return;
        }
        let remaining = limit.saturating_sub(state.emitted_bytes);
        if raw_chunk.len() <= remaining {
            state.emitted_bytes = state.emitted_bytes.saturating_add(raw_chunk.len());
            self.emit_redacted(
                sink,
                DomainEvent::ToolCallOutputDelta {
                    call_id: call_id.to_owned(),
                    chunk: raw_chunk.to_owned(),
                },
            )
            .await;
        } else {
            state.truncated = true;
            state.emitted_bytes = limit;
            let mut end = remaining.min(TRUNCATED_LINE_PREVIEW_BYTES);
            while end > 0 && !raw_chunk.is_char_boundary(end) {
                end -= 1;
            }
            let mut out = raw_chunk[..end].to_owned();
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(TRUNCATED_OUTPUT_MARKER);
            self.emit_redacted(
                sink,
                DomainEvent::ToolCallOutputDelta {
                    call_id: call_id.to_owned(),
                    chunk: out,
                },
            )
            .await;
        }
    }

    async fn close_open_thinking(&self, sink: &EventSink, rt: &mut TurnStreamRuntime) {
        if !rt.thinking_open {
            return;
        }
        rt.thinking_open = false;
        let duration_ms = rt
            .thinking_started_at
            .take()
            .map(|t| t.elapsed().as_millis() as u64)
            .unwrap_or(100)
            .max(1);
        let summary_lines = rt.thinking_lines.max(1);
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

impl HarnessAdapter for ClaudeAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Claude
    }

    async fn probe_capabilities(&self) -> Result<HarnessCapabilities, AdapterError> {
        let Some(binary) = self.resolve_binary() else {
            return Err(AdapterError::NotInstalled {
                detail: "宿主机未检测到目标执行器 CLI，请先完成安装".to_owned(),
            });
        };

        let mut cmd = Command::new(&binary);
        cmd.arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("NO_COLOR", "1")
            .kill_on_drop(true);
        if let Some(ref home) = self.config.home_dir {
            cmd.env("HOME", home);
            cmd.env("USERPROFILE", home);
        }

        let output = tokio::time::timeout(self.config.probe_timeout, cmd.output())
            .await
            .map_err(|_| AdapterError::BootTimeout {
                detail: "Claude Code 版本探测超时".to_owned(),
            })?
            .map_err(|e| AdapterError::ExecutionFailed {
                detail: self.redact(&format!("无法执行 claude --version: {e}")),
            })?;

        let combined = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let scrubbed = self.redact(&combined);
        let cli_version =
            extract_semantic_version(&scrubbed).unwrap_or_else(|| "unknown".to_owned());

        Ok(HarnessCapabilities {
            harness: HarnessKind::Claude,
            cli_version,
            models: vec![
                "claude-sonnet-4-6".to_owned(),
                "claude-opus-4-6".to_owned(),
            ],
            steer_mode: SteerMode::NativeLive,
            supports_updated_input: true,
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
            return Ok(TurnOutcome::Failed {
                category: TurnErrorCategory::ProcessCrashed,
                error: AppError::from_code(
                    ErrorCode::HarnessNotInstalled,
                    Some(self.redact(&spec.host_id)),
                    Some(HarnessKind::Claude),
                ),
                retryable: false,
                external_thread_id: spec.external_thread_id.clone(),
            });
        };

        let mut cmd = Command::new(&binary);
        cmd.args([
            "-p",
            "--verbose",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
        ]);
        if self.config.include_partial_messages {
            cmd.arg("--include-partial-messages");
        }
        if !spec.triple.model_id.trim().is_empty() {
            cmd.args(["--model", spec.triple.model_id.trim()]);
        }
        if let Some(ref ext_id) = spec.external_thread_id
            && !ext_id.trim().is_empty()
        {
            cmd.args(["--resume", ext_id.trim()]);
        }
        if let Some(ref mcp_cfg) = spec.mcp_stdio {
            let mcp_json = build_claude_mcp_config_json(mcp_cfg);
            cmd.args(["--mcp-config", &mcp_json]);
        }
        match spec.permission_level {
            PermissionLevel::ReadOnly => {
                cmd.args([
                    "--permission-mode",
                    "plan",
                    "--disallowedTools",
                    "Bash,Edit,MultiEdit,Write,NotebookEdit",
                ]);
            }
            PermissionLevel::Supervised => {
                cmd.args(["--permission-mode", "default"]);
            }
            PermissionLevel::FullAuto => {
                cmd.args(["--permission-mode", "bypassPermissions"]);
            }
        }

        if spec.worktree_path.is_dir() {
            cmd.current_dir(&spec.worktree_path);
        }
        if let Some(ref home) = self.config.home_dir {
            cmd.env("HOME", home);
            cmd.env("USERPROFILE", home);
        }
        if let Some(dir) = crate::harness::resolve_channel_config_dir(
            HarnessKind::Claude,
            &spec.channel_id,
            &self.config.channel_dirs,
            self.config.home_dir.as_deref(),
        ) {
            cmd.env(
                crate::harness::env_var_for_harness(HarnessKind::Claude),
                dir,
            );
        }
        cmd.env("NO_COLOR", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        configure_tokio_command_process_group(&mut cmd);

        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok(TurnOutcome::Failed {
                    category: TurnErrorCategory::ProcessCrashed,
                    error: AppError::from_code(
                        ErrorCode::HarnessNotInstalled,
                        Some(self.redact(&spec.host_id)),
                        Some(HarnessKind::Claude),
                    ),
                    retryable: false,
                    external_thread_id: spec.external_thread_id.clone(),
                });
            }
            Err(err) => {
                return Err(AdapterError::ExecutionFailed {
                    detail: self.redact(&format!("启动 Claude Code CLI 失败: {err}")),
                });
            }
        };

        let pid = child.id().unwrap_or(0);
        let guard_box = create_native_process_tree_guard(self.config.pids_dir.clone()).map_err(
            |e| AdapterError::Internal {
                detail: self.redact(&format!("创建 ProcessTreeGuard 失败: {e}")),
            },
        )?;
        let guard: Arc<dyn crate::process_guard::ProcessTreeGuard> = Arc::from(guard_box);
        if pid > 0
            && let Err(attach_err) = guard.attach(pid)
        {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err(AdapterError::Internal {
                detail: self.redact(&format!("绑定 ProcessTreeGuard 失败: {attach_err}")),
            });
        }

        let mut stdin = child.stdin.take();
        let stdout = child.stdout.take().ok_or_else(|| AdapterError::Internal {
            detail: "Claude Code stdout pipe unavailable".to_owned(),
        })?;
        let stderr = child.stderr.take();

        // Drain stderr concurrently into a bounded ring tail so child never blocks on stderr pipe.
        let stderr_handle = tokio::spawn(async move {
            let mut tail = Vec::new();
            if let Some(mut err_pipe) = stderr {
                let mut buf = [0u8; 4096];
                while let Ok(n) = err_pipe.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    tail.extend_from_slice(&buf[..n]);
                    if tail.len() > MAX_STDERR_TAIL_BYTES {
                        let excess = tail.len() - MAX_STDERR_TAIL_BYTES;
                        tail.drain(..excess);
                    }
                }
            }
            String::from_utf8_lossy(&tail).into_owned()
        });

        let mut rt = TurnStreamRuntime::new(
            spec.external_thread_id.clone(),
            spec.session_trust_rules.clone(),
        );

        // Write initial user prompt (plus budgeted `@file`/`@dir` context & native base64 image blocks)
        // as a `stream-json` frame on `stdin` (`FD-2` §2.2–§2.3).
        if let Some(child_stdin) = stdin.as_mut()
            && let Err(write_err) = write_stdin_multimodal_user_frame(
                child_stdin,
                &spec.prompt,
                spec.expanded_context.as_deref(),
                &spec.image_attachments,
            )
            .await
        {
            drop(stdin.take());
            terminate_guard_async(Arc::clone(&guard)).await;
            let _ = child.wait().await;
            let stderr_text = stderr_handle.await.unwrap_or_default();
            let combined = format!("{stderr_text}\n{write_err}");
            let (category, error, retryable) =
                classify_claude_error(&combined, &spec.host_id, &self.redactor);
            return Ok(TurnOutcome::Failed {
                category,
                error,
                retryable,
                external_thread_id: rt.external_thread_id.clone(),
            });
        }

        let mut reader = BoundedLineReader::new(stdout, self.config.max_line_bytes);
        let mut early_outcome: Option<TurnOutcome> = None;
        let mut steer_open = true;

        loop {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    drop(stdin.take());
                    terminate_guard_async(Arc::clone(&guard)).await;
                    let _ = child.wait().await;
                    let _ = stderr_handle.await;
                    return Ok(TurnOutcome::Interrupted {
                        duration_ms: rt.started_at.elapsed().as_millis() as u64,
                    });
                }
                maybe_steer = steer_rx.recv(), if steer_open && stdin.is_some() => {
                    match maybe_steer {
                        Some(sig) => {
                            if let Some(child_stdin) = stdin.as_mut()
                                && write_stdin_user_frame(child_stdin, &sig.text).await.is_ok()
                            {
                                self.emit_redacted(
                                    &sink,
                                    DomainEvent::TurnSteered {
                                        turn_seq: spec.turn_seq,
                                        mode: SteerMode::NativeLive,
                                        text: sig.text,
                                        waiting_tool_call_id: None,
                                    },
                                )
                                .await;
                            }
                        }
                        None => {
                            steer_open = false;
                        }
                    }
                }
                line_res = reader.next_line() => {
                    match line_res {
                        Ok(Some(BoundedLine::Complete(bytes))) => {
                            if let Some(outcome) = self
                                .handle_complete_line(
                                    &bytes, &spec, &sink, &mut stdin, &mut rt, &cancel,
                                )
                                .await
                            {
                                early_outcome = Some(outcome);
                                break;
                            }
                            if rt.result_seen && stdin.is_some() {
                                // Drain any buffered steers before closing stdin so Claude gets EOF cleanly
                                while let Ok(sig) = steer_rx.try_recv() {
                                    if let Some(child_stdin) = stdin.as_mut()
                                        && write_stdin_user_frame(child_stdin, &sig.text).await.is_ok()
                                    {
                                        self.emit_redacted(
                                            &sink,
                                            DomainEvent::TurnSteered {
                                                turn_seq: spec.turn_seq,
                                                mode: SteerMode::NativeLive,
                                                text: sig.text,
                                                waiting_tool_call_id: None,
                                            },
                                        )
                                        .await;
                                    }
                                }
                                drop(stdin.take());
                            }
                        }
                        Ok(Some(BoundedLine::Truncated { prefix, .. })) => {
                            self.handle_truncated_line(&prefix, &sink, &mut rt).await;
                        }
                        Ok(None) => break,
                        Err(_) => break,
                    }
                }
            }
        }

        drop(stdin.take());

        if let Some(outcome) = early_outcome {
            terminate_guard_async(Arc::clone(&guard)).await;
            let _ = child.wait().await;
            let _ = stderr_handle.await;
            return Ok(outcome);
        }

        // Wait briefly for graceful process exit after EOF, otherwise atomically reap process tree.
        let exit_status = match tokio::time::timeout(POST_RESULT_EXIT_GRACE, child.wait()).await {
            Ok(Ok(status)) => Some(status),
            _ => {
                terminate_guard_async(Arc::clone(&guard)).await;
                child.wait().await.ok()
            }
        };
        let stderr_text = stderr_handle.await.unwrap_or_default();

        self.close_open_thinking(&sink, &mut rt).await;

        if cancel.is_cancelled() {
            return Ok(TurnOutcome::Interrupted {
                duration_ms: rt.started_at.elapsed().as_millis() as u64,
            });
        }

        if rt.result_is_error {
            let detail = format!(
                "{}\n{}",
                rt.result_error_text.as_deref().unwrap_or(""),
                stderr_text
            );
            let (category, error, retryable) =
                classify_claude_error(&detail, &spec.host_id, &self.redactor);
            if category == TurnErrorCategory::RateLimitExhausted {
                let channel = if spec.channel_id.trim().is_empty() {
                    "default".to_owned()
                } else {
                    spec.channel_id.trim().to_owned()
                };
                self.emit_redacted(
                    &sink,
                    DomainEvent::QuotaUpdated {
                        harness: HarnessKind::Claude,
                        channel_id: channel,
                        usage_pct: 100.0,
                        health: cc_protocol::QuotaHealth::Exhausted,
                        resets_at_ms: None,
                    },
                )
                .await;
            }
            return Ok(TurnOutcome::Failed {
                category,
                error,
                retryable,
                external_thread_id: rt.external_thread_id.clone(),
            });
        }

        if !rt.result_seen && !exit_status.is_some_and(|s| s.success()) {
            let (category, error, retryable) =
                classify_claude_error(&stderr_text, &spec.host_id, &self.redactor);
            if category == TurnErrorCategory::RateLimitExhausted {
                let channel = if spec.channel_id.trim().is_empty() {
                    "default".to_owned()
                } else {
                    spec.channel_id.trim().to_owned()
                };
                self.emit_redacted(
                    &sink,
                    DomainEvent::QuotaUpdated {
                        harness: HarnessKind::Claude,
                        channel_id: channel,
                        usage_pct: 100.0,
                        health: cc_protocol::QuotaHealth::Exhausted,
                        resets_at_ms: None,
                    },
                )
                .await;
            }
            return Ok(TurnOutcome::Failed {
                category,
                error,
                retryable,
                external_thread_id: rt.external_thread_id.clone(),
            });
        }

        if !rt.emitted_any_message_completed {
            let fallback_text = if !rt.streamed_text.is_empty() {
                std::mem::take(&mut rt.streamed_text)
            } else {
                rt.result_success_text.take().unwrap_or_default()
            };
            if !fallback_text.is_empty() {
                self.emit_redacted(
                    &sink,
                    DomainEvent::MessageCompleted {
                        full_text: fallback_text,
                        tps: 60.0,
                    },
                )
                .await;
            }
        }

        Ok(TurnOutcome::Completed {
            token_in: rt.token_in,
            token_out: rt.token_out,
            context_usage_pct: rt.context_usage_pct(),
            duration_ms: rt
                .result_duration_ms
                .unwrap_or_else(|| rt.started_at.elapsed().as_millis() as u64),
            external_thread_id: rt.external_thread_id,
        })
    }

    async fn extract_authoritative_handoff(
        &self,
        session_anchor: &str,
        worktree: &Path,
    ) -> Result<Option<String>, AdapterError> {
        let anchor = session_anchor.trim();
        if anchor.is_empty() {
            return Ok(None);
        }
        let Some(binary) = self.resolve_binary() else {
            return Err(AdapterError::NotInstalled {
                detail: "宿主机未检测到已安装的 Claude Code CLI".to_owned(),
            });
        };

        let mut cmd = Command::new(&binary);
        cmd.args([
            "-p",
            "--verbose",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--resume",
            anchor,
            "--permission-mode",
            "plan",
            "--disallowedTools",
            "Bash,Edit,MultiEdit,Write,NotebookEdit",
        ]);
        if worktree.is_dir() {
            cmd.current_dir(worktree);
        }
        if let Some(ref home) = self.config.home_dir {
            cmd.env("HOME", home);
            cmd.env("USERPROFILE", home);
        }
        cmd.env("NO_COLOR", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        configure_tokio_command_process_group(&mut cmd);

        let mut child = cmd.spawn().map_err(|e| AdapterError::ExecutionFailed {
            detail: self.redact(&format!("启动 Claude Code 只读 /handoff 进程失败：{e}")),
        })?;
        let guard: Arc<dyn crate::process_guard::ProcessTreeGuard> = Arc::from(
            create_native_process_tree_guard(self.config.pids_dir.clone()).map_err(|e| {
                AdapterError::ExecutionFailed {
                    detail: format!("创建 ProcessTreeGuard 失败：{e}"),
                }
            })?,
        );
        if let Some(pid) = child.id()
            && let Err(attach_err) = guard.attach(pid)
        {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err(AdapterError::ExecutionFailed {
                detail: format!("绑定 ProcessTreeGuard 失败：{attach_err}"),
            });
        }

        let Some(mut child_stdin) = child.stdin.take() else {
            terminate_guard_async(Arc::clone(&guard)).await;
            let _ = child.wait().await;
            return Ok(None);
        };
        let Some(stdout) = child.stdout.take() else {
            drop(child_stdin);
            terminate_guard_async(Arc::clone(&guard)).await;
            let _ = child.wait().await;
            return Ok(None);
        };

        let mut reader = BoundedLineReader::new(stdout, self.config.max_line_bytes);
        let extracted = tokio::time::timeout(self.config.handoff_timeout, async {
            if write_stdin_user_frame(&mut child_stdin, "/handoff")
                .await
                .is_err()
            {
                return None;
            }
            drop(child_stdin);

            let mut streamed = String::new();
            let mut assistant_text = String::new();
            let mut result_text: Option<String> = None;
            let mut result_is_error = false;

            while let Ok(Some(line)) = reader.next_line().await {
                let bytes = match line {
                    BoundedLine::Complete(b) => b,
                    BoundedLine::Truncated { prefix, .. } => prefix,
                };
                let Ok(text_line) = std::str::from_utf8(&bytes) else {
                    continue;
                };
                let trimmed = text_line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let Ok(env) = serde_json::from_str::<ClaudeStreamEnvelope<'_>>(trimmed) else {
                    continue;
                };
                match env.kind.as_ref() {
                    "stream_event" => {
                        if let Some(se) = env.event
                            && se.kind.as_ref() == "content_block_delta"
                            && let Some(delta) = se.delta
                            && delta.kind.as_ref() == "text_delta"
                            && let Some(t) = delta.text
                        {
                            streamed.push_str(&t);
                        }
                    }
                    "assistant" => {
                        if let Some(msg) = env.message {
                            for blk in msg.content {
                                if blk.kind.as_ref() == "text"
                                    && let Some(t) = blk.text
                                {
                                    assistant_text.push_str(&t);
                                }
                            }
                        }
                    }
                    "result" => {
                        result_is_error = env.is_error;
                        if !env.is_error
                            && let Some(res) = env.result
                            && !res.trim().is_empty()
                        {
                            result_text = Some(res.into_owned());
                        }
                        break;
                    }
                    _ => {}
                }
            }

            if result_is_error {
                return None;
            }
            let chosen = if !assistant_text.trim().is_empty() {
                assistant_text
            } else if !streamed.trim().is_empty() {
                streamed
            } else {
                result_text.unwrap_or_default()
            };
            if chosen.trim().is_empty() {
                None
            } else {
                Some(chosen)
            }
        })
        .await;

        terminate_guard_async(Arc::clone(&guard)).await;
        let _ = tokio::time::timeout(POST_RESULT_EXIT_GRACE, child.wait()).await;

        match extracted {
            Ok(Some(raw)) => Ok(Some(self.redactor.redact_cow(&raw).into_owned())),
            Ok(None) | Err(_) => Ok(None),
        }
    }

    async fn probe_quota(&self) -> Result<Vec<QuotaSample>, AdapterError> {
        Ok(vec![QuotaSample {
            harness: HarnessKind::Claude,
            channel_id: "claude-default".to_owned(),
            usage_pct: 0.0,
            health: QuotaHealth::Healthy,
            resets_at_ms: None,
        }])
    }
}

fn build_claude_mcp_config_json(mcp_cfg: &crate::harness::McpStdioServerConfig) -> String {
    let env_map: std::collections::BTreeMap<&str, &str> = mcp_cfg
        .env
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    serde_json::json!({
        "mcpServers": {
            mcp_cfg.name.as_str(): {
                "command": mcp_cfg.command.to_string_lossy(),
                "args": mcp_cfg.args,
                "env": env_map,
            }
        }
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn bounded_line_reader_caps_oversized_single_line_without_oom() {
        let mut payload = Vec::with_capacity(10 * 1024);
        payload.extend_from_slice(br#"{"type":"user","tool_use_id":"call-big","content":""#);
        payload.extend(std::iter::repeat_n(b'A', 8 * 1024));
        payload.extend_from_slice(b"\"}\n{\"ok\":true}\n");

        let mut reader = BoundedLineReader::new(&payload[..], 2048);
        let first = reader
            .next_line()
            .await
            .expect("read first")
            .expect("first line");
        match first {
            BoundedLine::Truncated {
                prefix,
                total_bytes,
            } => {
                assert_eq!(prefix.len(), 2048);
                assert!(total_bytes > 8000);
            }
            BoundedLine::Complete(_) => panic!("expected truncated line"),
        }

        let second = reader
            .next_line()
            .await
            .expect("read second")
            .expect("second line");
        assert_eq!(second, BoundedLine::Complete(br#"{"ok":true}"#.to_vec()));
        assert_eq!(reader.next_line().await.expect("eof"), None);
    }

    #[tokio::test]
    async fn bounded_line_reader_is_cancel_safe_across_select_wakeups() {
        let (mut writer, reader_stream) = tokio::io::duplex(256);
        let mut reader = BoundedLineReader::new(reader_stream, 4096);
        let (wake_tx, mut wake_rx) = tokio::sync::mpsc::channel::<()>(2);

        // Write first half of a JSON line without trailing newline
        writer.write_all(br#"{"method":"turn/comp"#).await.expect("write half 1");

        // Trigger a `tokio::select!` wakeup while `next_line()` is suspended after buffering half 1.
        // `biased;` with `reader.next_line()` first guarantees half 1 is always buffered into `self.pending_line`
        // before `wake_rx.recv()` wins and cancels the `next_line()` future.
        wake_tx.send(()).await.expect("wake");
        tokio::select! {
            biased;
            _ = reader.next_line() => panic!("line should not complete before newline"),
            _ = wake_rx.recv() => {}
        }

        // Write the second half + newline and verify ZERO bytes were dropped
        writer.write_all(b"leted\",\"ok\":true}\n").await.expect("write half 2");
        let line = reader
            .next_line()
            .await
            .expect("read combined")
            .expect("some line");
        assert_eq!(
            line,
            BoundedLine::Complete(br#"{"method":"turn/completed","ok":true}"#.to_vec())
        );
    }

    #[test]
    fn claude_mcp_config_json_includes_command_args_and_env() {
        let cfg = crate::harness::McpStdioServerConfig {
            name: "cc-local-orchestrator".to_owned(),
            command: PathBuf::from("cc-daemon"),
            args: vec![
                "mcp-stdio".to_owned(),
                "--task".to_owned(),
                "task-s24".to_owned(),
                "--role".to_owned(),
                "orchestrator".to_owned(),
            ],
            env: vec![("CC_MCP_SOCKET".to_owned(), "/tmp/cc.sock".to_owned())],
        };
        let json_str = build_claude_mcp_config_json(&cfg);
        let parsed: serde_json::Value = serde_json::from_str(&json_str).expect("valid mcp json");
        assert_eq!(
            parsed["mcpServers"]["cc-local-orchestrator"]["command"],
            "cc-daemon"
        );
        assert_eq!(
            parsed["mcpServers"]["cc-local-orchestrator"]["args"][0],
            "mcp-stdio"
        );
        assert_eq!(
            parsed["mcpServers"]["cc-local-orchestrator"]["env"]["CC_MCP_SOCKET"],
            "/tmp/cc.sock"
        );
    }
}
