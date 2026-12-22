//! Ultra-thin zero-knowledge `cc-relay` HTTP + Embedded `iroh-relay` + Binary WebSocket blind multiplexer (`S-05` §1).
//!
//! Responsibilities strictly capped by `D2-02` / `B-04`:
//! 1. Embedded `iroh-relay` DERP/relay endpoints (`/relay`, `/ping`) for WAN P2P hole-punching;
//! 2. Static PWA hosting with strict path-traversal rejection;
//! 3. Private token-gated Binary WebSocket blind `WireFrame` forwarding (`/ws/e2ee`,
//!    reading ONLY the 36-byte plaintext `RoutingHeader` and NEVER decrypting payloads);
//! 4. `redb` `8 MiB / 7d TTL` Sealed Offline Mailbox (`MailboxEnqueue` / `Revoke` / `Pull` / `AckBurn`)
//!    governed strictly by server wall-clock time;
//! 5. Content-free VAPID wakeup HTTP `POST` delivery with `15 s` per-task burst coalescing & DND windows.

use crate::mailbox::{
    MAX_SIGNED_CLOCK_SKEW_MS, MailboxRevokeOutcome, RedbSealedMailbox, RelayClock,
    default_relay_clock,
};
use crate::vapid::{DEFAULT_VAPID_SUBJECT, VapidWakeOutcome, VapidWakeupCoalescer};
use bytes::Bytes;
use cc_crypto::verify_relay_host_register;
use cc_protocol::{AppError, ErrorCode, RelayPacket, RoutingHeader, StreamKind};
use futures_util::{SinkExt, StreamExt};
use http::{HeaderMap, Method, StatusCode, header::ACCESS_CONTROL_ALLOW_ORIGIN};
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::{Service as _, service_fn};
use hyper_util::rt::TokioIo;
use iroh_relay::KeyCache;
use iroh_relay::http::{RELAY_PROBE_RELATIVE_PATH, RELAY_RELATIVE_PATH};
use iroh_relay::server::http_server::{BytesBody, Handlers, RelayService, RelayServiceWithNotify};
use iroh_relay::server::streams::MaybeTlsStream;
use iroh_relay::server::{AllowAll, Metrics};
use std::collections::{HashMap, VecDeque};
use std::convert::Infallible;
use std::net::SocketAddr;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, Notify, mpsc, oneshot};
use tokio_tungstenite::accept_hdr_async;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};

const EVENT_RING_CAPACITY: usize = 512;

#[derive(Clone)]
pub struct RelayConfig {
    pub bind_addr: String,
    pub db_path: PathBuf,
    pub pwa_dir: Option<PathBuf>,
    pub auth_token: Option<String>,
    pub vapid_private_key_b64: Option<String>,
    pub clock: Option<RelayClock>,
}

type FrameSender = mpsc::UnboundedSender<Vec<u8>>;
type ClientSubscriber = (u64, FrameSender);

#[derive(Default)]
struct RelayRoutingHub {
    hosts: HashMap<[u8; 16], FrameSender>,
    clients: HashMap<[u8; 16], Vec<ClientSubscriber>>,
    event_ring: HashMap<[u8; 16], VecDeque<(u64, Vec<u8>)>>,
    next_conn_id: u64,
}

#[derive(Clone)]
pub struct RelaySharedState {
    pub mailbox: RedbSealedMailbox,
    pub vapid: VapidWakeupCoalescer,
    iroh_relay: RelayService,
    http_client: reqwest::Client,
    hub: Arc<Mutex<RelayRoutingHub>>,
    pwa_dir: Option<PathBuf>,
    auth_token: Option<String>,
    blind_frames_forwarded: Arc<AtomicU64>,
    parsed_payload_bytes: Arc<AtomicU64>,
}

impl RelaySharedState {
    pub fn blind_frames_forwarded(&self) -> u64 {
        self.blind_frames_forwarded.load(Ordering::Relaxed)
    }

    /// Always `0`: `cc-relay` never decrypts or parses inner payload bytes (`B-04`).
    pub fn parsed_payload_bytes(&self) -> u64 {
        self.parsed_payload_bytes.load(Ordering::Relaxed)
    }
}

