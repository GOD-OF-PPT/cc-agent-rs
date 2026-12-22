//! L5 Desktop native client core: device pairing controller (`S-04`), multi-Host pool,
//! replica aggregation, warmed syntect two-stage Diff, and `cc-asset://`.

pub mod connection;
pub mod pairing;
pub mod syntax;

pub use connection::{
    DesktopConnectionController, OfflineRevokeUiOutcome, list_pending_upgrade_capabilities,
};
pub use pairing::{ClientPairingError, DesktopPairingController};
pub use syntax::WarmedSyntaxHighlighter;

use cc_crypto::sas_domain_tag;
use cc_db::SCHEMA_VERSION;
use cc_protocol::WIRE_PROTOCOL_MAJOR;
use cc_transport::transport_signature;

/// Confirms Desktop core DAG linkage (`cc-protocol`, `cc-crypto`, `cc-db`, `cc-transport`).
pub fn desktop_core_version() -> (u8, u8, &'static str) {
    let (_magic, transport_tag) = transport_signature();
    debug_assert_eq!(transport_tag, sas_domain_tag());
    (WIRE_PROTOCOL_MAJOR, SCHEMA_VERSION, transport_tag)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_core_links_dag_dependencies() {
        assert_eq!(desktop_core_version(), (2, 2, "cc-sas-v2"));
    }
}
