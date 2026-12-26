//! Tier-3 E2EE Binary WebSocket blind tunnel, online WSS RPC/handshake & Sealed Offline Mailbox client (`tokio-tungstenite`).

use crate::error::TransportError;
use crate::ipc::{HostEndpointState, map_app_error_to_transport};
use crate::types::{
    CommandAck, RouteState, TransportHandshakeHello, TransportHandshakeWelcome, TransportRpcReply,
};
use cc_crypto::{
    DeviceIdentity, SessionCipher, SessionRole, encode_hex, open_offline_frame,
    seal_offline_frame, sign_mailbox_ack_burn, sign_mailbox_enqueue, sign_mailbox_pull,
    sign_mailbox_revoke, sign_relay_host_register, sign_relay_wss_handshake,
    verify_command_envelope, verify_relay_wss_handshake,
};
use cc_protocol::{
    AppError, ClientCommandEnvelope, ConnectionPhase, EventEnvelope, FrameCodec, PtyControlFrame,
    RelayPacket, RelayPulledItem, RouteTier, StreamKind, WireFrame,
};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};
use uuid::Uuid;

pub type WsConn = WebSocketStream<MaybeTlsStream<TcpStream>>;

static NEXT_WSS_REQ_ID: AtomicU64 = AtomicU64::new(1);

fn next_wss_req_id() -> u64 {
    NEXT_WSS_REQ_ID.fetch_add(1, Ordering::Relaxed)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum RelayWssRpcEnvelope {
    Handshake {
        hello: TransportHandshakeHello,
        reply_x25519_pub: [u8; 32],
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sig_hex: Option<String>,
    },
    Command {
        hello: TransportHandshakeHello,
        command: Box<ClientCommandEnvelope>,
        reply_x25519_pub: [u8; 32],
    },
}

fn current_wall_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Connects to `cc-relay` `/ws/e2ee` with optional private `X-CC-Relay-Token` header.
pub async fn connect_relay_ws(
    ws_url: &str,
    auth_token: Option<&str>,
    timeout: Duration,
) -> Result<WsConn, TransportError> {
    let mut req = ws_url
        .into_client_request()
        .map_err(|e| TransportError::RelayUnreachable(format!("bad ws url: {e}")))?;
    if let Some(tok) = auth_token {
        let header_val = tokio_tungstenite::tungstenite::http::HeaderValue::from_str(tok)
            .map_err(|e| TransportError::RelayUnreachable(format!("bad token header: {e}")))?;
        req.headers_mut().insert("x-cc-relay-token", header_val);
    }
    let (ws, _) = tokio::time::timeout(timeout, connect_async(req))
        .await
        .map_err(|_| TransportError::RelayUnreachable("relay connect timeout".into()))?
        .map_err(|e| TransportError::RelayUnreachable(e.to_string()))?;
    Ok(ws)
}

pub async fn send_relay_packet(ws: &mut WsConn, pkt: &RelayPacket) -> Result<(), TransportError> {
    let bytes =
        rmp_serde::to_vec_named(pkt).map_err(|e| TransportError::Protocol(e.to_string()))?;
    ws.send(Message::Binary(bytes.into()))
        .await
        .map_err(|e| TransportError::RelayUnreachable(e.to_string()))
}

pub async fn recv_relay_packet(
    ws: &mut WsConn,
    timeout: Duration,
) -> Result<RelayPacket, TransportError> {
    let next = tokio::time::timeout(timeout, ws.next())
        .await
        .map_err(|_| TransportError::Timeout("relay response timeout".into()))?;
    match next {
        Some(Ok(Message::Binary(bytes))) => rmp_serde::from_slice(&bytes)
            .map_err(|e| TransportError::Protocol(format!("decode relay packet: {e}"))),
        Some(Ok(Message::Close(_))) | None => {
            Err(TransportError::RelayUnreachable("relay closed".into()))
        }
        Some(Err(e)) => Err(TransportError::RelayUnreachable(e.to_string())),
        Some(Ok(_)) => Err(TransportError::Protocol(
            "unexpected non-binary ws frame".into(),
        )),
    }
}

/// Probes whether `cc-relay` is reachable and whether the target Host is currently online at Relay.
pub async fn probe_relay_status(
    ws_url: &str,
    auth_token: Option<&str>,
    target_key_prefix: [u8; 16],
    timeout: Duration,
) -> Result<(bool, u32), TransportError> {
    let t0 = Instant::now();
    let mut ws = connect_relay_ws(ws_url, auth_token, timeout).await?;
    send_relay_packet(
        &mut ws,
        &RelayPacket::SubscribeClient {
            target_key_prefix,
            since_seq: u64::MAX,
        },
    )
    .await?;
    let ack = recv_relay_packet(&mut ws, timeout).await?;
    let rtt_us = (t0.elapsed().as_micros().max(1)).min(u32::MAX as u128) as u32;
    let _ = ws.close(None).await;
    match ack {
        RelayPacket::SubscribeClientAck { host_online, .. } => Ok((host_online, rtt_us)),
        _ => Err(TransportError::Protocol(
            "expected SubscribeClientAck from relay".into(),
        )),
    }
}

/// Probes Tier-3 online WSS and negotiates `ProtocolVersion` + `HostCapabilities` end-to-end
/// via sealed `StreamKind::Control` frames (`FD-6` §6.3), rejecting major-version skew.
#[allow(clippy::too_many_arguments)]
pub async fn probe_relay_wss_handshake(
    ws_url: &str,
    auth_token: Option<&str>,
    client_identity: &DeviceIdentity,
    host_x25519_pub: &[u8; 32],
    target_key_prefix: [u8; 16],
    client_major: u8,
    client_minor: u8,
    timeout: Duration,
) -> Result<(bool, Option<TransportHandshakeWelcome>, u32), TransportError> {
    let t0 = Instant::now();
    let mut ws = connect_relay_ws(ws_url, auth_token, timeout).await?;
    send_relay_packet(
        &mut ws,
        &RelayPacket::SubscribeClient {
            target_key_prefix,
            since_seq: u64::MAX,
        },
    )
    .await?;
    let host_online = match recv_relay_packet(&mut ws, timeout).await? {
        RelayPacket::SubscribeClientAck { host_online, .. } => host_online,
        _ => {
            return Err(TransportError::Protocol(
                "expected SubscribeClientAck from relay".into(),
            ));
        }
    };
    if !host_online {
        let rtt_us = (t0.elapsed().as_micros().max(1)).min(u32::MAX as u128) as u32;
        let _ = ws.close(None).await;
        return Ok((false, None, rtt_us));
    }

    let req_id = next_wss_req_id();
    let reply_x25519_pub = client_identity.x25519_pubkey_bytes();
    let sig_hex = sign_relay_wss_handshake(
        client_identity,
        &target_key_prefix,
        client_major,
        client_minor,
        &reply_x25519_pub,
    );
    let ctrl_req = RelayWssRpcEnvelope::Handshake {
        hello: TransportHandshakeHello {
            client_major,
            client_minor,
            client_ed25519_pub_hex: client_identity.ed25519_pubkey_hex(),
            client_x25519_pub_hex: client_identity.x25519_pubkey_hex(),
            since_seq: u64::MAX,
            pairing_handshake_only: false,
            handshake_sig_hex: None,
        },
        reply_x25519_pub,
        sig_hex: Some(sig_hex),
    };
    let (payload, compressed) = FrameCodec::encode_named(&ctrl_req)?;
    let sealed = seal_offline_frame(
        host_x25519_pub,
        target_key_prefix,
        StreamKind::Rpc,
        req_id,
        &payload,
        compressed,
    )?;
    send_relay_packet(
        &mut ws,
        &RelayPacket::BlindWireFrame {
            raw_wire_frame: sealed.encode_wire()?,
        },
    )
    .await?;

    let ctrl_deadline = Instant::now() + timeout.min(Duration::from_millis(450));
    let welcome_opt = loop {
        let remaining = ctrl_deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break None;
        }
        match recv_relay_packet(&mut ws, remaining).await {
            Ok(RelayPacket::BlindWireFrame { raw_wire_frame }) => {
                let Ok(wf) = WireFrame::decode_wire(&raw_wire_frame) else {
                    continue;
                };
                if wf.header.stream_kind == StreamKind::Rpc
                    && wf.header.seq_or_req_id == req_id
                    && let Ok(pt) = open_offline_frame(&client_identity.x25519_seed(), &wf)
                {
                    let welcome: TransportHandshakeWelcome =
                        FrameCodec::decode_named(&pt, wf.header.is_compressed())?;
                    break Some(welcome);
                }
            }
            Err(TransportError::Timeout(_)) => break None,
            Err(_) => break None,
            Ok(_) => {}
        }
    };

    let rtt_us = (t0.elapsed().as_micros().max(1)).min(u32::MAX as u128) as u32;
    let _ = ws.close(None).await;

    if let Some(ref welcome) = welcome_opt {
        if let Some(err) = welcome.error.clone() {
            if err.code == cc_protocol::ErrorCode::ProtocolMajorMismatch {
                return Err(TransportError::MajorMismatch {
                    client_major,
                    client_minor,
                    host_major: welcome.capabilities.protocol_major,
                    host_minor: welcome.capabilities.protocol_minor,
                });
            }
            return Err(map_app_error_to_transport(err));
        }
        if welcome.capabilities.protocol_major != client_major {
            return Err(TransportError::MajorMismatch {
                client_major,
                client_minor,
                host_major: welcome.capabilities.protocol_major,
                host_minor: welcome.capabilities.protocol_minor,
            });
        }
    }

    Ok((true, welcome_opt, rtt_us))
}

