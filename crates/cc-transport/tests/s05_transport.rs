use cc_crypto::{DeviceIdentity, derive_session_key};
use cc_protocol::{
    ClientCommand, ClientCommandEnvelope, ConnectionPhase, DomainEvent, ErrorCode, EventEnvelope,
    HostCapabilities, RelayPacket, RouteTier, RoutingHeader, StreamKind, WIRE_PROTOCOL_MAJOR,
    WIRE_PROTOCOL_MINOR,
};
use cc_transport::{
    CommandAck, FourTierConfig, FourTierTransportRouter, HostEndpointState, HostTransport,
    InMemoryTransport, IrohQuicServer, RelayWssHostServer, Tier0IpcServer, TransportError,
    host_register_and_publish_events_via_relay,
};
use futures_util::{SinkExt, StreamExt};
use iroh::{EndpointAddr, SecretKey, TransportAddr};
use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tokio::sync::{Mutex, mpsc, oneshot};
use tokio_tungstenite::{accept_async, tungstenite::Message};
use uuid::Uuid;

fn make_caps(major: u8, minor: u8) -> HostCapabilities {
    HostCapabilities {
        protocol_major: major,
        protocol_minor: minor,
        supports_turn_rollback: true,
        supports_remote_clone: true,
        supports_rmcp_team: true,
        supports_str0m_lan: false,
    }
}

fn make_event(host_id: &str, seq: u64) -> EventEnvelope {
    EventEnvelope {
        host_id: host_id.to_owned(),
        event_seq: seq,
        project_id: Some("proj-1".into()),
        task_id: Some("task-1".into()),
        session_id: Some("sess-1".into()),
        ts_ms: 1_760_000_000_000 + seq as i64,
        causality_cmd_id: None,
        event: DomainEvent::MessageDelta {
            text: format!("stream chunk #{seq}"),
        },
    }
}

type FrameSender = mpsc::UnboundedSender<Vec<u8>>;
type SequencedFrameRing = VecDeque<(u64, Vec<u8>)>;

#[derive(Default)]
struct LoopbackRelayHub {
    hosts: HashMap<[u8; 16], FrameSender>,
    clients: HashMap<[u8; 16], Vec<(u64, FrameSender)>>,
    rings: HashMap<[u8; 16], SequencedFrameRing>,
    next_id: u64,
}

/// Minimal loopback blind Relay test harness speaking `RelayPacket` (keeps `cc-transport` DAG independent of `bins/cc-relay`).
struct LoopbackBlindRelay {
    ws_url: String,
    shutdown_tx: Option<oneshot::Sender<()>>,
    join: tokio::task::JoinHandle<()>,
}

impl LoopbackBlindRelay {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let (shutdown_tx, mut shutdown_rx) = oneshot::channel();
        let hub = Arc::new(Mutex::new(LoopbackRelayHub::default()));

