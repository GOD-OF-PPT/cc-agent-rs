use crate::error::TransportError;
use cc_protocol::{
    AppError, ClientCommandEnvelope, ConnectionPhase, EventEnvelope, HostCapabilities,
    HostConnectionSnapshot, RELAY_MAILBOX_QUOTA_BYTES, RouteTier, WIRE_PROTOCOL_MAJOR,
    WIRE_PROTOCOL_MINOR,
};
use serde::{Deserialize, Serialize};
use std::future::Future;
use tokio::sync::{mpsc, watch};
use uuid::Uuid;

/// ALPN protocol string shared across Tier-1 LAN QUIC and Tier-2 `iroh` P2P QUIC (`S-05`).
pub const IROH_ALPN: &[u8] = b"cc-agent-rs/v2";

/// Acknowledgement returned by `HostTransport::send_command` (`docs/roadmap-rs.md` §2.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandAck {
    pub client_cmd_id: Uuid,
    pub queued_offline: bool,
    #[serde(default)]
    pub result_seq: Option<u64>,
    #[serde(default)]
    pub already_consumed: bool,
}

/// Live transport route & capability state watched by Desktop/PWA clients (`roadmap-rs.md` §2.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteState {
    pub host_id: String,
    pub host_alias: String,
    pub phase: ConnectionPhase,
    pub route_tier: RouteTier,
    pub rtt_us: Option<u32>,
    pub client_protocol_major: u8,
    pub client_protocol_minor: u8,
    pub capabilities: HostCapabilities,
    pub relay_reachable: bool,
    pub offline_queued_count: u32,
    pub offline_used_bytes: u64,
    pub offline_quota_bytes: u64,
    pub last_event_seq: u64,
    pub status_error: Option<AppError>,
    pub lan_transport_kind: Option<String>,
    pub relay_bytes_offloaded: u64,
}

impl RouteState {
    pub fn initial(host_id: impl Into<String>, host_alias: impl Into<String>) -> Self {
        Self {
            host_id: host_id.into(),
            host_alias: host_alias.into(),
            phase: ConnectionPhase::Offline,
            route_tier: RouteTier::Offline,
            rtt_us: None,
            client_protocol_major: WIRE_PROTOCOL_MAJOR,
            client_protocol_minor: WIRE_PROTOCOL_MINOR,
            capabilities: HostCapabilities {
                protocol_major: WIRE_PROTOCOL_MAJOR,
                protocol_minor: WIRE_PROTOCOL_MINOR,
                supports_turn_rollback: true,
                supports_remote_clone: true,
                supports_rmcp_team: true,
                supports_str0m_lan: true,
            },
            relay_reachable: false,
            offline_queued_count: 0,
            offline_used_bytes: 0,
            offline_quota_bytes: RELAY_MAILBOX_QUOTA_BYTES,
            last_event_seq: 0,
            status_error: None,
            lan_transport_kind: None,
            relay_bytes_offloaded: 0,
        }
    }

    pub fn to_snapshot(&self) -> HostConnectionSnapshot {
        HostConnectionSnapshot {
            host_id: self.host_id.clone(),
            host_alias: self.host_alias.clone(),
            phase: self.phase,
            route_tier: self.route_tier,
            rtt_us: self.rtt_us,
            client_protocol_major: self.client_protocol_major,
            client_protocol_minor: self.client_protocol_minor,
            capabilities: self.capabilities.clone(),
            relay_reachable: self.relay_reachable,
            offline_queued_count: self.offline_queued_count,
            offline_used_bytes: self.offline_used_bytes,
            offline_quota_bytes: self.offline_quota_bytes,
            last_event_seq: self.last_event_seq,
            status_error: self.status_error.clone(),
            lan_transport_kind: self.lan_transport_kind.clone(),
            relay_bytes_offloaded: self.relay_bytes_offloaded,
        }
    }
}

/// Stream of decrypted `EventEnvelope`s seamlessly bridging tier handoffs (`since_seq`).
pub type EventStream = mpsc::UnboundedReceiver<EventEnvelope>;

/// Frozen L1 `HostTransport` Seam (`docs/roadmap-rs.md` §2.3 & `S-05` §3).
pub trait HostTransport: Send + Sync + 'static {
    /// Routes automatically via Tier-0 IPC -> Tier-1 LAN -> Tier-2 iroh -> Tier-3 WSS,
    /// or seals into `Sealed Offline Mailbox` when Host is offline.
    fn send_command(
        &self,
        env: ClientCommandEnvelope,
    ) -> impl Future<Output = Result<CommandAck, TransportError>> + Send;

    /// Subscribes to continuous Host `EventEnvelope` stream starting strictly after `since_seq`.
    fn subscribe_events(
        &self,
        since_seq: u64,
    ) -> impl Future<Output = Result<EventStream, TransportError>> + Send;

    /// Subscribes to active route tier, RTT telemetry, capabilities, and offline mailbox stats.
    fn watch_route_state(&self) -> watch::Receiver<RouteState>;

    /// Immediately re-probes the four-tier route ladder (`S-05` §3 `[立即重连]`).
    fn reconnect_now(&self) -> impl Future<Output = Result<RouteState, TransportError>> + Send;
}

/// Protocol handshake payload exchanged at session start for version-skew & AEAD salt binding.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransportHandshakeHello {
    pub client_major: u8,
    pub client_minor: u8,
    pub client_ed25519_pub_hex: String,
    pub client_x25519_pub_hex: String,
    pub since_seq: u64,
    #[serde(default)]
    pub pairing_handshake_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handshake_sig_hex: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransportHandshakeWelcome {
    pub host_id: String,
    pub host_alias: String,
    pub capabilities: HostCapabilities,
    pub session_salt: [u8; 32],
    #[serde(default)]
    pub error: Option<AppError>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_session_key_hex: Option<String>,
}

/// Inner RPC reply encrypted inside a `StreamKind::Rpc` `WireFrame`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum TransportRpcReply {
    Ack(CommandAck),
    Err(AppError),
}