/// Sends an online E2EE `ClientCommandEnvelope` to an online Host via Tier-3 Binary WSS (`BlindWireFrame`),
/// enforcing `ProtocolMajorMismatch` and zero plaintext visibility on `cc-relay`.
#[allow(clippy::too_many_arguments)]
pub async fn send_command_via_relay_wss(
    ws_url: &str,
    auth_token: Option<&str>,
    client_identity: &DeviceIdentity,
    host_x25519_pub: &[u8; 32],
    target_key_prefix: [u8; 16],
    mut env: ClientCommandEnvelope,
    client_major: u8,
    client_minor: u8,
    timeout: Duration,
) -> Result<(CommandAck, u32), TransportError> {
    client_identity.sign_command_envelope(&mut env)?;
    let t0 = Instant::now();
    let mut ws = connect_relay_ws(ws_url, auth_token, timeout).await?;
    send_relay_packet(
        &mut ws,
        &RelayPacket::SubscribeClient {
            target_key_prefix,
            since_seq: u64::MAX,
        },
    )
    .await?;
    let host_online = match recv_relay_packet(&mut ws, timeout).await? {
        RelayPacket::SubscribeClientAck { host_online, .. } => host_online,
        _ => {
            return Err(TransportError::Protocol(
                "expected SubscribeClientAck".into(),
            ));
        }
    };
    if !host_online {
        let _ = ws.close(None).await;
        return Err(TransportError::HostOffline(
            "host not currently online at relay".into(),
        ));
    }

    let req_id = next_wss_req_id();
    let rpc_req = RelayWssRpcEnvelope::Command {
        hello: TransportHandshakeHello {
            client_major,
            client_minor,
            client_ed25519_pub_hex: client_identity.ed25519_pubkey_hex(),
            client_x25519_pub_hex: client_identity.x25519_pubkey_hex(),
            since_seq: u64::MAX,
            pairing_handshake_only: matches!(
                env.command,
                cc_protocol::ClientCommand::CompletePairingHandshake { .. }
            ),
            handshake_sig_hex: None,
        },
        command: Box::new(env),
        reply_x25519_pub: client_identity.x25519_pubkey_bytes(),
    };
    let (payload, compressed) = FrameCodec::encode_named(&rpc_req)?;
    let sealed = seal_offline_frame(
        host_x25519_pub,
        target_key_prefix,
        StreamKind::Rpc,
        req_id,
        &payload,
        compressed,
    )?;
    send_relay_packet(
        &mut ws,
        &RelayPacket::BlindWireFrame {
            raw_wire_frame: sealed.encode_wire()?,
        },
    )
    .await?;

    let deadline = Instant::now() + timeout;
    let reply = loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            let _ = ws.close(None).await;
            return Err(TransportError::Timeout(
                "tier-3 wss rpc response timed out".into(),
            ));
        }
        if let RelayPacket::BlindWireFrame { raw_wire_frame } =
            recv_relay_packet(&mut ws, remaining).await?
        {
            let Ok(wf) = WireFrame::decode_wire(&raw_wire_frame) else {
                continue;
            };
            if wf.header.stream_kind == StreamKind::Rpc
                && wf.header.seq_or_req_id == req_id
                && let Ok(pt) = open_offline_frame(&client_identity.x25519_seed(), &wf)
            {
                let rep: TransportRpcReply =
                    FrameCodec::decode_named(&pt, wf.header.is_compressed())?;
                break rep;
            }
        }
    };

    let rtt_us = (t0.elapsed().as_micros().max(1)).min(u32::MAX as u128) as u32;
    let _ = ws.close(None).await;
    match reply {
        TransportRpcReply::Ack(ack) => Ok((ack, rtt_us)),
        TransportRpcReply::Err(app_err) => Err(map_app_error_to_transport(app_err)),
    }
}

