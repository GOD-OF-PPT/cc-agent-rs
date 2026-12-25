//! Four-tier automatic transport router (`Tier-0 IPC -> Tier-1 LAN QUIC -> Tier-2 iroh P2P -> Tier-3 WSS -> Offline Mailbox`).

use crate::error::TransportError;
use crate::ipc::{
    probe_tier0_ipc, send_command_tier0_ipc, stream_events_tier0_ipc,
};
use crate::quic::{
    DEFAULT_QUIC_PROBE_TIMEOUT, probe_iroh_quic, send_command_iroh_quic, stream_events_iroh_quic,
};
use crate::types::{CommandAck, EventStream, HostTransport, RouteState};
use crate::wss::{
    enqueue_offline_mailbox_via_relay, probe_relay_status, probe_relay_wss_handshake,
    revoke_offline_mailbox_via_relay, send_command_via_relay_wss, stream_events_via_relay_wss,
};
use cc_crypto::DeviceIdentity;
use cc_protocol::{
    ClientCommand, ClientCommandEnvelope, ConnectionPhase, EventEnvelope, RouteTier,
    WIRE_PROTOCOL_MAJOR, WIRE_PROTOCOL_MINOR,
};
use iroh::EndpointAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{Mutex, mpsc, watch};

/// Strict upper bound for optional Relay health telemetry when Tier-0/1/2 already succeeded,
/// ensuring a hung overseas VPS can NEVER stall local or LAN direct operation (`S-05` §1.1).
const FAST_RELAY_STATUS_PROBE_TIMEOUT: Duration = Duration::from_millis(150);

/// Configuration for `FourTierTransportRouter` targeting a single paired Host.
#[derive(Clone)]
pub struct FourTierConfig {
    pub host_id: String,
    pub host_alias: String,
    pub client_identity: DeviceIdentity,
    pub host_x25519_pub: [u8; 32],
    pub target_key_prefix: [u8; 16],
    /// Tier-0 local IPC path (UDS on Unix, NamedPipe on Windows).
    pub ipc_socket_path: Option<PathBuf>,
    /// Tier-1 LAN direct `iroh` QUIC address.
    pub lan_quic_addr: Option<EndpointAddr>,
    /// Tier-2 WAN `iroh` P2P QUIC address (falls back to Tier-3 WSS if UDP blocked `< 2 s`).
    pub p2p_quic_addr: Option<EndpointAddr>,
    /// Tier-3 `cc-relay` `/ws/e2ee` URL + optional private auth token.
    pub relay_ws_url: Option<String>,
    pub relay_auth_token: Option<String>,
    /// Pre-agreed online WSS session key for Tier-3 blind event streaming.
    pub relay_session_key: Option<[u8; 32]>,
    pub quic_probe_timeout: Duration,
    pub relay_timeout: Duration,
    pub client_protocol_major: u8,
    pub client_protocol_minor: u8,
}

impl FourTierConfig {
    pub fn new(
        host_id: impl Into<String>,
        host_alias: impl Into<String>,
        client_identity: DeviceIdentity,
        host_x25519_pub: [u8; 32],
        target_key_prefix: [u8; 16],
    ) -> Self {
        Self {
            host_id: host_id.into(),
            host_alias: host_alias.into(),
            client_identity,
            host_x25519_pub,
            target_key_prefix,
            ipc_socket_path: None,
            lan_quic_addr: None,
            p2p_quic_addr: None,
            relay_ws_url: None,
            relay_auth_token: None,
            relay_session_key: None,
            quic_probe_timeout: DEFAULT_QUIC_PROBE_TIMEOUT,
            relay_timeout: Duration::from_secs(3),
            client_protocol_major: WIRE_PROTOCOL_MAJOR,
            client_protocol_minor: WIRE_PROTOCOL_MINOR,
        }
    }
}

/// Production four-tier `HostTransport` router (`S-05` §1 & `D2-04`).
#[derive(Clone)]
pub struct FourTierTransportRouter {
    config: Arc<Mutex<FourTierConfig>>,
    route_tx: Arc<watch::Sender<RouteState>>,
}

impl FourTierTransportRouter {
    pub fn new(config: FourTierConfig) -> Self {
        let mut initial = RouteState::initial(&config.host_id, &config.host_alias);
        initial.client_protocol_major = config.client_protocol_major;
        initial.client_protocol_minor = config.client_protocol_minor;
        let (route_tx, _) = watch::channel(initial);
        Self {
            config: Arc::new(Mutex::new(config)),
            route_tx: Arc::new(route_tx),
        }
    }

