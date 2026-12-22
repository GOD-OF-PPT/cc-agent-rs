//! L3 Host adapters: Harness drivers (Codex/Claude/AGY/Droid), PTY/ProcessTreeGuard, CommandSafetyGuard, and Git/Diff inspector.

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
