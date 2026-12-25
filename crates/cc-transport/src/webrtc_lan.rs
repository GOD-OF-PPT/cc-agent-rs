//! Pure-Rust `str0m 0.26.0` WebRTC DataChannel LAN direct transport (`S-32` / `SR-03`).
//!
//! Strictly compiled only in native `cc-transport` (NEVER `cc-client-wasm`), using
//! `str0m` (`default-features = false`) paired with our zero-`cmake` pure-Rust
//! `dimpl` (`rust-crypto`) + `rcgen` (`ring`) [`str0m::crypto::CryptoProvider`].
//!
//! Security & framing invariants:
//! - SDP `WebRtcLanOffer` / `WebRtcLanAnswer` are bound to `StreamKind::Rtc` (`5`) and exchanged
//!   strictly inside an already-authenticated E2EE channel (blocking unauthenticated LAN scans).
//! - Every payload sent over the ordered binary `RTCDataChannel` (`cc-e2ee-v2`) is STILL wrapped
//!   in an L0 `WireFrame` (`36B RoutingHeader` AAD + `12B nonce` + `ChaCha20-Poly1305` ciphertext
//!   via `SessionCipher`), providing double-layer E2EE even over local DTLS/SCTP.

use crate::error::TransportError;
use crate::ipc::HostEndpointState;
use crate::types::{CommandAck, TransportRpcReply};
use cc_crypto::{SessionCipher, SessionRole};
use cc_protocol::{
    AppError, ClientCommandEnvelope, ErrorCode, EventEnvelope, FrameCodec, PtyControlFrame,
    RtcSignalFrame, StreamKind, WireFrame,
};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Once};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use str0m::channel::ChannelId;
use str0m::change::{SdpAnswer, SdpOffer};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc};
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, oneshot};

/// Ordered binary WebRTC DataChannel label shared by Host `str0m` and Browser/iOS PWA clients.
pub const WEBRTC_LAN_CHANNEL_LABEL: &str = "cc-e2ee-v2";

/// Hard upper bound for a single background Make-Before-Break LAN direct probe (`S-32` §一 & §三).
pub const DEFAULT_WEBRTC_LAN_PROBE_BUDGET: Duration = Duration::from_millis(1_500);

/// Hard upper bound for an active LAN keepalive `LanPing`/`LanPong` before declaring UDP drop
/// and falling back silently to Tier-3 WSS (`< 2 s` SLA, `S-32` §4.2).
pub const DEFAULT_WEBRTC_LAN_PING_TIMEOUT: Duration = Duration::from_millis(1_500);

static STR0M_CRYPTO_INIT: Once = Once::new();

/// Idempotently installs our pure-Rust zero-`cmake` crypto provider for `str0m 0.26.0` once per process.
pub fn ensure_str0m_rust_crypto() {
    STR0M_CRYPTO_INIT.call_once(|| {
        crate::str0m_crypto::pure_rust_str0m_crypto_provider().install_process_default();
    });
}

fn current_unix_us() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_micros() as u64)
        .unwrap_or(0)
}

fn seal_msgpack_wire<T: serde::Serialize>(
    cipher: &mut SessionCipher,
    stream_kind: StreamKind,
    target_key_prefix: [u8; 16],
    seq_or_req_id: u64,
    value: &T,
) -> Result<Vec<u8>, TransportError> {
    let (payload, compressed) = FrameCodec::encode_named(value)?;
    let frame = cipher.seal_frame(
        stream_kind,
        target_key_prefix,
        seq_or_req_id,
        &payload,
        compressed,
    )?;
    frame.encode_wire().map_err(TransportError::from)
}

/// Handle to an active Host-side `str0m` WebRTC DataChannel session.
pub struct Str0mLanSessionHandle {
    local_addr: SocketAddr,
    offloaded_bytes: Arc<AtomicU64>,
    rejected_tampered_frames: Arc<AtomicU64>,
    event_tx: mpsc::UnboundedSender<EventEnvelope>,
    shutdown_tx: Option<oneshot::Sender<()>>,
}

impl Str0mLanSessionHandle {
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Total encrypted wire bytes offloaded directly over LAN DataChannel (0 VPS relay bytes).
    pub fn offloaded_bytes(&self) -> u64 {
        self.offloaded_bytes.load(Ordering::Relaxed)
    }

    /// Number of malformed or AEAD-tampered frames rejected on the DataChannel.
    pub fn rejected_tampered_frames(&self) -> u64 {
        self.rejected_tampered_frames.load(Ordering::Relaxed)
    }

    /// Enqueues a Host `EventEnvelope` for immediate AEAD transmission over the LAN DataChannel.
    pub fn push_event(&self, event: EventEnvelope) -> Result<(), TransportError> {
        self.event_tx
            .send(event)
            .map_err(|_| TransportError::HostOffline("str0m LAN session closed".into()))
    }

