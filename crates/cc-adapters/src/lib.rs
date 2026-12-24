//! L3 Host adapters: `HarnessAdapter` seam, `ScriptedMockHarness` (`S-06`),
//! CLI Harness drivers (`S-11`/`S-17`/`S-18`/`S-19`), PTY/ProcessTreeGuard, CommandSafetyGuard,
//! and Git/Diff inspector.

#![cfg_attr(not(windows), forbid(unsafe_code))]

pub mod agy_acp;
pub mod claude;
pub mod codex;
pub mod doctor;
pub mod droid_acp;
pub mod external_scanner;
pub mod harness;
pub mod mock;
pub mod process_guard;
pub mod pty;
pub mod safe_cmd_ast;
pub mod safety_guard;

pub use agy_acp::{
    AgyAcpAdapter, AgyAcpAdapterConfig, DEFAULT_ACP_BOOT_TIMEOUT, DEFAULT_SOFT_PREEMPT_WAIT_BUDGET,
    default_agy_fallback_models, normalize_agy_model_id, probe_agy_models_fast,
};
pub use claude::{
    ClaudeAdapter, ClaudeAdapterConfig, DEFAULT_MAX_LINE_BYTES, TRUNCATED_OUTPUT_MARKER,
};
pub use codex::{
    CodexAdapter, CodexAdapterConfig, DEFAULT_CODEX_BOOT_TIMEOUT, clamp_codex_effort,
    default_codex_fallback_models, effort_to_codex_wire, normalize_codex_model_id,
    probe_codex_models_fast,
};
pub use droid_acp::{
    DEFAULT_DROID_BOOT_TIMEOUT, DEFAULT_DROID_SOFT_PREEMPT_BUDGET, DroidAcpAdapter,
    DroidAcpAdapterConfig, MIN_DROID_BOOT_TIMEOUT, clamp_droid_effort,
    default_droid_fallback_models, normalize_droid_model_id, probe_droid_models_fast,
};

pub use doctor::{
    DEFAULT_OVERALL_TIMEOUT, DEFAULT_PER_TOOL_TIMEOUT, DOCTOR_TOOL_ORDER, DoctorProbeConfig,
    HostDoctorProber, extract_semantic_version, official_auth_hint, official_install_hint,
    tool_binary_name,
};
pub use external_scanner::{
    DEFAULT_PREVIEW_ENTRY_LIMIT, DiscoveredExternalSession, EXTERNAL_SCAN_BUF_BYTES,
    ExternalDeltaRead, ExternalScannerConfig, ExternalSessionScanner, ZeroCopyScanReport,
    build_official_resume_command, scan_jsonl_file_zero_copy,
};
pub use harness::{
    AdapterCancelToken, AdapterError, ApprovalWaitOutcome, ChannelProfileConfig,
    DesignImageGenerator, DesignImageRequest, EventSink, GeneratedDesignImage, HarnessAdapter,
    HarnessCapabilities, McpStdioServerConfig, MidTurnSteerSignal, PendingToolApprovalRequest,
    QuotaSample, SteerReceiver, TurnApprovalHandler, TurnImageAttachment, TurnOutcome, TurnSpec,
    env_var_for_harness, resolve_channel_config_dir,
};
pub use mock::{
    MockScenarioId, MockTurnGate, RecordedMockTurnDelivery, ScriptedMockHarness,
    build_deterministic_mock_png,
};
#[cfg(unix)]
pub use process_guard::{UnixProcessGroupGuard, query_process_start_signature};
#[cfg(windows)]
pub use process_guard::Win32JobObjectGuard;
pub use process_guard::{
    DEFAULT_SIGTERM_GRACE, FakeProcessTreeGuard, GuardError, NativeProcessTreeGuard,
    OrphanPgidRecord, OrphanReapReport, ProcessTreeGuard, configure_std_command_process_group,
    configure_tokio_command_process_group, create_native_process_tree_guard,
    default_daemon_pids_dir, is_pid_alive, reap_orphan_process_groups,
};
pub use pty::{
    DEFAULT_PTY_IDLE_TTL, MAX_PTY_COALESCED_CHUNK_BYTES, MAX_PTY_INPUT_CHUNK_BYTES, MIN_PTY_COLS,
    MIN_PTY_ROWS, PTY_COALESCE_INTERVAL, PTY_REPLAY_RING_BYTES, PTY_SUBSCRIBER_QUEUE_CAPACITY,
    PTY_WRITER_QUEUE_CAPACITY, PortablePtySpawner, PtyAttachedClient, PtyChildWaiter, PtyKiller,
    PtyResizer, PtyRingBuffer, PtySessionManager, PtySpawnRequest, PtySpawner, ScriptedPtyControl,
    ScriptedPtySpawner, SpawnedPtyParts, resolve_default_user_shell,
};
pub use safe_cmd_ast::{
    AstCommandVerdict, AstFileEditVerdict, SafeCommandAstEvaluator, TRUST_KIND_FILE_EDIT,
    TRUST_KIND_SHELL_PREFIX, TRUST_PATTERN_WORKTREE_EDIT,
};
pub use safety_guard::{
    CommandSafetyGuard, ConstitutionalSafetyGuard, MAX_GUARD_COMMAND_BYTES, MAX_PREVIEW_CHARS,
    MAX_UNWRAP_DEPTH, SafetyVerdict, ScriptedSafetyGuard, encode_powershell_utf16le_base64,
};

