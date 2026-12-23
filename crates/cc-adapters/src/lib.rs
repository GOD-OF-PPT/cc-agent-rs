//! L3 Host adapters: `HarnessAdapter` seam, `ScriptedMockHarness` (`S-06`),
//! CLI Harness drivers (`S-11`/`S-17`/`S-18`/`S-19`), PTY/ProcessTreeGuard, CommandSafetyGuard,
//! and Git/Diff inspector.

#![cfg_attr(not(windows), forbid(unsafe_code))]

pub mod claude;
pub mod doctor;
pub mod harness;
pub mod mock;
pub mod process_guard;
pub mod pty;
pub mod safe_cmd_ast;
pub mod safety_guard;

pub use claude::{
    ClaudeAdapter, ClaudeAdapterConfig, DEFAULT_MAX_LINE_BYTES, TRUNCATED_OUTPUT_MARKER,
};

pub use doctor::{
    DEFAULT_OVERALL_TIMEOUT, DEFAULT_PER_TOOL_TIMEOUT, DOCTOR_TOOL_ORDER, DoctorProbeConfig,
    HostDoctorProber, extract_semantic_version, official_auth_hint, official_install_hint,
    tool_binary_name,
};
pub use harness::{
    AdapterCancelToken, AdapterError, ApprovalWaitOutcome, EventSink, HarnessAdapter,
    HarnessCapabilities, MidTurnSteerSignal, PendingToolApprovalRequest, QuotaSample,
    SteerReceiver, TurnApprovalHandler, TurnImageAttachment, TurnOutcome, TurnSpec,
};
pub use mock::{MockScenarioId, MockTurnGate, ScriptedMockHarness};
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