pub struct RunningRelayServer {
    addr: SocketAddr,
    state: RelaySharedState,
    shutdown_tx: Option<oneshot::Sender<()>>,
    join: tokio::task::JoinHandle<()>,
}

impl RunningRelayServer {
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn ws_url(&self) -> String {
        format!("ws://{}/ws/e2ee", self.addr)
    }

    pub fn http_base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn state(&self) -> &RelaySharedState {
        &self.state
    }

    pub async fn shutdown(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        let _ = self.join.await;
    }
}

pub async fn start_relay_server(config: RelayConfig) -> Result<RunningRelayServer, String> {
    let _ = (*iroh_relay::tls::default_provider())
        .clone()
        .install_default();

    let clock = config.clock.unwrap_or_else(default_relay_clock);
    let mailbox =
        RedbSealedMailbox::open_with_clock(&config.db_path, clock.clone()).map_err(|e| e.to_string())?;
    let vapid = match config.vapid_private_key_b64 {
        Some(key) if !key.trim().is_empty() => {
            VapidWakeupCoalescer::with_clock(key, DEFAULT_VAPID_SUBJECT, clock)
        }
        _ => VapidWakeupCoalescer::generate_ephemeral(DEFAULT_VAPID_SUBJECT, clock)
            .map_err(|e| e.to_string())?,
    };
    let iroh_relay = RelayService::new(
        Handlers::default(),
        HeaderMap::new(),
        None,
        KeyCache::new(256),
        Arc::new(AllowAll),
        Arc::new(Metrics::default()),
    );
    let http_client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| format!("build reqwest client: {e}"))?;

    let pwa_dir = match config.pwa_dir {
        Some(dir) => Some(
            std::fs::canonicalize(&dir)
                .map_err(|e| format!("canonicalize pwa_dir {}: {e}", dir.display()))?,
        ),
        None => None,
    };

    let listener = TcpListener::bind(&config.bind_addr)
        .await
        .map_err(|e| format!("bind {}: {e}", config.bind_addr))?;
    let addr = listener
        .local_addr()
        .map_err(|e| format!("local_addr: {e}"))?;

    let state = RelaySharedState {
        mailbox,
        vapid,
        iroh_relay,
        http_client,
        hub: Arc::new(Mutex::new(RelayRoutingHub::default())),
        pwa_dir,
        auth_token: config.auth_token,
        blind_frames_forwarded: Arc::new(AtomicU64::new(0)),
        parsed_payload_bytes: Arc::new(AtomicU64::new(0)),
    };

    let (shutdown_tx, mut shutdown_rx) = oneshot::channel();
    let loop_state = state.clone();
    let join = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut shutdown_rx => break,
                accepted = listener.accept() => {
                    match accepted {
                        Ok((stream, _peer)) => {
                            let conn_state = loop_state.clone();
                            tokio::spawn(async move {
                                let _ = handle_tcp_connection(stream, conn_state).await;
                            });
                        }
                        Err(_) => break,
                    }
                }
            }
        }
    });

    Ok(RunningRelayServer {
        addr,
        state,
        shutdown_tx: Some(shutdown_tx),
        join,
    })
}

fn peek_request_path(header_bytes: &[u8]) -> String {
    let preview = String::from_utf8_lossy(header_bytes);
    let first_line = preview.lines().next().unwrap_or("");
    let raw_target = first_line.split_whitespace().nth(1).unwrap_or("/");
    raw_target.split('?').next().unwrap_or("/").to_owned()
}

fn is_iroh_relay_path(path_only: &str) -> bool {
    let trimmed = path_only.trim_start_matches('/');
    trimmed == RELAY_RELATIVE_PATH || trimmed == RELAY_PROBE_RELATIVE_PATH
}