use cc_crypto::sas_domain_tag;
use cc_protocol::HarnessKind;

/// Canonical set of all four supported Harness runtimes (`CONTEXT.md`).
pub const SUPPORTED_HARNESSES: [HarnessKind; 4] = [
    HarnessKind::Codex,
    HarnessKind::Claude,
    HarnessKind::Agy,
    HarnessKind::Droid,
];

/// Production 4-way multi-harness router (`S-17` / `S-18` / `S-19`) dispatching by
/// `TurnSpec.triple.harness` across `ClaudeAdapter`, `AgyAcpAdapter`, `CodexAdapter`, and
/// `DroidAcpAdapter`.
#[derive(Clone)]
pub struct MultiHarnessAdapter {
    claude: ClaudeAdapter,
    agy: AgyAcpAdapter,
    codex: CodexAdapter,
    droid: DroidAcpAdapter,
    default_kind: HarnessKind,
}

impl MultiHarnessAdapter {
    pub fn new(claude: ClaudeAdapter, agy: AgyAcpAdapter) -> Self {
        Self {
            claude,
            agy,
            codex: CodexAdapter::system_default(),
            droid: DroidAcpAdapter::system_default(),
            default_kind: HarnessKind::Claude,
        }
    }

    pub fn with_codex(mut self, codex: CodexAdapter) -> Self {
        self.codex = codex;
        self
    }

    pub fn with_droid(mut self, droid: DroidAcpAdapter) -> Self {
        self.droid = droid;
        self
    }

    pub fn system_default() -> Self {
        Self::new(
            ClaudeAdapter::system_default(),
            AgyAcpAdapter::system_default(),
        )
        .with_codex(CodexAdapter::system_default())
        .with_droid(DroidAcpAdapter::system_default())
    }

    pub fn with_default_kind(mut self, kind: HarnessKind) -> Self {
        self.default_kind = kind;
        self
    }
}

impl HarnessAdapter for MultiHarnessAdapter {
    fn kind(&self) -> HarnessKind {
        self.default_kind
    }

    async fn probe_capabilities(&self) -> Result<HarnessCapabilities, AdapterError> {
        match self.default_kind {
            HarnessKind::Claude => self.claude.probe_capabilities().await,
            HarnessKind::Agy => self.agy.probe_capabilities().await,
            HarnessKind::Codex => self.codex.probe_capabilities().await,
            HarnessKind::Droid => self.droid.probe_capabilities().await,
        }
    }

    async fn run_turn(
        &self,
        spec: TurnSpec,
        sink: EventSink,
        steer_rx: SteerReceiver,
        cancel: AdapterCancelToken,
    ) -> Result<TurnOutcome, AdapterError> {
        match spec.triple.harness {
            HarnessKind::Claude => self.claude.run_turn(spec, sink, steer_rx, cancel).await,
            HarnessKind::Agy => self.agy.run_turn(spec, sink, steer_rx, cancel).await,
            HarnessKind::Codex => self.codex.run_turn(spec, sink, steer_rx, cancel).await,
            HarnessKind::Droid => self.droid.run_turn(spec, sink, steer_rx, cancel).await,
        }
    }

    async fn extract_authoritative_handoff(
        &self,
        session_anchor: &str,
        worktree: &std::path::Path,
    ) -> Result<Option<String>, AdapterError> {
        self.extract_authoritative_handoff_for(self.default_kind, session_anchor, worktree)
            .await
    }

    async fn extract_authoritative_handoff_for(
        &self,
        harness: HarnessKind,
        session_anchor: &str,
        worktree: &std::path::Path,
    ) -> Result<Option<String>, AdapterError> {
        match harness {
            HarnessKind::Claude => {
                self.claude
                    .extract_authoritative_handoff(session_anchor, worktree)
                    .await
            }
            HarnessKind::Agy => {
                self.agy
                    .extract_authoritative_handoff(session_anchor, worktree)
                    .await
            }
            HarnessKind::Codex => {
                self.codex
                    .extract_authoritative_handoff(session_anchor, worktree)
                    .await
            }
            HarnessKind::Droid => {
                self.droid
                    .extract_authoritative_handoff(session_anchor, worktree)
                    .await
            }
        }
    }

    async fn probe_quota(&self) -> Result<Vec<QuotaSample>, AdapterError> {
        let mut out = self.claude.probe_quota().await.unwrap_or_default();
        if let Ok(agy_q) = self.agy.probe_quota().await {
            out.extend(agy_q);
        }
        if let Ok(codex_q) = self.codex.probe_quota().await {
            out.extend(codex_q);
        }
        if let Ok(droid_q) = self.droid.probe_quota().await {
            out.extend(droid_q);
        }
        Ok(out)
    }
}

impl DesignImageGenerator for MultiHarnessAdapter {
    fn generate_design_image<'a>(
        &'a self,
        req: DesignImageRequest,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<Output = Result<GeneratedDesignImage, cc_protocol::AppError>>
                + Send
                + 'a,
        >,
    > {
        self.codex.generate_design_image(req)
    }
}

/// Verifies crypto seam linkage for outbound adapter redaction.
pub fn adapter_crypto_tag() -> &'static str {
    sas_domain_tag()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supports_all_four_harnesses() {
        assert_eq!(SUPPORTED_HARNESSES.len(), 4);
        assert_eq!(adapter_crypto_tag(), "cc-sas-v2");
    }
}
