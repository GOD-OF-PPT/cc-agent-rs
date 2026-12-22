//! Tier-1 LAN QUIC & Tier-2 `iroh 1.7.0` P2P QUIC transport (`tls-ring`, `< 2 s` UDP fallback).

use crate::error::TransportError;
use crate::ipc::{
    HostEndpointState, client_handshake_stream, drain_initial_stream_backlog,
    map_app_error_to_transport, pump_live_stream_events, read_packet, serve_host_stream,
    write_packet,
};
use crate::types::{
    CommandAck, IROH_ALPN, RouteState, TransportHandshakeWelcome, TransportRpcReply,
};
use cc_crypto::DeviceIdentity;
use cc_protocol::{
    ClientCommandEnvelope, ConnectionPhase, EventEnvelope, FrameCodec, RouteTier, StreamKind,
    WireFrame,
};
use iroh::endpoint::presets;
use iroh::{Endpoint, EndpointAddr, TransportAddr};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::{mpsc, oneshot, watch};

/// Default bounded UDP probe timeout (`1,200 ms < 2,000 ms`, `S-05` §4.2 & `SR-02`).
pub const DEFAULT_QUIC_PROBE_TIMEOUT: Duration = Duration::from_millis(1_200);

/// Adapts an `iroh` bidirectional `(SendStream, RecvStream)` pair into `AsyncRead + AsyncWrite`.
struct IrohBiIo {
    send: iroh::endpoint::SendStream,
    recv: iroh::endpoint::RecvStream,
}

impl AsyncRead for IrohBiIo {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.recv).poll_read(cx, buf)
    }
}

impl AsyncWrite for IrohBiIo {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.send)
            .poll_write(cx, buf)
            .map_err(std::io::Error::other)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.send).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.send).poll_shutdown(cx)
    }
}

/// Host-side `iroh 1.7.0` QUIC listener (`presets::Minimal`, zero external discovery hang).
pub struct IrohQuicServer {
    endpoint: Endpoint,
    addr: EndpointAddr,
    shutdown_tx: Option<oneshot::Sender<()>>,
    join: tokio::task::JoinHandle<()>,
}

impl IrohQuicServer {
    pub async fn bind(state: Arc<HostEndpointState>) -> Result<Self, TransportError> {
        let endpoint = Endpoint::builder(presets::Minimal)
            .alpns(vec![IROH_ALPN.to_vec()])
            .bind()
            .await
            .map_err(|e| TransportError::Io(format!("iroh bind: {e}")))?;

        let local_addrs: Vec<TransportAddr> = endpoint
            .bound_sockets()
            .into_iter()
            .map(|sa| {
                let ip = match sa.ip() {
                    IpAddr::V4(v4) if v4.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
                    IpAddr::V6(v6) if v6.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
                    other => other,
                };
                TransportAddr::Ip(SocketAddr::new(ip, sa.port()))
            })
            .collect();
        let addr = EndpointAddr::from_parts(endpoint.id(), local_addrs);

        let (shutdown_tx, mut shutdown_rx) = oneshot::channel();
        let ep_accept = endpoint.clone();
        let join = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut shutdown_rx => break,
                    incoming = ep_accept.accept() => {
                        let Some(inc) = incoming else { break };
                        let st = state.clone();
                        tokio::spawn(async move {
                            if let Ok(conn) = inc.await {
                                while let Ok((send, recv)) = conn.accept_bi().await {
                                    let st_bi = st.clone();
                                    tokio::spawn(async move {
                                        let io = IrohBiIo { send, recv };
                                        let _ = serve_host_stream(io, st_bi).await;
                                    });
                                }
                            }
                        });
                    }
                }
            }
        });

        Ok(Self {
            endpoint,
            addr,
            shutdown_tx: Some(shutdown_tx),
            join,
        })
    }

    pub fn endpoint_addr(&self) -> EndpointAddr {
        self.addr.clone()
    }

    pub async fn shutdown(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        self.endpoint.close().await;
        let _ = self.join.await;
    }
}

/// Probes an `iroh 1.7.0` QUIC endpoint under a strict timeout (`< 2 s` for UDP firewall fallback).
pub async fn probe_iroh_quic(
    target: EndpointAddr,
    client_identity: &DeviceIdentity,
    host_x25519_pub: &[u8; 32],
    client_major: u8,
    client_minor: u8,
    timeout: Duration,
) -> Result<(TransportHandshakeWelcome, u32), TransportError> {
    let fut = async {
        let ep = Endpoint::builder(presets::Minimal)
            .bind()
            .await
            .map_err(|e| TransportError::Io(format!("iroh client bind: {e}")))?;
        let conn = ep
            .connect(target, IROH_ALPN)
            .await
            .map_err(|e| TransportError::Io(format!("iroh connect: {e}")))?;
        let (send, recv) = conn
            .open_bi()
            .await
            .map_err(|e| TransportError::Io(format!("iroh open_bi: {e}")))?;
        let mut io = IrohBiIo { send, recv };
        let res = client_handshake_stream(
            &mut io,
            client_identity,
            host_x25519_pub,
            client_major,
            client_minor,
            u64::MAX,
        )
        .await;
        conn.close(0u32.into(), b"probe");
        ep.close().await;
        res.map(|(w, _, rtt)| (w, rtt))
    };

    tokio::time::timeout(timeout, fut)
        .await
        .map_err(|_| TransportError::Timeout(format!("iroh QUIC probe timed out after {timeout:?}")))?
}