/// Opens a continuous Tier-3 E2EE Binary WSS event stream starting strictly after `since_seq`:
/// delivers all replayed `since_seq` frames synchronously, then pumps live events in background.
#[allow(clippy::too_many_arguments)]
pub async fn stream_events_via_relay_wss(
    ws_url: &str,
    auth_token: Option<&str>,
    target_key_prefix: [u8; 16],
    since_seq: u64,
    session_key: [u8; 32],
    timeout: Duration,
    tx: mpsc::UnboundedSender<EventEnvelope>,
    route_tx: Arc<watch::Sender<RouteState>>,
) -> Result<(u64, bool, tokio::task::JoinHandle<u64>), TransportError> {
    let t0 = Instant::now();
    let mut ws = connect_relay_ws(ws_url, auth_token, timeout).await?;
    send_relay_packet(
        &mut ws,
        &RelayPacket::SubscribeClient {
            target_key_prefix,
            since_seq,
        },
    )
    .await?;
    let (host_online, expected) = match recv_relay_packet(&mut ws, timeout).await? {
        RelayPacket::SubscribeClientAck {
            host_online,
            replayed_frames,
            ..
        } => (host_online, replayed_frames as usize),
        _ => {
            return Err(TransportError::Protocol(
                "expected SubscribeClientAck".into(),
            ));
        }
    };

    let mut cipher = SessionCipher::from_raw_key(session_key, SessionRole::Client);
    let mut max_seq = since_seq;
    let mut received = 0usize;
    while received < expected {
        match recv_relay_packet(&mut ws, timeout).await? {
            RelayPacket::BlindWireFrame { raw_wire_frame } => {
                let wf = WireFrame::decode_wire(&raw_wire_frame)?;
                if wf.header.stream_kind != StreamKind::Event {
                    continue;
                }
                let pt = cipher.open_frame(&wf)?;
                let ev: EventEnvelope = FrameCodec::decode_named(&pt, wf.header.is_compressed())?;
                max_seq = max_seq.max(ev.event_seq);
                let _ = tx.send(ev);
                received += 1;
            }
            _ => {
                return Err(TransportError::Protocol(
                    "expected BlindWireFrame during catchup".into(),
                ));
            }
        }
    }

    let rtt_us = (t0.elapsed().as_micros().max(1)).min(u32::MAX as u128) as u32;
    route_tx.send_modify(|s| {
        s.phase = if host_online {
            ConnectionPhase::Ready
        } else {
            ConnectionPhase::Offline
        };
        s.route_tier = if host_online {
            RouteTier::Tier3RelayWss
        } else {
            RouteTier::Offline
        };
        s.rtt_us = if host_online { Some(rtt_us) } else { None };
        s.relay_reachable = true;
        s.last_event_seq = s.last_event_seq.max(max_seq);
        s.status_error = None;
    });

    let handle = tokio::spawn(async move {
        let mut live_seq = max_seq;
        loop {
            tokio::select! {
                _ = tx.closed() => {
                    let _ = ws.close(None).await;
                    break;
                }
                msg = ws.next() => {
                    match msg {
                        Some(Ok(Message::Binary(bytes))) => {
                            let Ok(RelayPacket::BlindWireFrame { raw_wire_frame }) =
                                rmp_serde::from_slice::<RelayPacket>(&bytes)
                            else {
                                continue;
                            };
                            let Ok(wf) = WireFrame::decode_wire(&raw_wire_frame) else {
                                continue;
                            };
                            if wf.header.stream_kind != StreamKind::Event || wf.header.is_sealed_offline() {
                                continue;
                            }
                            if let Ok(pt) = cipher.open_frame(&wf)
                                && let Ok(ev) = FrameCodec::decode_named::<EventEnvelope>(&pt, wf.header.is_compressed())
                                && ev.event_seq > live_seq
                            {
                                live_seq = ev.event_seq;
                                route_tx.send_modify(|s| {
                                    s.last_event_seq = s.last_event_seq.max(live_seq);
                                });
                                if tx.send(ev).is_err() {
                                    break;
                                }
                            }
                        }
                        Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                        _ => {}
                    }
                }
            }
        }
        live_seq
    });

    Ok((max_seq, host_online, handle))
}

/// Host-side Tier-3 online WSS server daemon that registers at `cc-relay`, broadcasts live
/// E2EE events, negotiates `HostCapabilities`/`ProtocolMajorMismatch`, and executes online RPCs.
pub struct RelayWssHostServer {
    shutdown_tx: Option<oneshot::Sender<()>>,
    join: tokio::task::JoinHandle<()>,
}

