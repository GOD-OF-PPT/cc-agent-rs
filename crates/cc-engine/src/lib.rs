//! L4 Host orchestration engine: TaskSupervisorActor, Goal 2.0, quota hot-switch, 5-role team, local rmcp, and Cron.

use cc_adapters::SUPPORTED_HARNESSES;
use cc_crypto::sas_domain_tag;
use cc_db::SCHEMA_VERSION;
use cc_protocol::WIRE_PROTOCOL_MAJOR;

/// Runtime descriptor confirming acyclic L0 -> L2 -> L3 -> L4 crate wiring.
pub fn engine_descriptor() -> (u8, u8, usize, &'static str) {
    (
        WIRE_PROTOCOL_MAJOR,
        SCHEMA_VERSION,
        SUPPORTED_HARNESSES.len(),
        sas_domain_tag(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_wiring_matches_dag() {
        assert_eq!(engine_descriptor(), (2, 2, 4, "cc-sas-v2"));
    }
}