/// Dispatches an E2EE command over `iroh` QUIC under bounded timeout.
#[allow(clippy::too_many_arguments)]
pub async fn send_command_iroh_quic(
    target: EndpointAddr,
    client_identity: &DeviceIdentity,
    host_x25519_pub: &[u8; 32],
    target_key_prefix: [u8; 16],
    env: &ClientCommandEnvelope,
    client_major: u8,
    client_minor: u8,
    timeout: Duration,
) -> Result<(CommandAck, Vec<EventEnvelope>, u32), TransportError> {
    let fut = async {
        let ep = Endpoint::builder(presets::Minimal)
            .bind()
            .await
            .map_err(|e| TransportError::Io(format!("iroh client bind: {e}")))?;
        let conn = ep
            .connect(target, IROH_ALPN)
            .await
            .map_err(|e| TransportError::Io(format!("iroh connect: {e}")))?;
        let (send, recv) = conn
            .open_bi()
            .await
            .map_err(|e| TransportError::Io(format!("iroh open_bi: {e}")))?;
        let mut io = IrohBiIo { send, recv };
        let (_welcome, mut cipher, _hs_rtt) = client_handshake_stream(
            &mut io,
            client_identity,
            host_x25519_pub,
            client_major,
            client_minor,
            u64::MAX,
        )
        .await?;

        let t0 = Instant::now();
        let (payload, compressed) = FrameCodec::encode_named(env)?;
        let wf = cipher.seal_frame(StreamKind::Rpc, target_key_prefix, 1, &payload, compressed)?;
        write_packet(&mut io, &wf.encode_wire()?).await?;

        let mut emitted = Vec::new();
        let res = loop {
            let raw = read_packet(&mut io, 5 * 1024 * 1024).await?;
            let resp_wf = WireFrame::decode_wire(&raw)?;
            let pt = cipher.open_frame(&resp_wf)?;
            if resp_wf.header.stream_kind == StreamKind::Event {
                let ev: EventEnvelope =
                    FrameCodec::decode_named(&pt, resp_wf.header.is_compressed())?;
                emitted.push(ev);
                continue;
            }
            let reply: TransportRpcReply =
                FrameCodec::decode_named(&pt, resp_wf.header.is_compressed())?;
            let rtt_us = (t0.elapsed().as_micros().max(1)).min(u32::MAX as u128) as u32;
            break match reply {
                TransportRpcReply::Ack(ack) => Ok((ack, emitted, rtt_us)),
                TransportRpcReply::Err(app_err) => Err(map_app_error_to_transport(app_err)),
            };
        };
        conn.close(0u32.into(), b"done");
        ep.close().await;
        res
    };

    tokio::time::timeout(timeout, fut)
        .await
        .map_err(|_| TransportError::Timeout(format!("iroh QUIC command timed out after {timeout:?}")))?
}

/// Opens a continuous `iroh` QUIC event stream starting strictly after `since_seq`.
#[allow(clippy::too_many_arguments)]
pub async fn stream_events_iroh_quic(
    target: EndpointAddr,
    tier: RouteTier,
    client_identity: &DeviceIdentity,
    host_x25519_pub: &[u8; 32],
    since_seq: u64,
    client_major: u8,
    client_minor: u8,
    timeout: Duration,
    tx: mpsc::UnboundedSender<EventEnvelope>,
    route_tx: Arc<watch::Sender<RouteState>>,
) -> Result<(u64, tokio::task::JoinHandle<u64>), TransportError> {
    let connect_and_sync = async {
        let ep = Endpoint::builder(presets::Minimal)
            .bind()
            .await
            .map_err(|e| TransportError::Io(format!("iroh client bind: {e}")))?;
        let conn = ep
            .connect(target, IROH_ALPN)
            .await
            .map_err(|e| TransportError::Io(format!("iroh connect: {e}")))?;
        let (send, recv) = conn
            .open_bi()
            .await
            .map_err(|e| TransportError::Io(format!("iroh open_bi: {e}")))?;
        let mut io = IrohBiIo { send, recv };
        let (welcome, mut cipher, rtt_us) = client_handshake_stream(
            &mut io,
            client_identity,
            host_x25519_pub,
            client_major,
            client_minor,
            since_seq,
        )
        .await?;
        let max_seq = drain_initial_stream_backlog(&mut io, &mut cipher, &tx, since_seq).await?;
        Ok::<_, TransportError>((ep, conn, io, welcome, cipher, rtt_us, max_seq))
    };

    let (ep, conn, io, welcome, cipher, rtt_us, max_seq) =
        tokio::time::timeout(timeout, connect_and_sync)
            .await
            .map_err(|_| {
                TransportError::Timeout(format!("iroh QUIC stream timed out after {timeout:?}"))
            })??;

    route_tx.send_modify(|s| {
        s.phase = ConnectionPhase::Ready;
        s.route_tier = tier;
        s.rtt_us = Some(rtt_us);
        s.capabilities = welcome.capabilities;
        s.last_event_seq = s.last_event_seq.max(max_seq);
        s.status_error = None;
    });

    let handle = tokio::spawn(async move {
        let final_seq = pump_live_stream_events(io, cipher, tx, route_tx, max_seq).await;
        conn.close(0u32.into(), b"closed");
        ep.close().await;
        final_seq
    });
    Ok((max_seq, handle))
}