impl RelayWssHostServer {
    pub async fn start(
        ws_url: &str,
        auth_token: Option<&str>,
        state: Arc<HostEndpointState>,
        session_key: [u8; 32],
        now_ms: i64,
        timeout: Duration,
    ) -> Result<Self, TransportError> {
        let prefix = state.identity.target_key_prefix();
        let started_at = Instant::now();
        let use_wall_clock = (current_wall_ms().saturating_sub(now_ms)).abs() <= 60_000;
        let mut ws = connect_relay_ws(ws_url, auth_token, timeout).await?;
        // Subscribe BEFORE snapshotting `initial_events` and `initial_allowlist` (in that exact order)
        // so every event in `initial_events` is reflected in `initial_allowlist`, while any pairing or
        // revocation committed during the `RegisterHost` RTT strictly arrives on `bcast_rx`/`revoke_rx` (`S-35` R4).
        let mut bcast_rx = state.subscribe_broadcast();
        let mut revoke_rx = state.subscribe_revocations();
        let initial_events = state.events_since(0).await;
        let initial_allowlist = state.authorized_clients_snapshot().await;
        let sig = sign_relay_host_register(&state.identity, &prefix, now_ms);
        send_relay_packet(
            &mut ws,
            &RelayPacket::RegisterHost {
                target_key_prefix: prefix,
                host_ed25519_pub_hex: state.identity.ed25519_pubkey_hex(),
                ts_ms: now_ms,
                sig_hex: sig,
                authorized_client_pubkeys: initial_allowlist,
                dnd_window_utc: None,
            },
        )
        .await?;
        match recv_relay_packet(&mut ws, timeout).await? {
            RelayPacket::RegisterHostAck { ok: true, .. } => {}
            RelayPacket::RegisterHostAck {
                error: Some(err), ..
            } => return Err(map_app_error_to_transport(err)),
            _ => return Err(TransportError::Protocol("host registration rejected".into())),
        }

        let mut stream_session_key_hex = encode_hex(&session_key);
        let mut cipher = SessionCipher::from_raw_key(session_key, SessionRole::Host);
        let mut published_seq = 0u64;

        for ev in initial_events {
            published_seq = published_seq.max(ev.event_seq);
            let (payload, compressed) = FrameCodec::encode_named(&ev)?;
            let wf =
                cipher.seal_frame(StreamKind::Event, prefix, ev.event_seq, &payload, compressed)?;
            send_relay_packet(
                &mut ws,
                &RelayPacket::BlindWireFrame {
                    raw_wire_frame: wf.encode_wire()?,
                },
            )
            .await?;
        }

        let (shutdown_tx, mut shutdown_rx) = oneshot::channel();
        let (pty_out_tx, mut pty_out_rx) = mpsc::channel::<PtyControlFrame>(4);
        let mut pty_out_seq = 1u64;
        let join = tokio::spawn(async move {
            let next_sync_ts = |base_now_ms: i64, started: Instant, wall_mode: bool| -> i64 {
                if wall_mode {
                    current_wall_ms()
                } else {
                    base_now_ms + started.elapsed().as_millis() as i64
                }
            };
            // Tracks revoked client pubkeys whose stream key rotation & Relay allowlist sync
            // have already been executed so `revoke_rx`, `bcast_rx`, and inline `Command`
            // never double-rotate and orphan an emitted event's key (`S-35` R2).
            let mut handled_revocations: HashSet<String> = HashSet::new();
            loop {
                tokio::select! {
                    biased;
                    _ = &mut shutdown_rx => {
                        let _ = ws.close(None).await;
                        break;
                    }
                    revoked_res = revoke_rx.recv() => {
                        match revoked_res {
                            Ok(pk) => {
                                let norm = pk.trim().to_ascii_lowercase();
                                if handled_revocations.insert(norm) {
                                    let Ok(fresh) = DeviceIdentity::generate() else {
                                        break;
                                    };
                                    let rotated_key = fresh.x25519_seed();
                                    cipher = SessionCipher::from_raw_key(rotated_key, SessionRole::Host);
                                    stream_session_key_hex = encode_hex(&rotated_key);
                                    if let Some(allowlist) = state.authorized_clients_snapshot().await {
                                        let sync_ts = next_sync_ts(now_ms, started_at, use_wall_clock);
                                        let sync_sig = sign_relay_host_register(&state.identity, &prefix, sync_ts);
                                        if send_relay_packet(
                                            &mut ws,
                                            &RelayPacket::RegisterHost {
                                                target_key_prefix: prefix,
                                                host_ed25519_pub_hex: state.identity.ed25519_pubkey_hex(),
                                                ts_ms: sync_ts,
                                                sig_hex: sync_sig,
                                                authorized_client_pubkeys: Some(allowlist),
                                                dnd_window_utc: None,
                                            },
                                        )
                                        .await
                                        .is_err()
                                        {
                                            break;
                                        }
                                    }
                                }
                            }
                            Err(broadcast::error::RecvError::Lagged(_)) => {
                                // Fail closed on lagged revocations: rotate stream key immediately and
                                // resync authoritative allowlist to `cc-relay` (`S-35` R3).
                                let Ok(fresh) = DeviceIdentity::generate() else {
                                    break;
                                };
                                let rotated_key = fresh.x25519_seed();
                                cipher = SessionCipher::from_raw_key(rotated_key, SessionRole::Host);
                                stream_session_key_hex = encode_hex(&rotated_key);
                                if let Some(allowlist) = state.authorized_clients_snapshot().await {
                                    let sync_ts = next_sync_ts(now_ms, started_at, use_wall_clock);
                                    let sync_sig = sign_relay_host_register(&state.identity, &prefix, sync_ts);
                                    if send_relay_packet(
                                        &mut ws,
                                        &RelayPacket::RegisterHost {
                                            target_key_prefix: prefix,
                                            host_ed25519_pub_hex: state.identity.ed25519_pubkey_hex(),
                                            ts_ms: sync_ts,
                                            sig_hex: sync_sig,
                                            authorized_client_pubkeys: Some(allowlist),
                                            dnd_window_utc: None,
                                        },
                                    )
                                    .await
                                    .is_err()
                                    {
                                        break;
                                    }
                                }
                            }
                            Err(broadcast::error::RecvError::Closed) => break,
                        }
                    }
                    live = bcast_rx.recv() => {
                        match live {
                            Ok(ev) => {
                                // Always process `AuthorizedClientUpdated` (even if `event_seq <= published_seq`
                                // from out-of-order concurrent IPC vs WSS RPC), gating only `BlindWireFrame`
                                // republishing on `event_seq > published_seq` (`S-35` R4).
                                if let cc_protocol::DomainEvent::AuthorizedClientUpdated {
                                    ref client_pubkey_hex,
                                    revoked,
                                    ..
                                } = ev.event
                                {
                                    let should_sync = if revoked {
                                        let norm = client_pubkey_hex.trim().to_ascii_lowercase();
                                        if handled_revocations.insert(norm) {
                                            let Ok(fresh) = DeviceIdentity::generate() else {
                                                break;
                                            };
                                            let rotated_key = fresh.x25519_seed();
                                            cipher = SessionCipher::from_raw_key(rotated_key, SessionRole::Host);
                                            stream_session_key_hex = encode_hex(&rotated_key);
                                            true
                                        } else {
                                            false
                                        }
                                    } else {
                                        true
                                    };
                                    if should_sync
                                        && let Some(allowlist) = state.authorized_clients_snapshot().await
                                    {
                                        let sync_ts = next_sync_ts(now_ms, started_at, use_wall_clock);
                                        let sync_sig = sign_relay_host_register(&state.identity, &prefix, sync_ts);
                                        if send_relay_packet(
                                            &mut ws,
                                            &RelayPacket::RegisterHost {
                                                target_key_prefix: prefix,
                                                host_ed25519_pub_hex: state.identity.ed25519_pubkey_hex(),
                                                ts_ms: sync_ts,
                                                sig_hex: sync_sig,
                                                authorized_client_pubkeys: Some(allowlist),
                                                dnd_window_utc: None,
                                            },
                                        )
                                        .await
                                        .is_err()
                                        {
                                            break;
                                        }
                                    }
                                }
                                if ev.event_seq > published_seq {
                                    published_seq = ev.event_seq;
                                    if let Ok((payload, compressed)) = FrameCodec::encode_named(&ev)
                                        && let Ok(wf) = cipher.seal_frame(StreamKind::Event, prefix, ev.event_seq, &payload, compressed)
                                        && let Ok(raw) = wf.encode_wire()
                                        && send_relay_packet(&mut ws, &RelayPacket::BlindWireFrame { raw_wire_frame: raw }).await.is_err()
                                    {
                                        break;
                                    }
                                }
                            }
                            Err(broadcast::error::RecvError::Lagged(_)) => {
                                let missed = state.events_since(published_seq).await;
                                let mut send_failed = false;
                                let mut allowlist_synced = false;
                                for ev in missed {
                                    published_seq = published_seq.max(ev.event_seq);
                                    if let cc_protocol::DomainEvent::AuthorizedClientUpdated {
                                        ref client_pubkey_hex,
                                        revoked,
                                        ..
                                    } = ev.event
                                    {
                                        let should_sync = if revoked {
                                            let norm = client_pubkey_hex.trim().to_ascii_lowercase();
                                            if handled_revocations.insert(norm) {
                                                let Ok(fresh) = DeviceIdentity::generate() else {
                                                    send_failed = true;
                                                    break;
                                                };
                                                let rotated_key = fresh.x25519_seed();
                                                cipher = SessionCipher::from_raw_key(rotated_key, SessionRole::Host);
                                                stream_session_key_hex = encode_hex(&rotated_key);
                                                true
                                            } else {
                                                false
                                            }
                                        } else {
                                            true
                                        };
                                        if should_sync
                                            && let Some(allowlist) = state.authorized_clients_snapshot().await
                                        {
                                            let sync_ts = next_sync_ts(now_ms, started_at, use_wall_clock);
                                            let sync_sig = sign_relay_host_register(&state.identity, &prefix, sync_ts);
                                            if send_relay_packet(
                                                &mut ws,
                                                &RelayPacket::RegisterHost {
                                                    target_key_prefix: prefix,
                                                    host_ed25519_pub_hex: state.identity.ed25519_pubkey_hex(),
                                                    ts_ms: sync_ts,
                                                    sig_hex: sync_sig,
                                                    authorized_client_pubkeys: Some(allowlist),
                                                    dnd_window_utc: None,
                                                },
                                            )
                                            .await
                                            .is_err()
                                            {
                                                send_failed = true;
                                                break;
                                            }
                                            allowlist_synced = true;
                                        }
                                    }
                                    if let Ok((payload, compressed)) = FrameCodec::encode_named(&ev)
                                        && let Ok(wf) = cipher.seal_frame(StreamKind::Event, prefix, ev.event_seq, &payload, compressed)
                                        && let Ok(raw) = wf.encode_wire()
                                        && send_relay_packet(&mut ws, &RelayPacket::BlindWireFrame { raw_wire_frame: raw }).await.is_err()
                                    {
                                        send_failed = true;
                                        break;
                                    }
                                }
                                // Always resync authoritative allowlist on `bcast_rx` lag even if `missed` was empty (`S-35` R4).
                                if !send_failed
                                    && !allowlist_synced
                                    && let Some(allowlist) = state.authorized_clients_snapshot().await
                                {
                                    let sync_ts = next_sync_ts(now_ms, started_at, use_wall_clock);
                                    let sync_sig = sign_relay_host_register(&state.identity, &prefix, sync_ts);
                                    if send_relay_packet(
                                        &mut ws,
                                        &RelayPacket::RegisterHost {
                                            target_key_prefix: prefix,
                                            host_ed25519_pub_hex: state.identity.ed25519_pubkey_hex(),
                                            ts_ms: sync_ts,
                                            sig_hex: sync_sig,
                                            authorized_client_pubkeys: Some(allowlist),
                                            dnd_window_utc: None,
                                        },
                                    )
                                    .await
                                    .is_err()
                                    {
                                        send_failed = true;
                                    }
                                }
                                if send_failed {
                                    break;
                                }
                            }
                            Err(broadcast::error::RecvError::Closed) => break,
                        }
                    }
                    incoming = ws.next() => {
                        let Some(Ok(Message::Binary(bytes))) = incoming else {
                            if incoming.is_none() || matches!(incoming, Some(Ok(Message::Close(_))) | Some(Err(_))) {
                                break;
                            }
                            continue;
                        };
                        let Ok(RelayPacket::BlindWireFrame { raw_wire_frame }) =
                            rmp_serde::from_slice::<RelayPacket>(&bytes)
                        else {
                            continue;
                        };
                        let Ok(wf) = WireFrame::decode_wire(&raw_wire_frame) else { continue };
                        if wf.header.target_key_prefix != prefix {
                            continue;
                        }
                        if wf.header.stream_kind == StreamKind::Pty {
                            // Never accept unauthenticated `flags.bit1 = 1` sealed frames for PTY execution:
                            // only clients holding the active authenticated `SessionCipher` may drive PTY I/O.
                            if wf.header.is_sealed_offline() {
                                continue;
                            }
                            if let Ok(pt) = cipher.open_frame(&wf)
                                && let Ok(pty_frame) = FrameCodec::decode_named::<PtyControlFrame>(&pt, wf.header.is_compressed())
                                && let Some(handler) = &state.on_pty_frame
                            {
                                (handler)(pty_frame, pty_out_tx.clone());
                            }
                            continue;
                        }
                        if !wf.header.is_sealed_offline() {
                            continue;
                        }
                        let Ok(pt) = open_offline_frame(&state.identity.x25519_seed(), &wf) else {
                            continue;
                        };
                        if wf.header.stream_kind != StreamKind::Rpc {
                            continue;
                        }
                        let Ok(req) = FrameCodec::decode_named::<RelayWssRpcEnvelope>(&pt, wf.header.is_compressed()) else {
                            continue;
                        };
                        match req {
                            RelayWssRpcEnvelope::Handshake { hello, reply_x25519_pub, sig_hex } => {
                                let reply_x_hex = encode_hex(&reply_x25519_pub);
                                let pop_ok = sig_hex.as_deref().is_some_and(|sig| {
                                    verify_relay_wss_handshake(
                                        &hello.client_ed25519_pub_hex,
                                        &prefix,
                                        hello.client_major,
                                        hello.client_minor,
                                        &reply_x25519_pub,
                                        sig,
                                    )
                                    .is_ok()
                                }) && hello
                                    .client_x25519_pub_hex
                                    .trim()
                                    .eq_ignore_ascii_case(&reply_x_hex);
                                let err_opt = if hello.client_major != state.capabilities.protocol_major {
                                    Some(AppError::protocol_major_mismatch(
                                        hello.client_major,
                                        hello.client_minor,
                                        state.capabilities.protocol_major,
                                        state.capabilities.protocol_minor,
                                        Some(state.host_id.clone()),
                                    ))
                                } else if !pop_ok {
                                    Some(AppError::from_code(
                                        cc_protocol::ErrorCode::FrameIntegrityFailed,
                                        Some(state.host_id.clone()),
                                        None,
                                    ))
                                } else {
                                    state.verify_client_pubkey(&hello.client_ed25519_pub_hex).await.err()
                                };
                                let welcome = TransportHandshakeWelcome {
                                    host_id: state.host_id.clone(),
                                    host_alias: state.host_alias.clone(),
                                    capabilities: state.capabilities.clone(),
                                    session_salt: [0u8; 32],
                                    relay_session_key_hex: if err_opt.is_none() {
                                        Some(stream_session_key_hex.clone())
                                    } else {
                                        None
                                    },
                                    error: err_opt,
                                };
                                if let Ok((rep_p, rep_c)) = FrameCodec::encode_named(&welcome)
                                    && let Ok(rep_wf) = seal_offline_frame(
                                        &reply_x25519_pub,
                                        prefix,
                                        StreamKind::Rpc,
                                        wf.header.seq_or_req_id,
                                        &rep_p,
                                        rep_c,
                                    )
                                    && let Ok(raw) = rep_wf.encode_wire()
                                    && send_relay_packet(&mut ws, &RelayPacket::BlindWireFrame { raw_wire_frame: raw }).await.is_err()
                                {
                                    break;
                                }
                            }
                            RelayWssRpcEnvelope::Command { hello, command, reply_x25519_pub } => {
                                let reply_x_hex = encode_hex(&reply_x25519_pub);
                                let sig_valid = verify_command_envelope(&command).is_ok();
                                let pairing_req = match &command.command {
                                    cc_protocol::ClientCommand::CompletePairingHandshake { request, .. } => Some(request),
                                    _ => None,
                                };
                                let auth_err = if command.host_id != state.host_id || !sig_valid {
                                    Some(AppError::from_code(
                                        cc_protocol::ErrorCode::FrameIntegrityFailed,
                                        Some(state.host_id.clone()),
                                        None,
                                    ))
                                } else if let Some(req) = pairing_req {
                                    let req_ed = req.client_ed25519_pub_hex.trim();
                                    let req_x = req.client_x25519_pub_hex.trim();
                                    if state.is_client_explicitly_revoked(&hello.client_ed25519_pub_hex).await
                                        || state.is_client_explicitly_revoked(&command.client_pubkey_hex).await
                                        || state.is_client_explicitly_revoked(req_ed).await
                                        || !command.client_pubkey_hex.trim().eq_ignore_ascii_case(hello.client_ed25519_pub_hex.trim())
                                        || !req_ed.eq_ignore_ascii_case(hello.client_ed25519_pub_hex.trim())
                                        || !req_x.eq_ignore_ascii_case(hello.client_x25519_pub_hex.trim())
                                        || !req_x.eq_ignore_ascii_case(&reply_x_hex)
                                    {
                                        Some(AppError::from_code(
                                            cc_protocol::ErrorCode::DeviceRevoked,
                                            Some(state.host_id.clone()),
                                            None,
                                        ))
                                    } else {
                                        None
                                    }
                                } else if let Err(err) = state.verify_client_pubkey(&hello.client_ed25519_pub_hex).await {
                                    Some(err)
                                } else if let Err(err) = state.verify_client_pubkey(&command.client_pubkey_hex).await {
                                    Some(err)
                                } else if state.has_client_access_policy().await
                                    && !command.client_pubkey_hex.trim().eq_ignore_ascii_case(hello.client_ed25519_pub_hex.trim())
                                {
                                    Some(AppError::from_code(
                                        cc_protocol::ErrorCode::DeviceRevoked,
                                        Some(state.host_id.clone()),
                                        None,
                                    ))
                                } else {
                                    None
                                };
                                let reply = if hello.client_major != state.capabilities.protocol_major {
                                    TransportRpcReply::Err(AppError::protocol_major_mismatch(
                                        hello.client_major,
                                        hello.client_minor,
                                        state.capabilities.protocol_major,
                                        state.capabilities.protocol_minor,
                                        Some(state.host_id.clone()),
                                    ))
                                } else if let Some(err) = auth_err {
                                    TransportRpcReply::Err(err)
                                } else {
                                    match (state.on_command)(*command) {
                                        Ok((ack, emitted)) => {
                                            let mut auth_changed = false;
                                            let mut send_failed = false;
                                            for ev in emitted {
                                                let mut rotate_now = false;
                                                if let cc_protocol::DomainEvent::AuthorizedClientUpdated {
                                                    ref client_pubkey_hex,
                                                    revoked,
                                                    ..
                                                } = ev.event
                                                {
                                                    auth_changed = true;
                                                    if revoked {
                                                        let norm = client_pubkey_hex.trim().to_ascii_lowercase();
                                                        rotate_now = handled_revocations.insert(norm);
                                                    }
                                                }
                                                published_seq = published_seq.max(ev.event_seq);
                                                state.push_event(ev.clone()).await;
                                                if rotate_now {
                                                    let Ok(fresh) = DeviceIdentity::generate() else {
                                                        send_failed = true;
                                                        break;
                                                    };
                                                    let rotated_key = fresh.x25519_seed();
                                                    cipher = SessionCipher::from_raw_key(rotated_key, SessionRole::Host);
                                                    stream_session_key_hex = encode_hex(&rotated_key);
                                                }
                                                if let Ok((ep, ec)) = FrameCodec::encode_named(&ev)
                                                    && let Ok(ewf) = cipher.seal_frame(StreamKind::Event, prefix, ev.event_seq, &ep, ec)
                                                    && let Ok(raw) = ewf.encode_wire()
                                                    && send_relay_packet(&mut ws, &RelayPacket::BlindWireFrame { raw_wire_frame: raw }).await.is_err()
                                                {
                                                    send_failed = true;
                                                    break;
                                                }
                                            }
                                            if send_failed {
                                                break;
                                            }
                                            if auth_changed
                                                && let Some(allowlist) = state.authorized_clients_snapshot().await
                                            {
                                                let sync_ts = next_sync_ts(now_ms, started_at, use_wall_clock);
                                                let sync_sig = sign_relay_host_register(&state.identity, &prefix, sync_ts);
                                                if send_relay_packet(
                                                    &mut ws,
                                                    &RelayPacket::RegisterHost {
                                                        target_key_prefix: prefix,
                                                        host_ed25519_pub_hex: state.identity.ed25519_pubkey_hex(),
                                                        ts_ms: sync_ts,
                                                        sig_hex: sync_sig,
                                                        authorized_client_pubkeys: Some(allowlist),
                                                        dnd_window_utc: None,
                                                    },
                                                )
                                                .await
                                                .is_err()
                                                {
                                                    break;
                                                }
                                            }
                                            TransportRpcReply::Ack(ack)
                                        }
                                        Err(app_err) => TransportRpcReply::Err(app_err),
                                    }
                                };
                                if let Ok((rep_p, rep_c)) = FrameCodec::encode_named(&reply)
                                    && let Ok(rep_wf) = seal_offline_frame(
                                        &reply_x25519_pub,
                                        prefix,
                                        StreamKind::Rpc,
                                        wf.header.seq_or_req_id,
                                        &rep_p,
                                        rep_c,
                                    )
                                    && let Ok(raw) = rep_wf.encode_wire()
                                    && send_relay_packet(&mut ws, &RelayPacket::BlindWireFrame { raw_wire_frame: raw }).await.is_err()
                                {
                                    break;
                                }
                            }
                        }
                    }
                    Some(pty_out) = pty_out_rx.recv() => {
                        if let Ok((payload, compressed)) = FrameCodec::encode_named(&pty_out)
                            && let Ok(wf) = cipher.seal_frame(
                                StreamKind::Pty,
                                prefix,
                                pty_out_seq,
                                &payload,
                                compressed,
                            )
                            && let Ok(raw) = wf.encode_wire()
                        {
                            pty_out_seq = pty_out_seq.saturating_add(1);
                            if send_relay_packet(
                                &mut ws,
                                &RelayPacket::BlindWireFrame {
                                    raw_wire_frame: raw,
                                },
                            )
                            .await
                            .is_err()
                            {
                                break;
                            }
                        }
                    }
                }
            }
        });

        Ok(Self {
            shutdown_tx: Some(shutdown_tx),
            join,
        })
    }