        let join = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut shutdown_rx => break,
                    accepted = listener.accept() => {
                        let Ok((stream, _)) = accepted else { break };
                        let hub_c = hub.clone();
                        tokio::spawn(async move {
                            let Ok(ws) = accept_async(stream).await else { return };
                            let (mut ws_sink, mut ws_stream) = ws.split();
                            let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Vec<u8>>();
                            let writer = tokio::spawn(async move {
                                while let Some(buf) = out_rx.recv().await {
                                    if ws_sink.send(Message::Binary(buf.into())).await.is_err() {
                                        break;
                                    }
                                }
                            });
                            let mut reg_host: Option<[u8; 16]> = None;
                            let mut sub_client: Option<([u8; 16], u64)> = None;

                            while let Some(Ok(Message::Binary(bytes))) = ws_stream.next().await {
                                let Ok(pkt) = rmp_serde::from_slice::<RelayPacket>(&bytes) else { continue };
                                match pkt {
                                    RelayPacket::RegisterHost { target_key_prefix, .. } => {
                                        hub_c.lock().await.hosts.insert(target_key_prefix, out_tx.clone());
                                        reg_host = Some(target_key_prefix);
                                        let ack = RelayPacket::RegisterHostAck { ok: true, error: None };
                                        let _ = out_tx.send(rmp_serde::to_vec_named(&ack).unwrap());
                                    }
                                    RelayPacket::BlindWireFrame { raw_wire_frame } => {
                                        let Ok(hdr) = RoutingHeader::from_bytes(&raw_wire_frame) else { continue };
                                        let prefix = hdr.target_key_prefix;
                                        let encoded = rmp_serde::to_vec_named(&RelayPacket::BlindWireFrame {
                                            raw_wire_frame: raw_wire_frame.clone(),
                                        }).unwrap();
                                        let mut guard = hub_c.lock().await;
                                        if reg_host == Some(prefix) {
                                            if hdr.stream_kind == StreamKind::Event {
                                                guard
                                                    .rings
                                                    .entry(prefix)
                                                    .or_default()
                                                    .push_back((hdr.seq_or_req_id, raw_wire_frame));
                                            }
                                            if let Some(subs) = guard.clients.get_mut(&prefix) {
                                                subs.retain(|(_, tx)| tx.send(encoded.clone()).is_ok());
                                            }
                                        } else if let Some(host_tx) = guard.hosts.get(&prefix) {
                                            let _ = host_tx.send(encoded);
                                        }
                                    }
                                    RelayPacket::SubscribeClient { target_key_prefix, since_seq } => {
                                        let (online, items) = {
                                            let mut guard = hub_c.lock().await;
                                            guard.next_id += 1;
                                            let cid = guard.next_id;
                                            guard.clients.entry(target_key_prefix).or_default().push((cid, out_tx.clone()));
                                            sub_client = Some((target_key_prefix, cid));
                                            let online = guard.hosts.contains_key(&target_key_prefix);
                                            let items: Vec<Vec<u8>> = guard
                                                .rings
                                                .get(&target_key_prefix)
                                                .map(|q| {
                                                    q.iter()
                                                        .filter(|(seq, _)| *seq > since_seq)
                                                        .map(|(_, f)| f.clone())
                                                        .collect()
                                                })
                                                .unwrap_or_default();
                                            (online, items)
                                        };
                                        let ack = RelayPacket::SubscribeClientAck {
                                            target_key_prefix,
                                            host_online: online,
                                            replayed_frames: items.len() as u32,
                                        };
                                        let _ = out_tx.send(rmp_serde::to_vec_named(&ack).unwrap());
                                        for raw_wire_frame in items {
                                            let frame_pkt = RelayPacket::BlindWireFrame { raw_wire_frame };
                                            let _ = out_tx.send(rmp_serde::to_vec_named(&frame_pkt).unwrap());
                                        }
                                    }
                                    _ => {}
                                }
                            }

                            let mut guard = hub_c.lock().await;
                            if let Some(p) = reg_host {
                                guard.hosts.remove(&p);
                            }
                            if let Some((p, cid)) = sub_client
                                && let Some(subs) = guard.clients.get_mut(&p)
                            {
                                subs.retain(|(id, _)| *id != cid);
                            }
                            drop(guard);
                            drop(out_tx);
                            let _ = writer.await;
                        });
                    }
                }
            }
        });

        Self {
            ws_url: format!("ws://{addr}/ws/e2ee"),
            shutdown_tx: Some(shutdown_tx),
            join,
        }
    }

    async fn shutdown(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        let _ = self.join.await;
    }
}

