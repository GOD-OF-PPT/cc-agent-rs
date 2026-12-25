//! L5 Desktop native client core: device pairing controller (`S-04`), multi-Host pool,
//! replica aggregation, warmed syntect two-stage Diff, and `cc-asset://`.

pub mod connection;
pub mod native_shell;
pub mod pairing;
pub mod pool;
pub mod pty;
pub mod syntax;

pub use connection::{
    DesktopConnectionController, OfflineRevokeUiOutcome, list_pending_upgrade_capabilities,
};
pub use native_shell::{
    InMemoryNativeTraySink, NativeShellCoordinator, NativeTraySink, filter_quick_approval_queue,
    merge_hybrid_search_hits, synthesize_native_tray_badge_state,
};
pub use pairing::{ClientPairingError, DesktopPairingController};
pub use pool::MultiHostConnectionPool;
pub use pty::{
    DESKTOP_PTY_FRAME_INTERVAL, DESKTOP_PTY_MAX_BATCH_BYTES, DesktopPtyChannelBridge,
    DesktopPtyChannelEvent, DesktopPtyChannelSink, SR10_IDLE_RSS_LIMIT_BYTES,
    current_process_rss_bytes,
};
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