    /// Returns `true` if the underlying Relay WebSocket forwarding loop has exited (e.g. remote close/error).
    pub fn is_finished(&self) -> bool {
        self.join.is_finished()
    }

    pub async fn shutdown(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        let _ = self.join.await;
    }
}

/// Host registers online at `cc-relay` and pushes opaque E2EE Event `WireFrame`s into Relay's blind ring.
pub async fn host_register_and_publish_events_via_relay(
    ws_url: &str,
    auth_token: Option<&str>,
    host_identity: &DeviceIdentity,
    session_key: [u8; 32],
    events: &[EventEnvelope],
    now_ms: i64,
    timeout: Duration,
) -> Result<WsConn, TransportError> {
    let prefix = host_identity.target_key_prefix();
    let mut ws = connect_relay_ws(ws_url, auth_token, timeout).await?;
    let sig = sign_relay_host_register(host_identity, &prefix, now_ms);
    send_relay_packet(
        &mut ws,
        &RelayPacket::RegisterHost {
            target_key_prefix: prefix,
            host_ed25519_pub_hex: host_identity.ed25519_pubkey_hex(),
            ts_ms: now_ms,
            sig_hex: sig,
            authorized_client_pubkeys: None,
            dnd_window_utc: None,
        },
    )
    .await?;
    match recv_relay_packet(&mut ws, timeout).await? {
        RelayPacket::RegisterHostAck { ok: true, .. } => {}
        RelayPacket::RegisterHostAck {
            error: Some(err), ..
        } => return Err(map_app_error_to_transport(err)),
        _ => return Err(TransportError::Protocol("host registration rejected".into())),
    }

    let mut cipher = SessionCipher::from_raw_key(session_key, SessionRole::Host);
    for ev in events {
        let (payload, compressed) = FrameCodec::encode_named(ev)?;
        let wf = cipher.seal_frame(StreamKind::Event, prefix, ev.event_seq, &payload, compressed)?;
        send_relay_packet(
            &mut ws,
            &RelayPacket::BlindWireFrame {
                raw_wire_frame: wf.encode_wire()?,
            },
        )
        .await?;
    }
    Ok(ws)
}