#[tokio::test]
async fn tier0_ipc_and_tier1_iroh_operate_uninterrupted_even_when_vps_stops_or_hangs() {
    let host_id = DeviceIdentity::from_seeds([0x10; 32], [0x11; 32]);
    let client_id = DeviceIdentity::from_seeds([0x20; 32], [0x21; 32]);
    let next_cmd_seq = Arc::new(AtomicU64::new(42));
    let seq_for_handler = next_cmd_seq.clone();
    let host_state = Arc::new(HostEndpointState::new(
        "host-mac-01",
        "MacBook-Pro-M4",
        host_id.clone(),
        make_caps(WIRE_PROTOCOL_MAJOR, WIRE_PROTOCOL_MINOR),
        Arc::new(move |env| {
            let seq = seq_for_handler.fetch_add(1, Ordering::SeqCst);
            let ev = make_event(&env.host_id, seq);
            Ok((
                CommandAck {
                    client_cmd_id: env.client_cmd_id,
                    queued_offline: false,
                    result_seq: Some(seq),
                    already_consumed: false,
                },
                vec![ev],
            ))
        }),
    ));
    host_state.push_event(make_event("host-mac-01", 1)).await;

    let sock_path = std::env::temp_dir().join(format!("cc-s05-ipc-{}.sock", Uuid::now_v7()));
    let ipc_server = Tier0IpcServer::bind(&sock_path, host_state.clone())
        .await
        .expect("bind ipc");
    let quic_server = IrohQuicServer::bind(host_state.clone())
        .await
        .expect("bind iroh");
    let relay = LoopbackBlindRelay::start().await;

    let mut cfg = FourTierConfig::new(
        "host-mac-01",
        "MacBook-Pro-M4",
        client_id.clone(),
        host_id.x25519_pubkey_bytes(),
        host_id.target_key_prefix(),
    );
    cfg.ipc_socket_path = Some(sock_path.clone());
    cfg.lan_quic_addr = Some(quic_server.endpoint_addr());
    cfg.relay_ws_url = Some(relay.ws_url.clone());

    let router = FourTierTransportRouter::new(cfg);
    let state = router.reconnect_now().await.expect("probe tier0");
    assert_eq!(state.route_tier, RouteTier::Tier0Ipc);
    assert_eq!(state.phase, ConnectionPhase::Ready);
    assert!(state.relay_reachable);

    // Stop VPS Relay completely -> Tier-0 IPC MUST remain 100% uninterrupted!
    relay.shutdown().await;
    let after_vps_stop = router.reconnect_now().await.expect("reprobe without vps");
    assert_eq!(after_vps_stop.route_tier, RouteTier::Tier0Ipc);
    assert_eq!(after_vps_stop.phase, ConnectionPhase::Ready);
    assert!(!after_vps_stop.relay_reachable);
    assert!(after_vps_stop.status_error.is_none());

    // Simulate a HUNG overseas VPS (accepts TCP, never replies) with 3 s relay_timeout ->
    // Tier-0 IPC reconnect_now MUST NOT stall for 3 s!
    let hung_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind hung vps");
    let hung_addr = hung_listener.local_addr().expect("hung addr");
    let hung_task = tokio::spawn(async move {
        let mut _held = Vec::new();
        while let Ok((conn, _)) = hung_listener.accept().await {
            _held.push(conn);
        }
    });
    router
        .update_endpoints(|c| {
            c.relay_ws_url = Some(format!("ws://{hung_addr}/ws/e2ee"));
            c.relay_timeout = Duration::from_secs(3);
        })
        .await;
    let t_hung = Instant::now();
    let hung_state = router.reconnect_now().await.expect("tier0 ignores hung vps");
    assert_eq!(hung_state.route_tier, RouteTier::Tier0Ipc);
    assert!(!hung_state.relay_reachable);
    assert!(
        t_hung.elapsed() < Duration::from_millis(500),
        "Tier-0 IPC stalled on hung VPS: {:?}",
        t_hung.elapsed()
    );
    hung_task.abort();

    let cmd = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: "host-mac-01".into(),
        client_pubkey_hex: client_id.ed25519_pubkey_hex(),
        issued_at_ms: 1_760_000_001_000,
        command: ClientCommand::RunHostDoctor,
        ed25519_sig_hex: None,
    };
    let ack = router.send_command(cmd.clone()).await.expect("ipc cmd without vps");
    assert!(!ack.queued_offline);
    assert_eq!(ack.result_seq, Some(42));

    // Disable Tier-0 IPC -> automatically promotes to Tier-1 LAN iroh QUIC with zero VPS!
    router
        .update_endpoints(|c| {
            c.ipc_socket_path = None;
            c.relay_ws_url = None;
        })
        .await;
    let quic_state = router.reconnect_now().await.expect("fallback to tier1 iroh");
    assert_eq!(quic_state.route_tier, RouteTier::Tier1LanQuic);
    assert_eq!(quic_state.phase, ConnectionPhase::Ready);
    assert!(!quic_state.relay_reachable);
    let ack2 = router.send_command(cmd).await.expect("iroh cmd without vps");
    assert_eq!(ack2.result_seq, Some(43));

    // Continuous subscribe_events receives both backlog (#1, #42, #43) AND live event (#99) pushed AFTER subscribing!
    let mut stream = router.subscribe_events(0).await.expect("subscribe over iroh");
    assert_eq!(stream.recv().await.expect("first event").event_seq, 1);
    assert_eq!(stream.recv().await.expect("second event").event_seq, 42);
    assert_eq!(stream.recv().await.expect("third event").event_seq, 43);

    host_state.push_event(make_event("host-mac-01", 99)).await;
    let live = tokio::time::timeout(Duration::from_secs(2), stream.recv())
        .await
        .expect("live event timeout")
        .expect("live event");
    assert_eq!(live.event_seq, 99);
    drop(stream);

    ipc_server.shutdown().await;
    quic_server.shutdown().await;
}