async fn handle_tcp_connection(mut stream: TcpStream, state: RelaySharedState) -> Result<(), String> {
    let mut peek_buf = [0u8; 1024];
    let n = stream
        .peek(&mut peek_buf)
        .await
        .map_err(|e| format!("peek: {e}"))?;
    if n == 0 {
        return Ok(());
    }
    let path_only = peek_request_path(&peek_buf[..n]);
    if is_iroh_relay_path(&path_only) {
        return handle_iroh_relay_http(stream, state.iroh_relay.clone()).await;
    }

    let header_preview = String::from_utf8_lossy(&peek_buf[..n]).to_ascii_lowercase();
    if header_preview.contains("upgrade: websocket") {
        handle_websocket_connection(stream, state).await
    } else {
        handle_http_request(&mut stream, &state).await
    }
}

async fn dispatch_iroh_relay(
    req: hyper::Request<Incoming>,
    service: RelayService,
) -> hyper::Response<BytesBody> {
    let fallback_err = || {
        let mut resp = hyper::Response::new(Box::new(Full::new(Bytes::from_static(
            b"iroh relay internal error",
        ))) as BytesBody);
        *resp.status_mut() = StatusCode::INTERNAL_SERVER_ERROR;
        resp
    };
    match (req.method(), req.uri().path().strip_prefix('/')) {
        (&Method::GET | &Method::HEAD, Some(RELAY_PROBE_RELATIVE_PATH)) => {
            hyper::Response::builder()
                .status(StatusCode::OK)
                .header(ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                .body(Box::new(Full::new(Bytes::new())) as BytesBody)
                .unwrap_or_else(|_| fallback_err())
        }
        (&Method::GET, Some(RELAY_RELATIVE_PATH)) => {
            RelayServiceWithNotify::with_timeout(
                service,
                Arc::new(Notify::new()),
                Duration::from_secs(30),
            )
            .call(req)
            .await
            .unwrap_or_else(|_| fallback_err())
        }
        _ => hyper::Response::builder()
            .status(StatusCode::NOT_FOUND)
            .body(Box::new(Full::new(Bytes::from_static(b"not found"))) as BytesBody)
            .unwrap_or_else(|_| fallback_err()),
    }
}

async fn handle_iroh_relay_http(
    stream: TcpStream,
    service: RelayService,
) -> Result<(), String> {
    let wrapped = MaybeTlsStream::Plain(stream);
    http1::Builder::new()
        .serve_connection(
            TokioIo::new(wrapped),
            service_fn(move |req: hyper::Request<Incoming>| {
                let svc = service.clone();
                async move { Ok::<_, Infallible>(dispatch_iroh_relay(req, svc).await) }
            }),
        )
        .with_upgrades()
        .await
        .map_err(|e| format!("iroh relay hyper serve: {e}"))
}

async fn handle_http_request(stream: &mut TcpStream, state: &RelaySharedState) -> Result<(), String> {
    let mut buf = vec![0u8; 4096];
    let n = stream
        .read(&mut buf)
        .await
        .map_err(|e| format!("http read: {e}"))?;
    if n == 0 {
        return Ok(());
    }
    let req_str = String::from_utf8_lossy(&buf[..n]);
    let first_line = req_str.lines().next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_target = parts.next().unwrap_or("/");
    let path_only = raw_target.split('?').next().unwrap_or("/");

    if method != "GET" && method != "HEAD" {
        return write_http_response(
            stream,
            "405 Method Not Allowed",
            "text/plain; charset=utf-8",
            b"method not allowed",
            false,
        )
        .await;
    }

    if path_only == "/healthz" {
        let body = br#"{"status":"ok","protocolMajor":2,"irohRelayEmbedded":true}"#;
        return write_http_response(
            stream,
            "200 OK",
            "application/json",
            body,
            method == "HEAD",
        )
        .await;
    }

    let Some(root) = state.pwa_dir.as_ref() else {
        return write_http_response(
            stream,
            "404 Not Found",
            "text/plain; charset=utf-8",
            b"not found",
            method == "HEAD",
        )
        .await;
    };

    if path_only.contains('\0')
        || path_only.contains('\\')
        || path_only.contains("..")
        || path_only.contains("%2e")
        || path_only.contains("%2E")
    {
        return write_http_response(
            stream,
            "403 Forbidden",
            "text/plain; charset=utf-8",
            b"forbidden",
            method == "HEAD",
        )
        .await;
    }

    let rel = if path_only == "/" {
        "index.html"
    } else {
        path_only.trim_start_matches('/')
    };
    let candidate = Path::new(rel);
    if candidate.components().any(|c| {
        matches!(
            c,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    }) {
        return write_http_response(
            stream,
            "403 Forbidden",
            "text/plain; charset=utf-8",
            b"forbidden",
            method == "HEAD",
        )
        .await;
    }

    let joined = root.join(candidate);
    let canonical = match std::fs::canonicalize(&joined) {
        Ok(p) => p,
        Err(_) => {
            return write_http_response(
                stream,
                "404 Not Found",
                "text/plain; charset=utf-8",
                b"not found",
                method == "HEAD",
            )
            .await;
        }
    };
    if !canonical.starts_with(root) || !canonical.is_file() {
        return write_http_response(
            stream,
            "403 Forbidden",
            "text/plain; charset=utf-8",
            b"forbidden",
            method == "HEAD",
        )
        .await;
    }

    let bytes = std::fs::read(&canonical).map_err(|e| format!("read static file: {e}"))?;
    let mime = content_type_for(&canonical);
    write_http_response(stream, "200 OK", mime, &bytes, method == "HEAD").await
}

async fn write_http_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
    head_only: bool,
) -> Result<(), String> {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream
        .write_all(header.as_bytes())
        .await
        .map_err(|e| format!("http write header: {e}"))?;
    if !head_only {
        stream
            .write_all(body)
            .await
            .map_err(|e| format!("http write body: {e}"))?;
    }
    let _ = stream.shutdown().await;
    Ok(())
}

fn content_type_for(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") | Some("mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("json") | Some("webmanifest") => "application/json; charset=utf-8",
        Some("png") => "image/png",
        Some("svg") => "image/svg+xml",
        _ => "application/octet-stream",
    }
}