/// Client signs & seals a `ClientCommandEnvelope` into a `flags.bit1 = 1` Sealed Offline Mailbox frame
/// and enqueues it at `cc-relay`.
#[allow(clippy::too_many_arguments)]
pub async fn enqueue_offline_mailbox_via_relay(
    ws_url: &str,
    auth_token: Option<&str>,
    client_identity: &DeviceIdentity,
    host_x25519_pub: &[u8; 32],
    target_key_prefix: [u8; 16],
    mut env: ClientCommandEnvelope,
    now_ms: i64,
    timeout: Duration,
) -> Result<(CommandAck, u32, u64), TransportError> {
    client_identity.sign_command_envelope(&mut env)?;
    let cmd_id = env.client_cmd_id;
    let (payload, compressed) = FrameCodec::encode_named(&env)?;
    let sealed = seal_offline_frame(
        host_x25519_pub,
        target_key_prefix,
        StreamKind::Rpc,
        1,
        &payload,
        compressed,
    )?;
    let raw_sealed_frame = sealed.encode_wire()?;
    let sig_hex = sign_mailbox_enqueue(
        client_identity,
        &target_key_prefix,
        cmd_id,
        &raw_sealed_frame,
        now_ms,
    );

    let mut ws = connect_relay_ws(ws_url, auth_token, timeout).await?;
    send_relay_packet(
        &mut ws,
        &RelayPacket::MailboxEnqueue {
            target_key_prefix,
            cmd_id,
            sender_pubkey_hex: client_identity.ed25519_pubkey_hex(),
            raw_sealed_frame,
            now_ms,
            sig_hex,
        },
    )
    .await?;
    let resp = recv_relay_packet(&mut ws, timeout).await?;
    let _ = ws.close(None).await;

    match resp {
        RelayPacket::MailboxEnqueueAck {
            ok: true,
            queued_count,
            used_bytes,
            ..
        } => Ok((
            CommandAck {
                client_cmd_id: cmd_id,
                queued_offline: true,
                result_seq: None,
                already_consumed: false,
            },
            queued_count,
            used_bytes,
        )),
        RelayPacket::MailboxEnqueueAck {
            error: Some(err), ..
        } => Err(map_app_error_to_transport(err)),
        _ => Err(TransportError::Protocol(
            "unexpected mailbox enqueue response".into(),
        )),
    }
}