    /// Updates dynamic transport endpoints (e.g., when VPS Relay goes down or LAN peer is discovered).
    pub async fn update_endpoints(&self, f: impl FnOnce(&mut FourTierConfig)) {
        let mut guard = self.config.lock().await;
        f(&mut guard);
    }

    fn current_unix_ms() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }

    async fn fast_check_relay_reachable(cfg: &FourTierConfig) -> bool {
        let Some(ref url) = cfg.relay_ws_url else {
            return false;
        };
        probe_relay_status(
            url,
            cfg.relay_auth_token.as_deref(),
            cfg.target_key_prefix,
            cfg.relay_timeout.min(FAST_RELAY_STATUS_PROBE_TIMEOUT),
        )
        .await
        .is_ok()
    }

    async fn probe_all_tiers(&self) -> Result<RouteState, TransportError> {
        let cfg = self.config.lock().await.clone();

        // Mark reconnecting while keeping previous seq & offline counters intact
        self.route_tx.send_modify(|s| {
            s.phase = ConnectionPhase::Reconnecting;
        });

        // 1. Tier-0 Local IPC (UDS / NamedPipe) — NEVER waits on overseas VPS Relay!
        if let Some(ref sock) = cfg.ipc_socket_path {
            match probe_tier0_ipc(
                sock,
                &cfg.client_identity,
                &cfg.host_x25519_pub,
                cfg.client_protocol_major,
                cfg.client_protocol_minor,
            )
            .await
            {
                Ok((welcome, rtt_us)) => {
                    let relay_reachable = Self::fast_check_relay_reachable(&cfg).await;
                    return Ok(self.commit_online_state(
                        RouteTier::Tier0Ipc,
                        rtt_us,
                        welcome.capabilities,
                        relay_reachable,
                    ));
                }
                Err(err @ TransportError::MajorMismatch { .. }) => {
                    return Err(self.commit_major_mismatch(err, None));
                }
                Err(_) => {}
            }
        }

        // 2. Tier-1 LAN Direct QUIC — NEVER waits on overseas VPS Relay!
        if let Some(ref lan_addr) = cfg.lan_quic_addr {
            match probe_iroh_quic(
                lan_addr.clone(),
                &cfg.client_identity,
                &cfg.host_x25519_pub,
                cfg.client_protocol_major,
                cfg.client_protocol_minor,
                cfg.quic_probe_timeout,
            )
            .await
            {
                Ok((welcome, rtt_us)) => {
                    let relay_reachable = Self::fast_check_relay_reachable(&cfg).await;
                    return Ok(self.commit_online_state(
                        RouteTier::Tier1LanQuic,
                        rtt_us,
                        welcome.capabilities,
                        relay_reachable,
                    ));
                }
                Err(err @ TransportError::MajorMismatch { .. }) => {
                    return Err(self.commit_major_mismatch(err, None));
                }
                Err(_) => {}
            }
        }

        // 3. Tier-2 iroh WAN P2P QUIC (strictly bounded `< 2 s` timeout -> seamless Tier-3 fallback)
        if let Some(ref p2p_addr) = cfg.p2p_quic_addr {
            match probe_iroh_quic(
                p2p_addr.clone(),
                &cfg.client_identity,
                &cfg.host_x25519_pub,
                cfg.client_protocol_major,
                cfg.client_protocol_minor,
                cfg.quic_probe_timeout,
            )
            .await
            {
                Ok((welcome, rtt_us)) => {
                    let relay_reachable = Self::fast_check_relay_reachable(&cfg).await;
                    return Ok(self.commit_online_state(
                        RouteTier::Tier2P2pQuic,
                        rtt_us,
                        welcome.capabilities,
                        relay_reachable,
                    ));
                }
                Err(err @ TransportError::MajorMismatch { .. }) => {
                    return Err(self.commit_major_mismatch(err, None));
                }
                Err(_) => {}
            }
        }

        // 4. Tier-3 E2EE Binary WSS Relay fallback (with ProtocolVersion / HostCapabilities handshake)
        let mut relay_reachable = false;
        if let Some(ref url) = cfg.relay_ws_url {
            match probe_relay_wss_handshake(
                url,
                cfg.relay_auth_token.as_deref(),
                &cfg.client_identity,
                &cfg.host_x25519_pub,
                cfg.target_key_prefix,
                cfg.client_protocol_major,
                cfg.client_protocol_minor,
                cfg.relay_timeout,
            )
            .await
            {
                Ok((true, welcome_opt, rtt_us)) => {
                    let caps = welcome_opt
                        .map(|w| w.capabilities)
                        .unwrap_or_else(|| self.route_tx.borrow().capabilities.clone());
                    return Ok(self.commit_online_state(
                        RouteTier::Tier3RelayWss,
                        rtt_us,
                        caps,
                        true,
                    ));
                }
                Ok((false, _, _)) => {
                    relay_reachable = true;
                }
                Err(err @ TransportError::MajorMismatch { .. }) => {
                    return Err(self.commit_major_mismatch(err, Some(true)));
                }
                Err(_) => {
                    relay_reachable = false;
                }
            }
        }

        // 5. Offline (Sealed Offline Mailbox available if relay_reachable)
        let mut next = self.route_tx.borrow().clone();
        next.phase = ConnectionPhase::Offline;
        next.route_tier = RouteTier::Offline;
        next.rtt_us = None;
        next.lan_transport_kind = None;
        next.relay_reachable = relay_reachable;
        next.status_error = if relay_reachable {
            None
        } else {
            Some(
                TransportError::RelayUnreachable("no direct or relay path available".into())
                    .to_app_error(Some(cfg.host_alias)),
            )
        };
        self.route_tx.send_replace(next.clone());
        Ok(next)
    }

    fn commit_online_state(
        &self,
        tier: RouteTier,
        rtt_us: u32,
        capabilities: cc_protocol::HostCapabilities,
        relay_reachable: bool,
    ) -> RouteState {
        let mut next = self.route_tx.borrow().clone();
        next.phase = ConnectionPhase::Ready;
        next.route_tier = tier;
        next.rtt_us = Some(rtt_us);
        next.capabilities = capabilities;
        next.relay_reachable = relay_reachable;
        next.lan_transport_kind = if tier == RouteTier::Tier1LanQuic {
            Some("iroh_quic".to_owned())
        } else {
            None
        };
        next.status_error = None;
        self.route_tx.send_replace(next.clone());
        next
    }

    fn commit_major_mismatch(
        &self,
        err: TransportError,
        relay_override: Option<bool>,
    ) -> TransportError {
        self.route_tx.send_modify(|next| {
            next.phase = ConnectionPhase::IncompatibleMajor;
            next.route_tier = RouteTier::Offline;
            next.rtt_us = None;
            if let Some(reachable) = relay_override {
                next.relay_reachable = reachable;
            }
            if let TransportError::MajorMismatch {
                host_major,
                host_minor,
                ..
            } = err
            {
                next.capabilities.protocol_major = host_major;
                next.capabilities.protocol_minor = host_minor;
            }
            next.status_error = Some(err.to_app_error(Some(next.host_alias.clone())));
        });
        err
    }

    async fn open_best_event_stream(
        &self,
        since_seq: u64,
        tx: mpsc::UnboundedSender<EventEnvelope>,
    ) -> Result<(u64, tokio::task::JoinHandle<u64>), TransportError> {
        let cfg = self.config.lock().await.clone();

        // 1. Tier-0 IPC
        if let Some(ref sock) = cfg.ipc_socket_path {
            match stream_events_tier0_ipc(
                sock,
                &cfg.client_identity,
                &cfg.host_x25519_pub,
                since_seq,
                cfg.client_protocol_major,
                cfg.client_protocol_minor,
                tx.clone(),
                self.route_tx.clone(),
            )
            .await
            {
                Ok(pair) => return Ok(pair),
                Err(err @ TransportError::MajorMismatch { .. }) => {
                    return Err(self.commit_major_mismatch(err, None));
                }
                Err(_) => {}
            }
        }

        // 2. Tier-1 LAN QUIC & Tier-2 iroh P2P QUIC (< 2 s probe fallback)
        for (tier, addr_opt) in [
            (RouteTier::Tier1LanQuic, cfg.lan_quic_addr.as_ref()),
            (RouteTier::Tier2P2pQuic, cfg.p2p_quic_addr.as_ref()),
        ] {
            if let Some(addr) = addr_opt {
                match stream_events_iroh_quic(
                    addr.clone(),
                    tier,
                    &cfg.client_identity,
                    &cfg.host_x25519_pub,
                    since_seq,
                    cfg.client_protocol_major,
                    cfg.client_protocol_minor,
                    cfg.quic_probe_timeout,
                    tx.clone(),
                    self.route_tx.clone(),
                )
                .await
                {
                    Ok(pair) => return Ok(pair),
                Err(err @ TransportError::MajorMismatch { .. }) => {
                    return Err(self.commit_major_mismatch(err, None));
                }
                    Err(_) => {}
                }
            }
        }

        // 3. Tier-3 E2EE Binary WSS blind catch-up + continuous stream
        if let (Some(url), Some(session_key)) =
            (cfg.relay_ws_url.as_deref(), cfg.relay_session_key)
        {
            let (max_seq, _online, handle) = stream_events_via_relay_wss(
                url,
                cfg.relay_auth_token.as_deref(),
                cfg.target_key_prefix,
                since_seq,
                session_key,
                cfg.relay_timeout,
                tx,
                self.route_tx.clone(),
            )
            .await?;
            return Ok((max_seq, handle));
        }

        Err(TransportError::HostOffline(
            "no tier available for event subscription".into(),
        ))
    }
}