    /// Gracefully terminates the Host-side UDP driver loop (e.g. simulating LAN disconnect).
    pub fn shutdown(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

impl Drop for Str0mLanSessionHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Host-side ICE-lite pure-Rust `str0m 0.26.0` WebRTC LAN direct endpoint (`S-32` §一 & §五).
#[derive(Debug, Clone)]
pub struct Str0mLanHostServer {
    bind_addr: SocketAddr,
}

impl Str0mLanHostServer {
    /// Creates a Host-side `str0m` endpoint factory binding UDP sockets on `bind_addr`
    /// (e.g. `127.0.0.1:0` in tests or `<lan-ip>:0` in `cc-daemon`).
    pub fn new(bind_addr: SocketAddr) -> Self {
        ensure_str0m_rust_crypto();
        Self { bind_addr }
    }

    pub fn bind_addr(&self) -> SocketAddr {
        self.bind_addr
    }

    /// Accepts an E2EE-authenticated `RtcSignalFrame::WebRtcLanOffer`, spawns a passive ICE-lite
    /// `str0m::Rtc` UDP loop, and returns `RtcSignalFrame::WebRtcLanAnswer` + session handle.
    pub async fn accept_authenticated_offer(
        &self,
        offer_frame: RtcSignalFrame,
        session_key: [u8; 32],
        target_key_prefix: [u8; 16],
        host_state: Arc<HostEndpointState>,
    ) -> Result<(RtcSignalFrame, Str0mLanSessionHandle), TransportError> {
        self.accept_authenticated_offer_for_client(
            offer_frame,
            session_key,
            target_key_prefix,
            host_state,
            None,
        )
        .await
    }

    /// Accepts an E2EE-authenticated offer bound to a specific `client_pubkey_hex` so revoking
    /// that client terminates the active `str0m` DataChannel in `< 100 ms` (`S-33` §一 #1).
    pub async fn accept_authenticated_offer_for_client(
        &self,
        offer_frame: RtcSignalFrame,
        session_key: [u8; 32],
        target_key_prefix: [u8; 16],
        host_state: Arc<HostEndpointState>,
        client_pubkey_hex: Option<String>,
    ) -> Result<(RtcSignalFrame, Str0mLanSessionHandle), TransportError> {
        ensure_str0m_rust_crypto();

        let canonical_client = client_pubkey_hex
            .as_deref()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        if let Some(ref pk) = canonical_client
            && let Err(err) = host_state.verify_client_pubkey(pk).await
        {
            return Err(crate::ipc::map_app_error_to_transport(err));
        }

        let sdp = match offer_frame {
            RtcSignalFrame::WebRtcLanOffer { sdp, nonce_hex } => {
                if sdp.trim().is_empty() || nonce_hex.trim().is_empty() {
                    return Err(TransportError::Protocol(
                        "empty SDP or nonce in WebRtcLanOffer".into(),
                    ));
                }
                sdp
            }
            _ => {
                return Err(TransportError::Protocol(
                    "expected RtcSignalFrame::WebRtcLanOffer".into(),
                ));
            }
        };

        let socket = UdpSocket::bind(self.bind_addr)
            .await
            .map_err(|e| TransportError::Io(format!("str0m host UDP bind failed: {e}")))?;
        let local_addr = socket
            .local_addr()
            .map_err(|e| TransportError::Io(format!("str0m host local_addr failed: {e}")))?;

        let now = Instant::now();
        let mut rtc = Rtc::builder()
            .set_crypto_provider(Arc::new(
                crate::str0m_crypto::pure_rust_str0m_crypto_provider(),
            ))
            .set_ice_lite(true)
            .build(now);
        let host_candidate = Candidate::host(local_addr, "udp")
            .map_err(|e| TransportError::Protocol(format!("invalid host candidate: {e}")))?;
        rtc.add_local_candidate(host_candidate);

        let offer = SdpOffer::from_sdp_string(&sdp)
            .map_err(|e| TransportError::Protocol(format!("invalid SDP offer: {e}")))?;
        let answer = rtc
            .sdp_api()
            .accept_offer(offer)
            .map_err(|e| TransportError::Protocol(format!("str0m accept_offer failed: {e}")))?;

        let offloaded_bytes = Arc::new(AtomicU64::new(0));
        let rejected_tampered_frames = Arc::new(AtomicU64::new(0));
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let (shutdown_tx, shutdown_rx) = oneshot::channel();

        let driver_offloaded = Arc::clone(&offloaded_bytes);
        let driver_rejected = Arc::clone(&rejected_tampered_frames);
        let cipher = SessionCipher::from_raw_key(session_key, SessionRole::Host);

        tokio::spawn(async move {
            run_host_str0m_loop(
                rtc,
                socket,
                local_addr,
                cipher,
                target_key_prefix,
                host_state,
                canonical_client,
                driver_offloaded,
                driver_rejected,
                event_rx,
                shutdown_rx,
            )
            .await;
        });

        let answer_frame = RtcSignalFrame::WebRtcLanAnswer {
            sdp: answer.to_sdp_string(),
            accepted: true,
        };

        Ok((
            answer_frame,
            Str0mLanSessionHandle {
                local_addr,
                offloaded_bytes,
                rejected_tampered_frames,
                event_tx,
                shutdown_tx: Some(shutdown_tx),
            },
        ))
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_host_str0m_loop(
    mut rtc: Rtc,
    socket: UdpSocket,
    local_addr: SocketAddr,
    mut cipher: SessionCipher,
    target_key_prefix: [u8; 16],
    host_state: Arc<HostEndpointState>,
    bound_client_pubkey: Option<String>,
    offloaded_bytes: Arc<AtomicU64>,
    rejected_tampered_frames: Arc<AtomicU64>,
    mut event_rx: mpsc::UnboundedReceiver<EventEnvelope>,
    mut shutdown_rx: oneshot::Receiver<()>,
) {
    let mut open_channel: Option<ChannelId> = None;
    let mut queued_events: Vec<EventEnvelope> = Vec::new();
    let mut queued_pty_frames: Vec<PtyControlFrame> = Vec::new();
    let (pty_out_tx, mut pty_out_rx) = mpsc::channel::<PtyControlFrame>(16);
    let mut pty_out_seq = 1u64;
    let mut bcast_rx = host_state.subscribe_broadcast();
    let mut revoke_rx = host_state.subscribe_revocations();
    let mut buf = vec![0u8; 65_536];

    loop {
        // Strict str0m invariant: ALWAYS drain `poll_output` completely until `Output::Timeout`!
        let next_timeout = match drain_host_outputs(
            &mut rtc,
            &socket,
            &mut cipher,
            target_key_prefix,
            &host_state,
            bound_client_pubkey.as_deref(),
            &pty_out_tx,
            &offloaded_bytes,
            &rejected_tampered_frames,
            &mut open_channel,
            &mut queued_events,
            &mut queued_pty_frames,
            &mut pty_out_seq,
        )
        .await
        {
            Ok(Some(t)) => t,
            Ok(None) | Err(_) => break,
        };

        let sleep_dur = next_timeout.saturating_duration_since(Instant::now());
        let timer = tokio::time::sleep(sleep_dur);
        tokio::pin!(timer);

        tokio::select! {
            revoked = revoke_rx.recv() => {
                if let Ok(pk) = revoked
                    && bound_client_pubkey.as_deref() == Some(pk.as_str())
                {
                    rtc.disconnect();
                    let _ = drain_host_outputs(
                        &mut rtc,
                        &socket,
                        &mut cipher,
                        target_key_prefix,
                        &host_state,
                        bound_client_pubkey.as_deref(),
                        &pty_out_tx,
                        &offloaded_bytes,
                        &rejected_tampered_frames,
                        &mut open_channel,
                        &mut queued_events,
                        &mut queued_pty_frames,
                        &mut pty_out_seq,
                    ).await;
                    break;
                }
            }
            _ = &mut shutdown_rx => {
                rtc.disconnect();
                let _ = drain_host_outputs(
                    &mut rtc,
                    &socket,
                    &mut cipher,
                    target_key_prefix,
                    &host_state,
                    bound_client_pubkey.as_deref(),
                    &pty_out_tx,
                    &offloaded_bytes,
                    &rejected_tampered_frames,
                    &mut open_channel,
                    &mut queued_events,
                    &mut queued_pty_frames,
                    &mut pty_out_seq,
                ).await;
                break;
            }
            () = &mut timer => {
                if rtc.handle_input(Input::Timeout(Instant::now())).is_err() {
                    break;
                }
            }
            recv_res = socket.recv_from(&mut buf) => {
                match recv_res {
                    Ok((n, src)) => {
                        if let Ok(recv) = Receive::new(Protocol::Udp, src, local_addr, &buf[..n])
                            && rtc.handle_input(Input::Receive(Instant::now(), recv)).is_err()
                        {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            maybe_ev = event_rx.recv() => {
                if let Some(ev) = maybe_ev {
                    send_or_queue_host_event(
                        &mut rtc,
                        open_channel,
                        &mut cipher,
                        target_key_prefix,
                        &offloaded_bytes,
                        &mut queued_events,
                        ev,
                    );
                }
            }
            bcast_res = bcast_rx.recv() => {
                if let Ok(ev) = bcast_res {
                    send_or_queue_host_event(
                        &mut rtc,
                        open_channel,
                        &mut cipher,
                        target_key_prefix,
                        &offloaded_bytes,
                        &mut queued_events,
                        ev,
                    );
                }
            }
            Some(pty_out) = pty_out_rx.recv() => {
                send_or_queue_host_pty(
                    &mut rtc,
                    open_channel,
                    &mut cipher,
                    target_key_prefix,
                    &offloaded_bytes,
                    &mut queued_pty_frames,
                    &mut pty_out_seq,
                    pty_out,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn send_or_queue_host_pty(
    rtc: &mut Rtc,
    open_channel: Option<ChannelId>,
    cipher: &mut SessionCipher,
    target_key_prefix: [u8; 16],
    offloaded_bytes: &Arc<AtomicU64>,
    queued_pty_frames: &mut Vec<PtyControlFrame>,
    pty_out_seq: &mut u64,
    frame: PtyControlFrame,
) {
    if let Some(cid) = open_channel {
        let seq = *pty_out_seq;
        *pty_out_seq = pty_out_seq.saturating_add(1);
        if let Ok(wire) = seal_msgpack_wire(
            cipher,
            StreamKind::Pty,
            target_key_prefix,
            seq,
            &frame,
        ) && let Some(mut chan) = rtc.channel(cid)
            && chan.write(true, &wire).is_ok()
        {
            offloaded_bytes.fetch_add(wire.len() as u64, Ordering::Relaxed);
        }
    } else {
        queued_pty_frames.push(frame);
    }
}

fn send_or_queue_host_event(
    rtc: &mut Rtc,
    open_channel: Option<ChannelId>,
    cipher: &mut SessionCipher,
    target_key_prefix: [u8; 16],
    offloaded_bytes: &Arc<AtomicU64>,
    queued_events: &mut Vec<EventEnvelope>,
    ev: EventEnvelope,
) {
    if let Some(cid) = open_channel {
        if let Ok(wire) = seal_msgpack_wire(
            cipher,
            StreamKind::Event,
            target_key_prefix,
            ev.event_seq,
            &ev,
        ) && let Some(mut chan) = rtc.channel(cid)
            && chan.write(true, &wire).is_ok()
        {
            offloaded_bytes.fetch_add(wire.len() as u64, Ordering::Relaxed);
        }
    } else {
        queued_events.push(ev);
    }
}

#[allow(clippy::too_many_arguments)]
async fn drain_host_outputs(
    rtc: &mut Rtc,
    socket: &UdpSocket,
    cipher: &mut SessionCipher,
    target_key_prefix: [u8; 16],
    host_state: &Arc<HostEndpointState>,
    bound_client_pubkey: Option<&str>,
    pty_out_tx: &mpsc::Sender<PtyControlFrame>,
    offloaded_bytes: &Arc<AtomicU64>,
    rejected_tampered_frames: &Arc<AtomicU64>,
    open_channel: &mut Option<ChannelId>,
    queued_events: &mut Vec<EventEnvelope>,
    queued_pty_frames: &mut Vec<PtyControlFrame>,
    pty_out_seq: &mut u64,
) -> Result<Option<Instant>, TransportError> {
    loop {
        if !rtc.is_alive() {
            return Ok(None);
        }
        match rtc.poll_output() {
            Ok(Output::Timeout(t)) => return Ok(Some(t)),
            Ok(Output::Transmit(tx)) => {
                let _ = socket.send_to(&tx.contents, tx.destination).await;
            }
            Ok(Output::Event(ev)) => match ev {
                Event::ChannelOpen(cid, label) => {
                    if label == WEBRTC_LAN_CHANNEL_LABEL {
                        *open_channel = Some(cid);
                        let pending = std::mem::take(queued_events);
                        for pending_ev in pending {
                            send_or_queue_host_event(
                                rtc,
                                Some(cid),
                                cipher,
                                target_key_prefix,
                                offloaded_bytes,
                                queued_events,
                                pending_ev,
                            );
                        }
                        let pending_pty = std::mem::take(queued_pty_frames);
                        for pending_frame in pending_pty {
                            send_or_queue_host_pty(
                                rtc,
                                Some(cid),
                                cipher,
                                target_key_prefix,
                                offloaded_bytes,
                                queued_pty_frames,
                                pty_out_seq,
                                pending_frame,
                            );
                        }
                    }
                }
                Event::ChannelClose(cid) if *open_channel == Some(cid) => {
                    return Ok(None);
                }
                Event::ChannelData(data) => {
                    if !data.binary {
                        rejected_tampered_frames.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                    let frame = match WireFrame::decode_wire(&data.data) {
                        Ok(f) if f.header.target_key_prefix == target_key_prefix => f,
                        _ => {
                            rejected_tampered_frames.fetch_add(1, Ordering::Relaxed);
                            continue;
                        }
                    };
                    let plaintext = match cipher.open_frame(&frame) {
                        Ok(pt) => pt,
                        Err(_) => {
                            rejected_tampered_frames.fetch_add(1, Ordering::Relaxed);
                            continue;
                        }
                    };
                    offloaded_bytes.fetch_add(data.data.len() as u64, Ordering::Relaxed);

                    let compressed = frame.header.is_compressed();
                    match frame.header.stream_kind {
                        StreamKind::Rtc => {
                            if let Ok(RtcSignalFrame::LanPing { sent_at_us }) =
                                FrameCodec::decode_named::<RtcSignalFrame>(&plaintext, compressed)
                                && let Ok(pong_wire) = seal_msgpack_wire(
                                    cipher,
                                    StreamKind::Rtc,
                                    target_key_prefix,
                                    frame.header.seq_or_req_id,
                                    &RtcSignalFrame::LanPong { sent_at_us },
                                )
                                && let Some(mut chan) = rtc.channel(data.id)
                                && chan.write(true, &pong_wire).is_ok()
                            {
                                offloaded_bytes
                                    .fetch_add(pong_wire.len() as u64, Ordering::Relaxed);
                            }
                        }
                        StreamKind::Rpc => {
                            if let Ok(cmd_env) = FrameCodec::decode_named::<ClientCommandEnvelope>(
                                &plaintext,
                                compressed,
                            ) {
                                let auth_err = if cmd_env.host_id != host_state.host_id {
                                    Some(AppError::from_code(
                                        ErrorCode::FrameIntegrityFailed,
                                        Some(host_state.host_id.clone()),
                                        None,
                                    ))
                                } else if let Err(app_err) =
                                    host_state.verify_client_pubkey(&cmd_env.client_pubkey_hex).await
                                {
                                    Some(app_err)
                                } else if let Some(bound_pk) = bound_client_pubkey
                                    && !cmd_env
                                        .client_pubkey_hex
                                        .trim()
                                        .eq_ignore_ascii_case(bound_pk)
                                {
                                    Some(AppError::from_code(
                                        ErrorCode::DeviceRevoked,
                                        Some(host_state.host_id.clone()),
                                        None,
                                    ))
                                } else {
                                    None
                                };
                                let reply = if let Some(app_err) = auth_err {
                                    TransportRpcReply::Err(app_err)
                                } else {
                                    match (host_state.on_command)(cmd_env) {
                                        Ok((ack, emitted)) => {
                                            for emitted_ev in emitted {
                                                host_state.push_event(emitted_ev).await;
                                            }
                                            TransportRpcReply::Ack(ack)
                                        }
                                        Err(app_err) => TransportRpcReply::Err(app_err),
                                    }
                                };
                                if let Ok(reply_wire) = seal_msgpack_wire(
                                    cipher,
                                    StreamKind::Rpc,
                                    target_key_prefix,
                                    frame.header.seq_or_req_id,
                                    &reply,
                                ) && let Some(mut chan) = rtc.channel(data.id)
                                    && chan.write(true, &reply_wire).is_ok()
                                {
                                    offloaded_bytes
                                        .fetch_add(reply_wire.len() as u64, Ordering::Relaxed);
                                }
                            }
                        }
                        StreamKind::Pty => {
                            if let Ok(pty_frame) =
                                FrameCodec::decode_named::<PtyControlFrame>(&plaintext, compressed)
                                && let Some(handler) = &host_state.on_pty_frame
                            {
                                (handler)(pty_frame, pty_out_tx.clone());
                            }
                        }
                        _ => {}
                    }
                }
                Event::IceConnectionStateChange(IceConnectionState::Disconnected) => {
                    return Ok(None);
                }
                _ => {}
            },
            Err(e) => return Err(TransportError::Protocol(format!("str0m host poll: {e}"))),
        }
    }
}

type PendingPingMap = HashMap<u64, (Instant, oneshot::Sender<Result<u32, TransportError>>)>;
type PendingRpcMap = HashMap<u64, oneshot::Sender<Result<CommandAck, TransportError>>>;

enum ClientDriverCmd {
    Ping {
        reply_tx: oneshot::Sender<Result<u32, TransportError>>,
    },
    SendRpc {
        env: Box<ClientCommandEnvelope>,
        reply_tx: oneshot::Sender<Result<CommandAck, TransportError>>,
    },
    SendPty {
        frame: Box<PtyControlFrame>,
        reply_tx: oneshot::Sender<Result<(), TransportError>>,
    },
    SendRawBytes {
        bytes: Vec<u8>,
        reply_tx: oneshot::Sender<Result<(), TransportError>>,
    },
    Shutdown,
}

/// Active client-side pure-Rust `str0m 0.26.0` peer driving UDP ICE/DTLS/SCTP + L0 AEAD frames
/// (used for local loopback Make-Before-Break integration tests and native LAN verification).
pub struct Str0mLanClientSession {
    cmd_tx: mpsc::UnboundedSender<ClientDriverCmd>,
    event_rx: Option<mpsc::UnboundedReceiver<EventEnvelope>>,
    pty_rx: Option<mpsc::UnboundedReceiver<PtyControlFrame>>,
    offloaded_bytes: Arc<AtomicU64>,
    disconnected: Arc<std::sync::atomic::AtomicBool>,
}

impl Str0mLanClientSession {
    /// Creates an active SDP Offer targeting `WEBRTC_LAN_CHANNEL_LABEL`, exchanges it via caller's
    /// authenticated E2EE signaling closure, and completes ICE/DTLS/SCTP + first-frame AEAD Ping/Pong
    /// strictly within `probe_budget` (`<= 1,500 ms` Make-Before-Break).
    pub async fn connect_with_signaling<F, Fut>(
        bind_addr: SocketAddr,
        session_key: [u8; 32],
        target_key_prefix: [u8; 16],
        probe_budget: Duration,
        exchange_signal: F,
    ) -> Result<(Self, u32), TransportError>
    where
        F: FnOnce(RtcSignalFrame) -> Fut,
        Fut: std::future::Future<Output = Result<RtcSignalFrame, TransportError>>,
    {
        ensure_str0m_rust_crypto();

        // Single strict end-to-end probe deadline covering signaling + ICE/DTLS/SCTP + AEAD Ping/Pong
        let deadline = tokio::time::Instant::now() + probe_budget;

        let socket = UdpSocket::bind(bind_addr)
            .await
            .map_err(|e| TransportError::Io(format!("str0m client UDP bind failed: {e}")))?;
        let local_addr = socket
            .local_addr()
            .map_err(|e| TransportError::Io(format!("str0m client local_addr failed: {e}")))?;

        let now = Instant::now();
        let mut rtc = Rtc::builder()
            .set_crypto_provider(Arc::new(
                crate::str0m_crypto::pure_rust_str0m_crypto_provider(),
            ))
            .build(now);
        let local_candidate = Candidate::host(local_addr, "udp")
            .map_err(|e| TransportError::Protocol(format!("invalid client candidate: {e}")))?;
        rtc.add_local_candidate(local_candidate);

        let mut changes = rtc.sdp_api();
        let channel_id = changes.add_channel(WEBRTC_LAN_CHANNEL_LABEL.to_owned());
        let (offer, pending) = changes
            .apply()
            .ok_or_else(|| TransportError::Protocol("str0m failed to produce SDP offer".into()))?;

        let offer_frame = RtcSignalFrame::WebRtcLanOffer {
            sdp: offer.to_sdp_string(),
            nonce_hex: format!("{:016x}", current_unix_us()),
        };

        let answer_frame = tokio::time::timeout_at(deadline, exchange_signal(offer_frame))
            .await
            .map_err(|_| TransportError::Timeout("str0m SDP signaling exceeded probe budget".into()))??;

        let answer_sdp = match answer_frame {
            RtcSignalFrame::WebRtcLanAnswer { sdp, accepted: true } => sdp,
            RtcSignalFrame::WebRtcLanAnswer { accepted: false, .. } => {
                return Err(TransportError::Protocol(
                    "host rejected WebRtcLanOffer".into(),
                ));
            }
            _ => {
                return Err(TransportError::Protocol(
                    "expected RtcSignalFrame::WebRtcLanAnswer".into(),
                ));
            }
        };

        let answer = SdpAnswer::from_sdp_string(&answer_sdp)
            .map_err(|e| TransportError::Protocol(format!("invalid SDP answer: {e}")))?;
        rtc.sdp_api()
            .accept_answer(pending, answer)
            .map_err(|e| TransportError::Protocol(format!("str0m accept_answer failed: {e}")))?;

        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let (pty_tx, pty_rx) = mpsc::unbounded_channel();
        let (open_tx, open_rx) = oneshot::channel::<Result<(), TransportError>>();
        let offloaded_bytes = Arc::new(AtomicU64::new(0));
        let disconnected = Arc::new(std::sync::atomic::AtomicBool::new(false));

        let driver_offloaded = Arc::clone(&offloaded_bytes);
        let driver_disconnected = Arc::clone(&disconnected);
        let cipher = SessionCipher::from_raw_key(session_key, SessionRole::Client);

        tokio::spawn(async move {
            run_client_str0m_loop(
                rtc,
                socket,
                local_addr,
                channel_id,
                cipher,
                target_key_prefix,
                driver_offloaded,
                driver_disconnected,
                cmd_rx,
                event_tx,
                pty_tx,
                open_tx,
            )
            .await;
        });

        let session = Self {
            cmd_tx,
            event_rx: Some(event_rx),
            pty_rx: Some(pty_rx),
            offloaded_bytes,
            disconnected,
        };

        if let Err(err) = tokio::time::timeout_at(deadline, open_rx)
            .await
            .map_err(|_| {
                TransportError::Timeout("str0m DataChannel open exceeded probe budget".into())
            })
            .and_then(|res| {
                res.map_err(|_| {
                    TransportError::HostOffline("str0m client driver exited during open".into())
                })?
            })
        {
            session.shutdown();
            return Err(err);
        }

        // First-frame L0 AEAD LanPing/LanPong verification strictly inside the same probe deadline
        if tokio::time::Instant::now() >= deadline {
            session.shutdown();
            return Err(TransportError::Timeout(
                "str0m LAN probe budget exhausted before AEAD LanPing".into(),
            ));
        }
        let rtt_us = match tokio::time::timeout_at(deadline, session.ping()).await {
            Ok(Ok(rtt)) => rtt,
            Ok(Err(e)) => {
                session.shutdown();
                return Err(e);
            }
            Err(_) => {
                session.shutdown();
                return Err(TransportError::Timeout(
                    "str0m AEAD LanPing/LanPong exceeded probe budget".into(),
                ));
            }
        };

        Ok((session, rtt_us))
    }

    pub fn offloaded_bytes(&self) -> u64 {
        self.offloaded_bytes.load(Ordering::Relaxed)
    }

    pub fn is_disconnected(&self) -> bool {
        self.disconnected.load(Ordering::Relaxed)
    }

    pub fn take_event_receiver(&mut self) -> Option<mpsc::UnboundedReceiver<EventEnvelope>> {
        self.event_rx.take()
    }

    pub fn take_pty_receiver(&mut self) -> Option<mpsc::UnboundedReceiver<PtyControlFrame>> {
        self.pty_rx.take()
    }

    pub async fn send_pty_frame(&self, frame: PtyControlFrame) -> Result<(), TransportError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.cmd_tx
            .send(ClientDriverCmd::SendPty {
                frame: Box::new(frame),
                reply_tx,
            })
            .map_err(|_| TransportError::HostOffline("str0m client closed".into()))?;
        reply_rx
            .await
            .map_err(|_| TransportError::HostOffline("str0m PTY send cancelled".into()))?
    }

    pub async fn ping(&self) -> Result<u32, TransportError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.cmd_tx
            .send(ClientDriverCmd::Ping { reply_tx })
            .map_err(|_| TransportError::HostOffline("str0m client closed".into()))?;
        match tokio::time::timeout(DEFAULT_WEBRTC_LAN_PING_TIMEOUT, reply_rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err(TransportError::HostOffline("str0m ping cancelled".into())),
            Err(_) => {
                self.disconnected.store(true, Ordering::Relaxed);
                self.shutdown();
                Err(TransportError::Timeout(
                    "str0m LAN keepalive ping timed out; falling back to WSS".into(),
                ))
            }
        }
    }

    pub async fn send_command(
        &self,
        env: ClientCommandEnvelope,
    ) -> Result<CommandAck, TransportError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.cmd_tx
            .send(ClientDriverCmd::SendRpc {
                env: Box::new(env),
                reply_tx,
            })
            .map_err(|_| TransportError::HostOffline("str0m client closed".into()))?;
        reply_rx
            .await
            .map_err(|_| TransportError::HostOffline("str0m RPC cancelled".into()))?
    }

    /// Sends raw bytes over the binary DataChannel (used in security tests to verify AEAD tamper rejection).
    pub async fn send_raw_datachannel_bytes(&self, bytes: Vec<u8>) -> Result<(), TransportError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.cmd_tx
            .send(ClientDriverCmd::SendRawBytes { bytes, reply_tx })
            .map_err(|_| TransportError::HostOffline("str0m client closed".into()))?;
        reply_rx
            .await
            .map_err(|_| TransportError::HostOffline("str0m raw send cancelled".into()))?
    }

    pub fn shutdown(&self) {
        let _ = self.cmd_tx.send(ClientDriverCmd::Shutdown);
    }
}

impl Drop for Str0mLanClientSession {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_client_str0m_loop(
    mut rtc: Rtc,
    socket: UdpSocket,
    local_addr: SocketAddr,
    channel_id: ChannelId,
    mut cipher: SessionCipher,
    target_key_prefix: [u8; 16],
    offloaded_bytes: Arc<AtomicU64>,
    disconnected: Arc<std::sync::atomic::AtomicBool>,
    mut cmd_rx: mpsc::UnboundedReceiver<ClientDriverCmd>,
    event_tx: mpsc::UnboundedSender<EventEnvelope>,
    pty_tx: mpsc::UnboundedSender<PtyControlFrame>,
    open_tx: oneshot::Sender<Result<(), TransportError>>,
) {
    let mut open_tx = Some(open_tx);
    let mut channel_ready = false;
    let mut next_req_id: u64 = 1;
    let mut pending_pings: PendingPingMap = HashMap::new();
    let mut pending_rpcs: PendingRpcMap = HashMap::new();
    let mut buf = vec![0u8; 65_536];

    loop {
        let next_timeout = match drain_client_outputs(
            &mut rtc,
            &socket,
            channel_id,
            &mut cipher,
            &offloaded_bytes,
            &event_tx,
            &pty_tx,
            &mut open_tx,
            &mut channel_ready,
            &mut pending_pings,
            &mut pending_rpcs,
        )
        .await
        {
            Ok(Some(t)) => t,
            Ok(None) | Err(_) => break,
        };

        let sleep_dur = next_timeout.saturating_duration_since(Instant::now());
        let timer = tokio::time::sleep(sleep_dur);
        tokio::pin!(timer);

        tokio::select! {
            () = &mut timer => {
                if rtc.handle_input(Input::Timeout(Instant::now())).is_err() {
                    break;
                }
            }
            recv_res = socket.recv_from(&mut buf) => {
                match recv_res {
                    Ok((n, src)) => {
                        if let Ok(recv) = Receive::new(Protocol::Udp, src, local_addr, &buf[..n])
                            && rtc.handle_input(Input::Receive(Instant::now(), recv)).is_err()
                        {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            maybe_cmd = cmd_rx.recv() => {
                match maybe_cmd {
                    Some(ClientDriverCmd::Ping { reply_tx }) => {
                        if !channel_ready {
                            let _ = reply_tx.send(Err(TransportError::HostOffline("channel not open".into())));
                            continue;
                        }
                        let req_id = next_req_id;
                        next_req_id = next_req_id.saturating_add(1);
                        let sent_instant = Instant::now();
                        match seal_msgpack_wire(
                            &mut cipher,
                            StreamKind::Rtc,
                            target_key_prefix,
                            req_id,
                            &RtcSignalFrame::LanPing { sent_at_us: current_unix_us() },
                        ) {
                            Ok(wire) => {
                                if let Some(mut chan) = rtc.channel(channel_id)
                                    && chan.write(true, &wire).is_ok()
                                {
                                    offloaded_bytes.fetch_add(wire.len() as u64, Ordering::Relaxed);
                                    pending_pings.insert(req_id, (sent_instant, reply_tx));
                                } else {
                                    let _ = reply_tx.send(Err(TransportError::HostOffline("datachannel write failed".into())));
                                }
                            }
                            Err(e) => {
                                let _ = reply_tx.send(Err(e));
                            }
                        }
                    }
                    Some(ClientDriverCmd::SendRpc { env, reply_tx }) => {
                        if !channel_ready {
                            let _ = reply_tx.send(Err(TransportError::HostOffline("channel not open".into())));
                            continue;
                        }
                        let req_id = next_req_id;
                        next_req_id = next_req_id.saturating_add(1);
                        match seal_msgpack_wire(
                            &mut cipher,
                            StreamKind::Rpc,
                            target_key_prefix,
                            req_id,
                            env.as_ref(),
                        ) {
                            Ok(wire) => {
                                if let Some(mut chan) = rtc.channel(channel_id)
                                    && chan.write(true, &wire).is_ok()
                                {
                                    offloaded_bytes.fetch_add(wire.len() as u64, Ordering::Relaxed);
                                    pending_rpcs.insert(req_id, reply_tx);
                                } else {
                                    let _ = reply_tx.send(Err(TransportError::HostOffline("datachannel write failed".into())));
                                }
                            }
                            Err(e) => {
                                let _ = reply_tx.send(Err(e));
                            }
                        }
                    }
                    Some(ClientDriverCmd::SendPty { frame, reply_tx }) => {
                        if !channel_ready {
                            let _ = reply_tx.send(Err(TransportError::HostOffline("channel not open".into())));
                            continue;
                        }
                        let req_id = next_req_id;
                        next_req_id = next_req_id.saturating_add(1);
                        match seal_msgpack_wire(
                            &mut cipher,
                            StreamKind::Pty,
                            target_key_prefix,
                            req_id,
                            frame.as_ref(),
                        ) {
                            Ok(wire) => {
                                if let Some(mut chan) = rtc.channel(channel_id)
                                    && chan.write(true, &wire).is_ok()
                                {
                                    offloaded_bytes.fetch_add(wire.len() as u64, Ordering::Relaxed);
                                    let _ = reply_tx.send(Ok(()));
                                } else {
                                    let _ = reply_tx.send(Err(TransportError::HostOffline("datachannel write failed".into())));
                                }
                            }
                            Err(e) => {
                                let _ = reply_tx.send(Err(e));
                            }
                        }
                    }
                    Some(ClientDriverCmd::SendRawBytes { bytes, reply_tx }) => {
                        if let Some(mut chan) = rtc.channel(channel_id) {
                            let res = chan
                                .write(true, &bytes)
                                .map(|_| ())
                                .map_err(|e| TransportError::Protocol(format!("raw write: {e}")));
                            let _ = reply_tx.send(res);
                        } else {
                            let _ = reply_tx.send(Err(TransportError::HostOffline("channel closed".into())));
                        }
                    }
                    Some(ClientDriverCmd::Shutdown) | None => {
                        rtc.disconnect();
                        break;
                    }
                }
            }
        }
    }

    disconnected.store(true, Ordering::Relaxed);
    if let Some(tx) = open_tx.take() {
        let _ = tx.send(Err(TransportError::HostOffline(
            "str0m client disconnected before channel open".into(),
        )));
    }
    for (_, (_, tx)) in pending_pings {
        let _ = tx.send(Err(TransportError::HostOffline(
            "str0m LAN channel disconnected".into(),
        )));
    }
    for (_, tx) in pending_rpcs {
        let _ = tx.send(Err(TransportError::HostOffline(
            "str0m LAN channel disconnected".into(),
        )));
    }
}

#[allow(clippy::too_many_arguments)]
async fn drain_client_outputs(
    rtc: &mut Rtc,
    socket: &UdpSocket,
    channel_id: ChannelId,
    cipher: &mut SessionCipher,
    offloaded_bytes: &Arc<AtomicU64>,
    event_tx: &mpsc::UnboundedSender<EventEnvelope>,
    pty_tx: &mpsc::UnboundedSender<PtyControlFrame>,
    open_tx: &mut Option<oneshot::Sender<Result<(), TransportError>>>,
    channel_ready: &mut bool,
    pending_pings: &mut PendingPingMap,
    pending_rpcs: &mut PendingRpcMap,
) -> Result<Option<Instant>, TransportError> {
    loop {
        if !rtc.is_alive() {
            return Ok(None);
        }
        match rtc.poll_output() {
            Ok(Output::Timeout(t)) => return Ok(Some(t)),
            Ok(Output::Transmit(tx)) => {
                let _ = socket.send_to(&tx.contents, tx.destination).await;
            }
            Ok(Output::Event(ev)) => match ev {
                Event::ChannelOpen(cid, _) if cid == channel_id => {
                    *channel_ready = true;
                    if let Some(tx) = open_tx.take() {
                        let _ = tx.send(Ok(()));
                    }
                }
                Event::ChannelClose(cid) if cid == channel_id => {
                    return Ok(None);
                }
                Event::ChannelData(data) if data.binary => {
                    let Ok(frame) = WireFrame::decode_wire(&data.data) else {
                        continue;
                    };
                    let Ok(plaintext) = cipher.open_frame(&frame) else {
                        continue;
                    };
                    offloaded_bytes.fetch_add(data.data.len() as u64, Ordering::Relaxed);
                    let compressed = frame.header.is_compressed();
                    match frame.header.stream_kind {
                        StreamKind::Rtc => {
                            if let Ok(RtcSignalFrame::LanPong { .. }) =
                                FrameCodec::decode_named::<RtcSignalFrame>(&plaintext, compressed)
                                && let Some((sent_at, tx)) =
                                    pending_pings.remove(&frame.header.seq_or_req_id)
                            {
                                let rtt_us =
                                    sent_at.elapsed().as_micros().min(u32::MAX as u128) as u32;
                                let _ = tx.send(Ok(rtt_us.max(100)));
                            }
                        }
                        StreamKind::Rpc => {
                            if let Ok(reply) = FrameCodec::decode_named::<TransportRpcReply>(
                                &plaintext,
                                compressed,
                            ) && let Some(tx) =
                                pending_rpcs.remove(&frame.header.seq_or_req_id)
                            {
                                let res = match reply {
                                    TransportRpcReply::Ack(ack) => Ok(ack),
                                    TransportRpcReply::Err(app_err) => Err(
                                        crate::ipc::map_app_error_to_transport(app_err),
                                    ),
                                };
                                let _ = tx.send(res);
                            }
                        }
                        StreamKind::Event => {
                            if let Ok(env) = FrameCodec::decode_named::<EventEnvelope>(
                                &plaintext,
                                compressed,
                            ) {
                                let _ = event_tx.send(env);
                            }
                        }
                        StreamKind::Pty => {
                            if let Ok(pty_frame) =
                                FrameCodec::decode_named::<PtyControlFrame>(&plaintext, compressed)
                            {
                                let _ = pty_tx.send(pty_frame);
                            }
                        }
                        _ => {}
                    }
                }
                Event::IceConnectionStateChange(IceConnectionState::Disconnected) => {
                    return Ok(None);
                }
                _ => {}
            },
            Err(e) => return Err(TransportError::Protocol(format!("str0m client poll: {e}"))),
        }
    }
}