/// Client sends a signed `MailboxRevoke` directly to `cc-relay`, handling the `AlreadyConsumed` race.
#[allow(clippy::too_many_arguments)]
pub async fn revoke_offline_mailbox_via_relay(
    ws_url: &str,
    auth_token: Option<&str>,
    client_identity: &DeviceIdentity,
    target_key_prefix: [u8; 16],
    target_cmd_id: Uuid,
    now_ms: i64,
    timeout: Duration,
) -> Result<(bool, bool, u64), TransportError> {
    let sig_hex = sign_mailbox_revoke(client_identity, &target_key_prefix, target_cmd_id, now_ms);
    let mut ws = connect_relay_ws(ws_url, auth_token, timeout).await?;
    send_relay_packet(
        &mut ws,
        &RelayPacket::MailboxRevoke {
            target_key_prefix,
            cmd_id: target_cmd_id,
            sender_pubkey_hex: client_identity.ed25519_pubkey_hex(),
            now_ms,
            sig_hex,
        },
    )
    .await?;
    let resp = recv_relay_packet(&mut ws, timeout).await?;
    let _ = ws.close(None).await;

    match resp {
        RelayPacket::MailboxRevokeAck {
            removed,
            already_consumed,
            remaining_bytes,
            error,
            ..
        } => {
            if !removed && !already_consumed && let Some(err) = error {
                return Err(map_app_error_to_transport(err));
            }
            Ok((removed, already_consumed, remaining_bytes))
        }
        _ => Err(TransportError::Protocol(
            "unexpected mailbox revoke response".into(),
        )),
    }
}