impl HostTransport for FourTierTransportRouter {
    async fn send_command(
        &self,
        env: ClientCommandEnvelope,
    ) -> Result<CommandAck, TransportError> {
        let cfg = self.config.lock().await.clone();

        // RevokeOfflineCommand ALWAYS goes directly to cc-relay with client's Ed25519 signature
        if let ClientCommand::RevokeOfflineCommand { target_cmd_id } = env.command {
            let url = cfg
                .relay_ws_url
                .as_deref()
                .ok_or_else(|| TransportError::RelayUnreachable("relay_ws_url not configured".into()))?;
            let (removed, already_consumed, remaining_bytes) = revoke_offline_mailbox_via_relay(
                url,
                cfg.relay_auth_token.as_deref(),
                &cfg.client_identity,
                cfg.target_key_prefix,
                target_cmd_id,
                Self::current_unix_ms(),
                cfg.relay_timeout,
            )
            .await?;
            self.route_tx.send_modify(|s| {
                s.offline_used_bytes = remaining_bytes;
                if removed || already_consumed {
                    s.offline_queued_count = s.offline_queued_count.saturating_sub(1);
                }
            });
            return Ok(CommandAck {
                client_cmd_id: env.client_cmd_id,
                queued_offline: false,
                result_seq: None,
                already_consumed,
            });
        }

        // Reject all writes immediately when major version mismatch was negotiated (FD-6 §6.3)
        let current = self.route_tx.borrow().clone();
        if current.phase == ConnectionPhase::IncompatibleMajor {
            return Err(TransportError::MajorMismatch {
                client_major: current.client_protocol_major,
                client_minor: current.client_protocol_minor,
                host_major: current.capabilities.protocol_major,
                host_minor: current.capabilities.protocol_minor,
            });
        }

        // 1. Tier-0 Local IPC (UDS / NamedPipe)
        if let Some(ref sock) = cfg.ipc_socket_path {
            match send_command_tier0_ipc(
                sock,
                &cfg.client_identity,
                &cfg.host_x25519_pub,
                cfg.target_key_prefix,
                &env,
                cfg.client_protocol_major,
                cfg.client_protocol_minor,
            )
            .await
            {
                Ok((ack, emitted, rtt_us)) => {
                    self.route_tx.send_modify(|s| {
                        s.phase = ConnectionPhase::Ready;
                        s.route_tier = RouteTier::Tier0Ipc;
                        s.rtt_us = Some(rtt_us);
                        s.status_error = None;
                        if let Some(last) = emitted.last() {
                            s.last_event_seq = s.last_event_seq.max(last.event_seq);
                        }
                    });
                    return Ok(ack);
                }
                Err(err @ TransportError::MajorMismatch { .. }) => {
                    return Err(self.commit_major_mismatch(err, Some(current.relay_reachable)));
                }
                Err(_) => {}
            }
        }

        // 2 & 3. Tier-1 LAN QUIC & Tier-2 P2P QUIC
        for (tier, addr_opt) in [
            (RouteTier::Tier1LanQuic, cfg.lan_quic_addr.as_ref()),
            (RouteTier::Tier2P2pQuic, cfg.p2p_quic_addr.as_ref()),
        ] {
            if let Some(addr) = addr_opt {
                match send_command_iroh_quic(
                    addr.clone(),
                    &cfg.client_identity,
                    &cfg.host_x25519_pub,
                    cfg.target_key_prefix,
                    &env,
                    cfg.client_protocol_major,
                    cfg.client_protocol_minor,
                    cfg.quic_probe_timeout,
                )
                .await
                {
                    Ok((ack, emitted, rtt_us)) => {
                        self.route_tx.send_modify(|s| {
                            s.phase = ConnectionPhase::Ready;
                            s.route_tier = tier;
                            s.rtt_us = Some(rtt_us);
                            s.status_error = None;
                            if let Some(last) = emitted.last() {
                                s.last_event_seq = s.last_event_seq.max(last.event_seq);
                            }
                        });
                        return Ok(ack);
                    }
                    Err(err @ TransportError::MajorMismatch { .. }) => {
                        return Err(self.commit_major_mismatch(err, Some(current.relay_reachable)));
                    }
                    Err(_) => {}
                }
            }
        }

        // 4. Tier-3 Online E2EE Binary WSS (before falling back to Sealed Offline Mailbox)
        let url = cfg.relay_ws_url.as_deref().ok_or_else(|| {
            TransportError::HostOffline("host offline and no relay configured".into())
        })?;
        match send_command_via_relay_wss(
            url,
            cfg.relay_auth_token.as_deref(),
            &cfg.client_identity,
            &cfg.host_x25519_pub,
            cfg.target_key_prefix,
            env.clone(),
            cfg.client_protocol_major,
            cfg.client_protocol_minor,
            cfg.relay_timeout,
        )
        .await
        {
            Ok((ack, rtt_us)) => {
                self.route_tx.send_modify(|s| {
                    s.phase = ConnectionPhase::Ready;
                    s.route_tier = RouteTier::Tier3RelayWss;
                    s.rtt_us = Some(rtt_us);
                    s.relay_reachable = true;
                    s.status_error = None;
                    if let Some(seq) = ack.result_seq {
                        s.last_event_seq = s.last_event_seq.max(seq);
                    }
                });
                return Ok(ack);
            }
            Err(err @ TransportError::MajorMismatch { .. }) => {
                return Err(self.commit_major_mismatch(err, Some(true)));
            }
            Err(TransportError::HostOffline(_)) | Err(TransportError::Timeout(_)) => {}
            Err(err) => return Err(err),
        }

        // 5. Host offline -> seal & queue into cc-relay Sealed Offline Mailbox
        match enqueue_offline_mailbox_via_relay(
            url,
            cfg.relay_auth_token.as_deref(),
            &cfg.client_identity,
            &cfg.host_x25519_pub,
            cfg.target_key_prefix,
            env,
            Self::current_unix_ms(),
            cfg.relay_timeout,
        )
        .await
        {
            Ok((ack, queued_count, used_bytes)) => {
                self.route_tx.send_modify(|s| {
                    s.phase = ConnectionPhase::Offline;
                    s.route_tier = RouteTier::Offline;
                    s.rtt_us = None;
                    s.relay_reachable = true;
                    s.offline_queued_count = queued_count;
                    s.offline_used_bytes = used_bytes;
                    s.status_error = None;
                });
                Ok(ack)
            }
            Err(err) => {
                if matches!(err, TransportError::MailboxQuotaExceeded) {
                    self.route_tx.send_modify(|s| {
                        s.status_error = Some(err.to_app_error(Some(s.host_alias.clone())));
                    });
                }
                Err(err)
            }
        }
    }