#[tokio::test]
async fn blocked_udp_falls_back_to_tier3_wss_under_2s_and_20_reconnect_cycles_catchup_under_300ms() {
    let host_id = DeviceIdentity::from_seeds([0x41; 32], [0x42; 32]);
    let client_id = DeviceIdentity::from_seeds([0x51; 32], [0x52; 32]);
    let shared = host_id
        .diffie_hellman(&client_id.x25519_pubkey_bytes())
        .expect("ecdh");
    let session_key = derive_session_key(&shared, &[0x99; 32]).expect("session key");

    let relay = LoopbackBlindRelay::start().await;
    let seed_events: Vec<EventEnvelope> = (1..=40).map(|s| make_event("host-home-01", s)).collect();
    let _host_ws = host_register_and_publish_events_via_relay(
        &relay.ws_url,
        None,
        &host_id,
        session_key,
        &seed_events,
        1_760_000_000_000,
        Duration::from_secs(2),
    )
    .await
    .expect("host register & publish");
    tokio::time::sleep(Duration::from_millis(30)).await;

    let dead_key = SecretKey::from_bytes(&[0x77; 32]);
    let blackhole_addr = EndpointAddr::from_parts(
        dead_key.public(),
        vec![TransportAddr::Ip(SocketAddr::new(
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            1,
        ))],
    );

    let mut cfg = FourTierConfig::new(
        "host-home-01",
        "Win11-Workstation",
        client_id,
        host_id.x25519_pubkey_bytes(),
        host_id.target_key_prefix(),
    );
    cfg.p2p_quic_addr = Some(blackhole_addr);
    cfg.quic_probe_timeout = Duration::from_millis(600);
    cfg.relay_ws_url = Some(relay.ws_url.clone());
    cfg.relay_session_key = Some(session_key);

    let router = FourTierTransportRouter::new(cfg);

    // 1. UDP blocked firewall fallback to Tier-3 WSS MUST complete in < 2,000 ms with 0 dropped events!
    let t_fallback = Instant::now();
    let mut rx = router
        .subscribe_events(0)
        .await
        .expect("fallback to tier3 wss");
    let fallback_elapsed = t_fallback.elapsed();
    assert!(
        fallback_elapsed < Duration::from_secs(2),
        "UDP->WSS fallback took {fallback_elapsed:?} >= 2s!"
    );
    let route = router.watch_route_state().borrow().clone();
    assert_eq!(route.route_tier, RouteTier::Tier3RelayWss);
    assert_eq!(route.phase, ConnectionPhase::Ready);

    let mut received = Vec::new();
    for _ in 0..40 {
        received.push(rx.recv().await.expect("event").event_seq);
    }
    assert_eq!(received, (1..=40).collect::<Vec<u64>>());
    drop(rx);

    // 2. 20 consecutive mobile network-switch / lock-unlock since_seq catch-up cycles (< 300 ms each, 0 dropped!)
    router
        .update_endpoints(|c| {
            c.p2p_quic_addr = None;
        })
        .await;
    for cycle in 0..20u64 {
        let since = cycle * 2;
        let t0 = Instant::now();
        let mut cycle_rx = router
            .subscribe_events(since)
            .await
            .expect("wss catchup cycle");
        let mut got = Vec::new();
        let expected_count = (40 - since) as usize;
        for _ in 0..expected_count {
            got.push(cycle_rx.recv().await.expect("catchup ev").event_seq);
        }
        let elapsed = t0.elapsed();
        assert!(
            elapsed < Duration::from_millis(300),
            "reconnect cycle {cycle} took {elapsed:?} >= 300ms!"
        );
        assert_eq!(got, ((since + 1)..=40).collect::<Vec<u64>>());
        drop(cycle_rx);
    }

    relay.shutdown().await;
}