/// Host authenticates, pulls pending sealed offline mailbox frames, and burns ACKed `cmd_id`s.
pub async fn host_pull_offline_mailbox_via_relay(
    ws_url: &str,
    auth_token: Option<&str>,
    host_identity: &DeviceIdentity,
    now_ms: i64,
    timeout: Duration,
) -> Result<Vec<RelayPulledItem>, TransportError> {
    let prefix = host_identity.target_key_prefix();
    let sig_hex = sign_mailbox_pull(host_identity, &prefix, now_ms);
    let mut ws = connect_relay_ws(ws_url, auth_token, timeout).await?;
    send_relay_packet(
        &mut ws,
        &RelayPacket::MailboxPull {
            target_key_prefix: prefix,
            host_ed25519_pub_hex: host_identity.ed25519_pubkey_hex(),
            now_ms,
            sig_hex,
        },
    )
    .await?;
    let resp = recv_relay_packet(&mut ws, timeout).await?;
    let _ = ws.close(None).await;
    match resp {
        RelayPacket::MailboxPullResp { items, error: None } => Ok(items),
        RelayPacket::MailboxPullResp {
            error: Some(err), ..
        } => Err(map_app_error_to_transport(err)),
        _ => Err(TransportError::Protocol(
            "unexpected mailbox pull response".into(),
        )),
    }
}

pub async fn host_ack_burn_mailbox_via_relay(
    ws_url: &str,
    auth_token: Option<&str>,
    host_identity: &DeviceIdentity,
    cmd_ids: &[Uuid],
    timeout: Duration,
) -> Result<u32, TransportError> {
    let prefix = host_identity.target_key_prefix();
    let sig_hex = sign_mailbox_ack_burn(host_identity, &prefix, cmd_ids);
    let mut ws = connect_relay_ws(ws_url, auth_token, timeout).await?;
    send_relay_packet(
        &mut ws,
        &RelayPacket::MailboxAckBurn {
            target_key_prefix: prefix,
            host_ed25519_pub_hex: host_identity.ed25519_pubkey_hex(),
            cmd_ids: cmd_ids.to_vec(),
            sig_hex,
        },
    )
    .await?;
    let resp = recv_relay_packet(&mut ws, timeout).await?;
    let _ = ws.close(None).await;
    match resp {
        RelayPacket::MailboxAckBurnResp {
            burned_count,
            error: None,
        } => Ok(burned_count),
        RelayPacket::MailboxAckBurnResp {
            error: Some(err), ..
        } => Err(map_app_error_to_transport(err)),
        _ => Err(TransportError::Protocol(
            "unexpected mailbox ack response".into(),
        )),
    }
}
