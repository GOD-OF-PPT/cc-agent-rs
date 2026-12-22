//! L3 Host adapters: `HarnessAdapter` seam, `ScriptedMockHarness` (`S-06`),
//! CLI Harness drivers (`S-11`/`S-17`/`S-18`/`S-19`), PTY/ProcessTreeGuard, CommandSafetyGuard,
//! and Git/Diff inspector.

pub mod doctor;
pub mod harness;
pub mod mock;

pub use doctor::{
    DEFAULT_OVERALL_TIMEOUT, DEFAULT_PER_TOOL_TIMEOUT, DOCTOR_TOOL_ORDER, DoctorProbeConfig,
    HostDoctorProber, extract_semantic_version, official_auth_hint, official_install_hint,
    tool_binary_name,
};
pub use harness::{
    AdapterCancelToken, AdapterError, EventSink, HarnessAdapter, HarnessCapabilities,
    MidTurnSteerSignal, QuotaSample, SteerReceiver, TurnOutcome, TurnSpec,
};
pub use mock::{MockScenarioId, MockTurnGate, ScriptedMockHarness};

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