#[tokio::test]
async fn tier3_online_wss_executes_commands_streams_live_events_and_enforces_major_version_mismatch() {
    let host_id = DeviceIdentity::from_seeds([0x81; 32], [0x82; 32]);
    let client_id = DeviceIdentity::from_seeds([0x91; 32], [0x92; 32]);
    let shared = host_id
        .diffie_hellman(&client_id.x25519_pubkey_bytes())
        .expect("ecdh");
    let session_key = derive_session_key(&shared, &[0x55; 32]).expect("session key");

    let relay = LoopbackBlindRelay::start().await;
    let host_state = Arc::new(HostEndpointState::new(
        "host-wss-01",
        "Home-Linux-Box",
        host_id.clone(),
        make_caps(2, 0),
        Arc::new(|env| {
            let ev = make_event(&env.host_id, 10);
            Ok((
                CommandAck {
                    client_cmd_id: env.client_cmd_id,
                    queued_offline: false,
                    result_seq: Some(10),
                    already_consumed: false,
                },
                vec![ev],
            ))
        }),
    ));
    host_state.push_event(make_event("host-wss-01", 1)).await;

    let wss_host = RelayWssHostServer::start(
        &relay.ws_url,
        None,
        host_state.clone(),
        session_key,
        1_760_000_000_000,
        Duration::from_secs(2),
    )
    .await
    .expect("start tier3 wss host");

    // 1. Matching major v2.1 client -> negotiates capabilities & executes online command over Tier-3 WSS!
    let mut cfg = FourTierConfig::new(
        "host-wss-01",
        "Home-Linux-Box",
        client_id.clone(),
        host_id.x25519_pubkey_bytes(),
        host_id.target_key_prefix(),
    );
    cfg.relay_ws_url = Some(relay.ws_url.clone());
    cfg.relay_session_key = Some(session_key);
    cfg.client_protocol_major = 2;
    cfg.client_protocol_minor = 1;
    let router = FourTierTransportRouter::new(cfg);

    let probed = router.reconnect_now().await.expect("tier3 handshake ok");
    assert_eq!(probed.route_tier, RouteTier::Tier3RelayWss);
    assert_eq!(probed.capabilities.protocol_major, 2);
    assert_eq!(probed.capabilities.protocol_minor, 0);

    let mut rx = router.subscribe_events(0).await.expect("subscribe wss");
    assert_eq!(rx.recv().await.expect("backlog #1").event_seq, 1);

    let cmd = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: "host-wss-01".into(),
        client_pubkey_hex: client_id.ed25519_pubkey_hex(),
        issued_at_ms: 1_760_000_002_000,
        command: ClientCommand::RunHostDoctor,
        ed25519_sig_hex: None,
    };
    let ack = router.send_command(cmd).await.expect("tier3 online cmd ok");
    assert!(!ack.queued_offline, "online Host on Tier-3 WSS must execute online, not queue offline");
    assert_eq!(ack.result_seq, Some(10));

    let live_ev = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .expect("live wss event timeout")
        .expect("live wss event");
    assert_eq!(live_ev.event_seq, 10);
    drop(rx);

    // 2. Client major v3.0 against Host v2.0 over Tier-3 WSS -> MUST return MajorMismatch & block writes!
    let mut skewed_cfg = FourTierConfig::new(
        "host-wss-01",
        "Home-Linux-Box",
        client_id,
        host_id.x25519_pubkey_bytes(),
        host_id.target_key_prefix(),
    );
    skewed_cfg.relay_ws_url = Some(relay.ws_url.clone());
    skewed_cfg.client_protocol_major = 3;
    skewed_cfg.client_protocol_minor = 0;
    let skewed_router = FourTierTransportRouter::new(skewed_cfg);
    let err = skewed_router.reconnect_now().await.unwrap_err();
    assert!(matches!(
        err,
        TransportError::MajorMismatch {
            client_major: 3,
            host_major: 2,
            ..
        }
    ));
    let route = skewed_router.watch_route_state().borrow().clone();
    assert_eq!(route.phase, ConnectionPhase::IncompatibleMajor);
    assert_eq!(
        route.status_error.expect("status error").code,
        ErrorCode::ProtocolMajorMismatch
    );

    wss_host.shutdown().await;
    relay.shutdown().await;
}

