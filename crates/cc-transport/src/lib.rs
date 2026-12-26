//! L1 four-tier automatic transport router (`Tier-0 IPC` / `Tier-1 LAN QUIC` / `Tier-2 iroh P2P` / `Tier-3 WSS`).

pub mod error;
pub mod ipc;
pub mod memory;
pub mod quic;
pub mod router;
mod str0m_crypto;
pub mod types;
pub mod webrtc_lan;
pub mod wss;

pub use error::TransportError;
pub use ipc::{
    HostCommandHandler, HostEndpointState, PtyFrameHandler, Tier0IpcServer,
    open_pty_stream_tier0_ipc, send_pairing_handshake_tier0_ipc, stream_events_tier0_ipc,
};
pub use memory::InMemoryTransport;
pub use quic::{DEFAULT_QUIC_PROBE_TIMEOUT, IrohQuicServer};
pub use router::{FourTierConfig, FourTierTransportRouter};
pub use types::{
    CommandAck, EventStream, HostTransport, IROH_ALPN, RouteState, TransportHandshakeHello,
    TransportHandshakeWelcome, TransportRpcReply,
};
pub use webrtc_lan::{
    DEFAULT_WEBRTC_LAN_PING_TIMEOUT, DEFAULT_WEBRTC_LAN_PROBE_BUDGET, Str0mLanClientSession,
    Str0mLanHostServer, Str0mLanSessionHandle, WEBRTC_LAN_CHANNEL_LABEL, ensure_str0m_rust_crypto,
};
pub use wss::{
    RelayWssHostServer, connect_relay_ws, enqueue_offline_mailbox_via_relay,
    host_ack_burn_mailbox_via_relay, host_pull_offline_mailbox_via_relay,
    host_register_and_publish_events_via_relay, probe_relay_status, probe_relay_wss_handshake,
    revoke_offline_mailbox_via_relay, send_command_via_relay_wss, stream_events_via_relay_wss,
};

use cc_crypto::sas_domain_tag;
use cc_protocol::WIRE_MAGIC;

/// Transport handshake prefix verifying L0 protocol and crypto DAG wiring.
pub fn transport_signature() -> (&'static [u8; 2], &'static str) {
    (&WIRE_MAGIC, sas_domain_tag())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transport_links_protocol_and_crypto() {
        let (magic, tag) = transport_signature();
        assert_eq!(magic, b"CC");
        assert_eq!(tag, "cc-sas-v2");
    }
}