async fn handle_websocket_connection(
    stream: TcpStream,
    state: RelaySharedState,
) -> Result<(), String> {
    let required_token = state.auth_token.clone();
    let ws = accept_hdr_async(stream, move |req: &Request, resp: Response| {
        let uri_path = req.uri().path();
        if uri_path != "/ws/e2ee" {
            let mut err = ErrorResponse::new(Some("not found".into()));
            *err.status_mut() = tokio_tungstenite::tungstenite::http::StatusCode::NOT_FOUND;
            return Err(err);
        }
        if let Some(expected) = required_token.as_deref() {
            let supplied = req
                .headers()
                .get("x-cc-relay-token")
                .and_then(|v| v.to_str().ok());
            if supplied != Some(expected) {
                let mut err = ErrorResponse::new(Some("unauthorized relay token".into()));
                *err.status_mut() = tokio_tungstenite::tungstenite::http::StatusCode::UNAUTHORIZED;
                return Err(err);
            }
        }
        Ok(resp)
    })
    .await
    .map_err(|e| format!("ws handshake: {e}"))?;

    let (mut ws_sink, mut ws_stream) = ws.split();
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Vec<u8>>();

    let writer_task = tokio::spawn(async move {
        while let Some(payload) = out_rx.recv().await {
            if ws_sink.send(Message::Binary(payload.into())).await.is_err() {
                break;
            }
        }
    });

    let mut registered_host: Option<[u8; 16]> = None;
    let mut subscribed_client: Option<([u8; 16], u64)> = None;

    while let Some(msg_res) = ws_stream.next().await {
        let msg = match msg_res {
            Ok(m) => m,
            Err(_) => break,
        };
        let bytes = match msg {
            Message::Binary(b) => b,
            Message::Close(_) => break,
            Message::Ping(_) | Message::Pong(_) | Message::Text(_) | Message::Frame(_) => continue,
        };

        let packet: RelayPacket = match rmp_serde::from_slice(&bytes) {
            Ok(p) => p,
            Err(_) => continue,
        };

        match packet {
            RelayPacket::RegisterHost {
                target_key_prefix,
                host_ed25519_pub_hex,
                ts_ms,
                sig_hex,
                authorized_client_pubkeys,
                dnd_window_utc,
            } => {
                let server_now_ms = state.mailbox.server_now_ms();
                let skew_ok = ts_ms.saturating_sub(server_now_ms).abs() <= MAX_SIGNED_CLOCK_SKEW_MS;
                let ack = if !skew_ok {
                    RelayPacket::RegisterHostAck {
                        ok: false,
                        error: Some(AppError::from_code(
                            ErrorCode::FrameIntegrityFailed,
                            None,
                            None,
                        )),
                    }
                } else {
                    match verify_relay_host_register(
                        &host_ed25519_pub_hex,
                        &target_key_prefix,
                        ts_ms,
                        &sig_hex,
                    ) {
                        Ok(()) => {
                            let allow_res = if let Some(pks) = authorized_client_pubkeys {
                                state.mailbox.set_authorized_clients(target_key_prefix, pks)
                            } else {
                                Ok(())
                            };
                            let dnd_res = if dnd_window_utc.is_some() {
                                state.vapid.set_host_dnd_window(target_key_prefix, dnd_window_utc)
                            } else {
                                Ok(())
                            };
                            match (allow_res, dnd_res) {
                                (Ok(()), Ok(())) => {
                                    let mut hub = state.hub.lock().await;
                                    hub.hosts.insert(target_key_prefix, out_tx.clone());
                                    registered_host = Some(target_key_prefix);
                                    RelayPacket::RegisterHostAck {
                                        ok: true,
                                        error: None,
                                    }
                                }
                                (Err(e), _) => RelayPacket::RegisterHostAck {
                                    ok: false,
                                    error: Some(e.to_app_error(None)),
                                },
                                (_, Err(_)) => RelayPacket::RegisterHostAck {
                                    ok: false,
                                    error: Some(AppError::from_code(
                                        ErrorCode::FrameIntegrityFailed,
                                        None,
                                        None,
                                    )),
                                },
                            }
                        }
                        Err(e) => RelayPacket::RegisterHostAck {
                            ok: false,
                            error: Some(e.to_app_error(None)),
                        },
                    }
                };
                send_packet(&out_tx, &ack);
            }
            RelayPacket::SubscribeClient {
                target_key_prefix,
                since_seq,
            } => {
                let (host_online, replay_frames) = {
                    let mut hub = state.hub.lock().await;
                    hub.next_conn_id = hub.next_conn_id.saturating_add(1);
                    let conn_id = hub.next_conn_id;
                    hub.clients
                        .entry(target_key_prefix)
                        .or_default()
                        .push((conn_id, out_tx.clone()));
                    subscribed_client = Some((target_key_prefix, conn_id));
                    let online = hub.hosts.contains_key(&target_key_prefix);
                    let replays: Vec<Vec<u8>> = hub
                        .event_ring
                        .get(&target_key_prefix)
                        .map(|ring| {
                            ring.iter()
                                .filter(|(seq, _)| *seq > since_seq)
                                .map(|(_, raw)| raw.clone())
                                .collect()
                        })
                        .unwrap_or_default();
                    (online, replays)
                };
                let ack = RelayPacket::SubscribeClientAck {
                    target_key_prefix,
                    host_online,
                    replayed_frames: replay_frames.len() as u32,
                };
                send_packet(&out_tx, &ack);
                for raw_wire_frame in replay_frames {
                    state.blind_frames_forwarded.fetch_add(1, Ordering::Relaxed);
                    send_packet(&out_tx, &RelayPacket::BlindWireFrame { raw_wire_frame });
                }
            }
            RelayPacket::BlindWireFrame { raw_wire_frame } => {
                // Zero-knowledge blind forward: inspect ONLY 36-byte plaintext routing header!
                let Ok(header) = RoutingHeader::from_bytes(&raw_wire_frame) else {
                    continue;
                };
                let prefix = header.target_key_prefix;
                let encoded_pkt = match rmp_serde::to_vec_named(&RelayPacket::BlindWireFrame {
                    raw_wire_frame: raw_wire_frame.clone(),
                }) {
                    Ok(b) => b,
                    Err(_) => continue,
                };
                let mut hub = state.hub.lock().await;
                if registered_host == Some(prefix) {
                    // Host -> Clients broadcast + bounded opaque event ring for since_seq catch-up
                    if header.stream_kind == StreamKind::Event {
                        let ring = hub.event_ring.entry(prefix).or_default();
                        if ring.len() >= EVENT_RING_CAPACITY {
                            ring.pop_front();
                        }
                        ring.push_back((header.seq_or_req_id, raw_wire_frame));
                    }
                    if let Some(subs) = hub.clients.get_mut(&prefix) {
                        subs.retain(|(_, tx)| tx.send(encoded_pkt.clone()).is_ok());
                        state.blind_frames_forwarded.fetch_add(1, Ordering::Relaxed);
                    }
                } else if let Some(host_tx) = hub.hosts.get(&prefix) {
                    // Client -> Host blind forward
                    if host_tx.send(encoded_pkt).is_ok() {
                        state.blind_frames_forwarded.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
            RelayPacket::MailboxEnqueue {
                target_key_prefix,
                cmd_id,
                sender_pubkey_hex,
                raw_sealed_frame,
                now_ms,
                sig_hex,
            } => {
                let mailbox = state.mailbox.clone();
                let res = tokio::task::spawn_blocking(move || {
                    mailbox.enqueue(
                        target_key_prefix,
                        cmd_id,
                        &sender_pubkey_hex,
                        raw_sealed_frame,
                        now_ms,
                        &sig_hex,
                    )
                })
                .await
                .map_err(|e| format!("join mailbox enqueue: {e}"))?;
                let ack = match res {
                    Ok(out) => RelayPacket::MailboxEnqueueAck {
                        cmd_id,
                        ok: true,
                        error: None,
                        queued_count: out.queued_count,
                        used_bytes: out.used_bytes,
                    },
                    Err(e) => RelayPacket::MailboxEnqueueAck {
                        cmd_id,
                        ok: false,
                        error: Some(e.to_app_error(None)),
                        queued_count: 0,
                        used_bytes: 0,
                    },
                };
                send_packet(&out_tx, &ack);
            }
            RelayPacket::MailboxRevoke {
                target_key_prefix,
                cmd_id,
                sender_pubkey_hex,
                now_ms,
                sig_hex,
            } => {
                let mailbox = state.mailbox.clone();
                let res = tokio::task::spawn_blocking(move || {
                    mailbox.revoke(
                        target_key_prefix,
                        cmd_id,
                        &sender_pubkey_hex,
                        now_ms,
                        &sig_hex,
                    )
                })
                .await
                .map_err(|e| format!("join mailbox revoke: {e}"))?;
                let ack = match res {
                    Ok(MailboxRevokeOutcome::Removed { remaining_bytes, .. }) => {
                        RelayPacket::MailboxRevokeAck {
                            cmd_id,
                            removed: true,
                            already_consumed: false,
                            remaining_bytes,
                            error: None,
                        }
                    }
                    Ok(MailboxRevokeOutcome::AlreadyConsumed { remaining_bytes }) => {
                        RelayPacket::MailboxRevokeAck {
                            cmd_id,
                            removed: false,
                            already_consumed: true,
                            remaining_bytes,
                            error: Some(AppError::from_code(
                                ErrorCode::OfflineCmdAlreadyConsumed,
                                None,
                                None,
                            )),
                        }
                    }
                    Err(e) => RelayPacket::MailboxRevokeAck {
                        cmd_id,
                        removed: false,
                        already_consumed: false,
                        remaining_bytes: 0,
                        error: Some(e.to_app_error(None)),
                    },
                };
                send_packet(&out_tx, &ack);
            }
            RelayPacket::MailboxPull {
                target_key_prefix,
                host_ed25519_pub_hex,
                now_ms,
                sig_hex,
            } => {
                let mailbox = state.mailbox.clone();
                let res = tokio::task::spawn_blocking(move || {
                    mailbox.pull_pending(target_key_prefix, &host_ed25519_pub_hex, now_ms, &sig_hex)
                })
                .await
                .map_err(|e| format!("join mailbox pull: {e}"))?;
                let resp = match res {
                    Ok(items) => RelayPacket::MailboxPullResp { items, error: None },
                    Err(e) => RelayPacket::MailboxPullResp {
                        items: Vec::new(),
                        error: Some(e.to_app_error(None)),
                    },
                };
                send_packet(&out_tx, &resp);
            }
            RelayPacket::MailboxAckBurn {
                target_key_prefix,
                host_ed25519_pub_hex,
                cmd_ids,
                sig_hex,
            } => {
                let mailbox = state.mailbox.clone();
                let res = tokio::task::spawn_blocking(move || {
                    mailbox.ack_and_burn(
                        target_key_prefix,
                        &host_ed25519_pub_hex,
                        &cmd_ids,
                        &sig_hex,
                    )
                })
                .await
                .map_err(|e| format!("join mailbox ack: {e}"))?;
                let resp = match res {
                    Ok(burned_count) => RelayPacket::MailboxAckBurnResp {
                        burned_count,
                        error: None,
                    },
                    Err(e) => RelayPacket::MailboxAckBurnResp {
                        burned_count: 0,
                        error: Some(e.to_app_error(None)),
                    },
                };
                send_packet(&out_tx, &resp);
            }
            RelayPacket::VapidWakeTrigger {
                target_key_prefix,
                task_tag,
                subscription_endpoint,
                subscription_p256dh,
                subscription_auth,
                now_ms: _,
                dnd_active,
            } => {
                let resp = match state.vapid.trigger_wakeup(
                    target_key_prefix,
                    &task_tag,
                    &subscription_endpoint,
                    &subscription_p256dh,
                    &subscription_auth,
                    dnd_active,
                ) {
                    Ok(VapidWakeOutcome::Dispatched(built)) => {
                        let ct_len = built.ciphertext.len() as u32;
                        let post_res = state
                            .http_client
                            .post(&built.endpoint)
                            .header("Authorization", &built.vapid_auth_header)
                            .header("Content-Encoding", built.content_encoding)
                            .header("Content-Type", "application/octet-stream")
                            .header("TTL", "60")
                            .header("Urgency", "high")
                            .body(built.ciphertext)
                            .send()
                            .await;
                        match post_res {
                            Ok(http_resp) => {
                                let code = http_resp.status().as_u16();
                                RelayPacket::VapidWakeResp {
                                    dispatched: http_resp.status().is_success(),
                                    coalesced: false,
                                    suppressed_dnd: false,
                                    ciphertext_len: ct_len,
                                    http_status: Some(code),
                                }
                            }
                            Err(_) => RelayPacket::VapidWakeResp {
                                dispatched: false,
                                coalesced: false,
                                suppressed_dnd: false,
                                ciphertext_len: ct_len,
                                http_status: None,
                            },
                        }
                    }
                    Ok(VapidWakeOutcome::Coalesced { .. }) => RelayPacket::VapidWakeResp {
                        dispatched: false,
                        coalesced: true,
                        suppressed_dnd: false,
                        ciphertext_len: 0,
                        http_status: None,
                    },
                    Ok(VapidWakeOutcome::SuppressedDnd) => RelayPacket::VapidWakeResp {
                        dispatched: false,
                        coalesced: false,
                        suppressed_dnd: true,
                        ciphertext_len: 0,
                        http_status: None,
                    },
                    Err(_) => RelayPacket::VapidWakeResp {
                        dispatched: false,
                        coalesced: false,
                        suppressed_dnd: false,
                        ciphertext_len: 0,
                        http_status: None,
                    },
                };
                send_packet(&out_tx, &resp);
            }
            _ => {}
        }
    }

    // Cleanup hub registration when socket closes
    let mut hub = state.hub.lock().await;
    if let Some(prefix) = registered_host {
        hub.hosts.remove(&prefix);
    }
    if let Some((prefix, conn_id)) = subscribed_client
        && let Some(subs) = hub.clients.get_mut(&prefix)
    {
        subs.retain(|(id, _)| *id != conn_id);
    }
    drop(hub);
    drop(out_tx);
    let _ = writer_task.await;
    Ok(())
}

fn send_packet(tx: &mpsc::UnboundedSender<Vec<u8>>, packet: &RelayPacket) {
    if let Ok(bytes) = rmp_serde::to_vec_named(packet) {
        let _ = tx.send(bytes);
    }
}