#[tokio::test]
async fn major_version_mismatch_blocks_writes_and_emits_structured_protocol_major_mismatch() {
    let host_id = DeviceIdentity::from_seeds([0x61; 32], [0x62; 32]);
    let client_id = DeviceIdentity::from_seeds([0x71; 32], [0x72; 32]);
    let old_host_state = Arc::new(HostEndpointState::new(
        "host-legacy-01",
        "Legacy-Host",
        host_id.clone(),
        make_caps(1, 0),
        Arc::new(|_| unreachable!("writes must be blocked before command handler")),
    ));
    let quic_server = IrohQuicServer::bind(old_host_state)
        .await
        .expect("bind legacy host");

    let mut cfg = FourTierConfig::new(
        "host-legacy-01",
        "Legacy-Host",
        client_id.clone(),
        host_id.x25519_pubkey_bytes(),
        host_id.target_key_prefix(),
    );
    cfg.lan_quic_addr = Some(quic_server.endpoint_addr());
    cfg.client_protocol_major = 2;
    cfg.client_protocol_minor = 1;
    let router = FourTierTransportRouter::new(cfg);

    let err = router.reconnect_now().await.unwrap_err();
    assert!(matches!(
        err,
        TransportError::MajorMismatch {
            client_major: 2,
            client_minor: 1,
            host_major: 1,
            host_minor: 0,
        }
    ));
    let app_err = err.to_app_error(Some("Legacy-Host".into()));
    assert_eq!(app_err.code, ErrorCode::ProtocolMajorMismatch);
    assert!(app_err.summary.contains("v2.1"));
    assert!(app_err.summary.contains("v1.0"));

    let state = router.watch_route_state().borrow().clone();
    assert_eq!(state.phase, ConnectionPhase::IncompatibleMajor);
    assert_eq!(
        state.status_error.expect("status error").code,
        ErrorCode::ProtocolMajorMismatch
    );

    // Subsequent write command MUST be blocked immediately
    let cmd = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: "host-legacy-01".into(),
        client_pubkey_hex: client_id.ed25519_pubkey_hex(),
        issued_at_ms: 1_760_000_002_000,
        command: ClientCommand::RunHostDoctor,
        ed25519_sig_hex: None,
    };
    let write_err = router.send_command(cmd).await.unwrap_err();
    assert!(matches!(write_err, TransportError::MajorMismatch { .. }));

    quic_server.shutdown().await;
}