    async fn subscribe_events(&self, since_seq: u64) -> Result<EventStream, TransportError> {
        let (tx, rx) = mpsc::unbounded_channel();
        let (initial_seq, first_pump) = self.open_best_event_stream(since_seq, tx.clone()).await?;

        // Transparent tier-handoff supervisor: if active stream drops while caller still holds `rx`,
        // seamlessly re-subscribe across tiers from `last_seq` (`roadmap-rs.md` §2.3).
        let router = self.clone();
        tokio::spawn(async move {
            let mut last_seq = first_pump.await.unwrap_or(initial_seq);
            while !tx.is_closed() {
                tokio::select! {
                    _ = tx.closed() => break,
                    _ = tokio::time::sleep(Duration::from_millis(50)) => {}
                }
                if tx.is_closed() {
                    break;
                }
                match router.open_best_event_stream(last_seq, tx.clone()).await {
                    Ok((seq_after_sync, pump)) => {
                        last_seq = pump.await.unwrap_or(seq_after_sync);
                    }
                    Err(TransportError::MajorMismatch { .. }) => break,
                    Err(_) => {
                        tokio::select! {
                            _ = tx.closed() => break,
                            _ = tokio::time::sleep(Duration::from_millis(150)) => {}
                        }
                    }
                }
            }
        });

        Ok(rx)
    }

    fn watch_route_state(&self) -> watch::Receiver<RouteState> {
        self.route_tx.subscribe()
    }

    async fn reconnect_now(&self) -> Result<RouteState, TransportError> {
        self.probe_all_tiers().await
    }
}