#[tokio::test]
async fn in_memory_transport_fake_seam_supports_continuous_stream_offline_queue_and_already_consumed() {
    let transport = InMemoryTransport::new("host-fake", "MacBook-Fake");
    transport.push_host_event(make_event("host-fake", 1)).await;
    let mut rx = transport.subscribe_events(0).await.expect("subscribe");
    assert_eq!(rx.recv().await.expect("backlog #1").event_seq, 1);

    // Live push after subscribe must stream continuously!
    transport.push_host_event(make_event("host-fake", 2)).await;
    assert_eq!(rx.recv().await.expect("live #2").event_seq, 2);

    transport.set_route(ConnectionPhase::Offline, RouteTier::Offline, None);
    let cmd_id = Uuid::now_v7();
    let ack = transport
        .send_command(ClientCommandEnvelope {
            client_cmd_id: cmd_id,
            host_id: "host-fake".into(),
            client_pubkey_hex: "aa".repeat(32),
            issued_at_ms: 1_760_000_000_000,
            command: ClientCommand::RunHostDoctor,
            ed25519_sig_hex: None,
        })
        .await
        .expect("queue offline");
    assert!(ack.queued_offline);
    assert_eq!(transport.watch_route_state().borrow().offline_queued_count, 1);

    // Host wakes and consumes command right before user clicks revoke -> AlreadyConsumed smooth transition
    transport.mark_offline_command_consumed_by_host(cmd_id).await;
    let revoke_ack = transport
        .send_command(ClientCommandEnvelope {
            client_cmd_id: Uuid::now_v7(),
            host_id: "host-fake".into(),
            client_pubkey_hex: "aa".repeat(32),
            issued_at_ms: 1_760_000_001_000,
            command: ClientCommand::RevokeOfflineCommand {
                target_cmd_id: cmd_id,
            },
            ed25519_sig_hex: None,
        })
        .await
        .expect("revoke race");
    assert!(revoke_ack.already_consumed);
}

#[tokio::test]
async fn s15_relay_wss_forwards_stream_kind_pty_without_event_log_writes() {
    use cc_crypto::{SessionCipher, SessionRole};
    use cc_protocol::{FrameCodec, PtyControlFrame, WireFrame};

    let relay = LoopbackBlindRelay::start().await;
    let host_id = DeviceIdentity::from_seeds([0x81; 32], [0x82; 32]);
    let client_id = DeviceIdentity::from_seeds([0x91; 32], [0x92; 32]);
    let shared = host_id
        .diffie_hellman(&client_id.x25519_pubkey_bytes())
        .expect("ecdh");
    let session_key = derive_session_key(&shared, &[0x55; 32]).expect("session key");
    let prefix = host_id.target_key_prefix();

    let host_state = Arc::new(
        HostEndpointState::new(
            "host-s15-wss",
            "MacBook-WSS",
            host_id.clone(),
            make_caps(WIRE_PROTOCOL_MAJOR, WIRE_PROTOCOL_MINOR),
            Arc::new(|_| unreachable!("only StreamKind::Pty exercised here")),
        )
        .with_pty_handler(Arc::new(|frame, out_tx| match frame {
            PtyControlFrame::Open { task_id, .. } => {
                let _ = out_tx.try_send(PtyControlFrame::Output {
                    task_id,
                    bytes: b"wss-pty-ready\r\n".to_vec(),
                    dropped_bytes: 0,
                    shared_client_count: 1,
                    is_replay: true,
                });
            }
            PtyControlFrame::Input { task_id, bytes } => {
                let mut echoed = b"echo:".to_vec();
                echoed.extend_from_slice(&bytes);
                let _ = out_tx.try_send(PtyControlFrame::Output {
                    task_id: task_id.unwrap_or_else(|| "task-wss".into()),
                    bytes: echoed,
                    dropped_bytes: 0,
                    shared_client_count: 1,
                    is_replay: false,
                });
            }
            _ => {}
        })),
    );

    let wss_server = RelayWssHostServer::start(
        &relay.ws_url,
        None,
        host_state.clone(),
        session_key,
        1_760_000_000_000,
        Duration::from_secs(3),
    )
    .await
    .expect("start relay wss host server");

    // Connect a PWA/WSS subscriber client to the loopback blind relay
    let (mut client_ws, _) = tokio_tungstenite::connect_async(&relay.ws_url)
        .await
        .expect("connect client ws");
    let sub_bytes = rmp_serde::to_vec_named(&RelayPacket::SubscribeClient {
        target_key_prefix: prefix,
        since_seq: 0,
    })
    .expect("encode subscribe");
    client_ws
        .send(Message::Binary(sub_bytes.into()))
        .await
        .expect("send subscribe");
    let ack_msg = tokio::time::timeout(Duration::from_secs(2), client_ws.next())
        .await
        .expect("ack timeout")
        .expect("ack item")
        .expect("ack ok");
    let Message::Binary(ack_bytes) = ack_msg else {
        panic!("expected binary SubscribeClientAck");
    };
    let ack_pkt: RelayPacket = rmp_serde::from_slice(&ack_bytes).expect("decode ack");
    assert!(matches!(
        ack_pkt,
        RelayPacket::SubscribeClientAck {
            host_online: true,
            ..
        }
    ));

    let mut client_cipher = SessionCipher::from_raw_key(session_key, SessionRole::Client);

    // Send E2EE StreamKind::Pty Open + Input frames over Relay WSS
    for (seq, pty_frame) in [
        (
            1u64,
            PtyControlFrame::Open {
                task_id: "task-wss".into(),
                cols: 80,
                rows: 24,
                client_id: Some("iphone-pwa".into()),
            },
        ),
        (
            2u64,
            PtyControlFrame::Input {
                task_id: Some("task-wss".into()),
                bytes: b"pwd\n".to_vec(),
            },
        ),
    ] {
        let (payload, compressed) = FrameCodec::encode_named(&pty_frame).expect("encode pty");
        let wf = client_cipher
            .seal_frame(StreamKind::Pty, prefix, seq, &payload, compressed)
            .expect("seal pty");
        let pkt = RelayPacket::BlindWireFrame {
            raw_wire_frame: wf.encode_wire().expect("wire"),
        };
        let raw_pkt = rmp_serde::to_vec_named(&pkt).expect("encode pkt");
        client_ws
            .send(Message::Binary(raw_pkt.into()))
            .await
            .expect("send pty frame");
    }

    // Receive both E2EE StreamKind::Pty Output replies
    let mut received_outputs = Vec::new();
    for _ in 0..2 {
        let msg = tokio::time::timeout(Duration::from_secs(2), client_ws.next())
            .await
            .expect("pty reply timeout")
            .expect("pty reply item")
            .expect("pty reply ok");
        let Message::Binary(bytes) = msg else {
            panic!("expected binary BlindWireFrame");
        };
        let RelayPacket::BlindWireFrame { raw_wire_frame } =
            rmp_serde::from_slice(&bytes).expect("decode relay packet")
        else {
            panic!("expected BlindWireFrame");
        };
        let wf = WireFrame::decode_wire(&raw_wire_frame).expect("decode wire");
        assert_eq!(wf.header.stream_kind, StreamKind::Pty);
        let pt = client_cipher.open_frame(&wf).expect("decrypt pty");
        let decoded: PtyControlFrame =
            FrameCodec::decode_named(&pt, wf.header.is_compressed()).expect("decode pty frame");
        match decoded {
            PtyControlFrame::Output { bytes, .. } => {
                received_outputs.push(String::from_utf8_lossy(&bytes).into_owned());
            }
            other => panic!("unexpected frame: {other:?}"),
        }
    }

    assert_eq!(received_outputs, vec!["wss-pty-ready\r\n", "echo:pwd\n"]);
    assert!(
        host_state.events.lock().await.is_empty(),
        "StreamKind::Pty frames over WSS must NEVER write into HostEndpointState::events"
    );

    let _ = client_ws.close(None).await;
    wss_server.shutdown().await;
    relay.shutdown().await;
}
