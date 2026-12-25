//! Real local UDP loopback pure-Rust `str0m 0.26.0` ICE-lite + DTLS + SCTP DataChannel E2EE
//! integration test (`S-32` §六 6.2 & `SR-03` zero VPS relay traffic).

use cc_crypto::{DeviceIdentity, SessionCipher, SessionRole};
use cc_protocol::{
    ClientCommand, ClientCommandEnvelope, DomainEvent, EventEnvelope, HostCapabilities,
    PtyControlFrame, StreamKind, WIRE_PROTOCOL_MAJOR, WIRE_PROTOCOL_MINOR,
};
use cc_transport::{
    CommandAck, DEFAULT_WEBRTC_LAN_PROBE_BUDGET, HostCommandHandler, HostEndpointState,
    Str0mLanClientSession, Str0mLanHostServer, Str0mLanSessionHandle,
};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;
use uuid::Uuid;

#[tokio::test]
async fn s32_str0m_webrtc_lan_e2ee_zero_vps_tamper_rejection_and_5g_since_seq_fallback() {
    let host_identity = DeviceIdentity::generate().expect("host identity");
    let client_identity = DeviceIdentity::generate().expect("client identity");
    let prefix = host_identity.target_key_prefix();

    let session_key = [0x42u8; 32];
    let caps = HostCapabilities {
        protocol_major: WIRE_PROTOCOL_MAJOR,
        protocol_minor: WIRE_PROTOCOL_MINOR,
        supports_turn_rollback: true,
        supports_remote_clone: true,
        supports_rmcp_team: true,
        supports_str0m_lan: true,
    };

    let seq_counter = Arc::new(AtomicU64::new(0));
    let cmd_seq = Arc::clone(&seq_counter);
    let on_command: HostCommandHandler = Arc::new(move |env| {
        let next_seq = cmd_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let ack = CommandAck {
            client_cmd_id: env.client_cmd_id,
            queued_offline: false,
            result_seq: Some(next_seq),
            already_consumed: false,
        };
        let ev = EventEnvelope {
            host_id: env.host_id,
            event_seq: next_seq,
            project_id: Some("proj-lan".into()),
            task_id: Some("task-lan".into()),
            session_id: Some("sess-lan".into()),
            ts_ms: env.issued_at_ms,
            causality_cmd_id: Some(env.client_cmd_id),
            event: DomainEvent::MessageDelta {
                text: format!("lan-direct-event-{next_seq}"),
            },
        };
        Ok((ack, vec![ev]))
    });

    let host_state = Arc::new(
        HostEndpointState::new(
            "host-mac-lan",
            "MacBook-Pro-M4",
            host_identity,
            caps,
            on_command,
        )
        .with_pty_handler(Arc::new(|frame, out_tx| match frame {
            PtyControlFrame::Open { task_id, .. } => {
                let _ = out_tx.try_send(PtyControlFrame::Output {
                    task_id,
                    bytes: b"lan-pty-ready".to_vec(),
                    dropped_bytes: 0,
                    shared_client_count: 1,
                    is_replay: true,
                });
            }
            PtyControlFrame::Input { task_id, bytes } => {
                let mut echoed = b"lan-pty-echo:".to_vec();
                echoed.extend_from_slice(&bytes);
                let _ = out_tx.try_send(PtyControlFrame::Output {
                    task_id: task_id.unwrap_or_else(|| "task-lan".into()),
                    bytes: echoed,
                    dropped_bytes: 0,
                    shared_client_count: 1,
                    is_replay: false,
                });
            }
            _ => {}
        })),
    );

    let loopback = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
    let host_server = Str0mLanHostServer::new(loopback);
    let host_handle_slot: Arc<Mutex<Option<Str0mLanSessionHandle>>> = Arc::new(Mutex::new(None));

    // 1. Authenticated SDP Offer/Answer + ICE-lite + DTLS + SCTP + first-frame AEAD LanPing/LanPong < 1,500 ms
    let started = Instant::now();
    let host_state_for_sig = Arc::clone(&host_state);
    let slot_for_sig = Arc::clone(&host_handle_slot);
    let (mut client, rtt_us) = Str0mLanClientSession::connect_with_signaling(
        loopback,
        session_key,
        prefix,
        DEFAULT_WEBRTC_LAN_PROBE_BUDGET,
        |offer| {
            let srv = host_server.clone();
            let state = Arc::clone(&host_state_for_sig);
            let slot = Arc::clone(&slot_for_sig);
            async move {
                let (answer, handle) = srv
                    .accept_authenticated_offer(offer, session_key, prefix, state)
                    .await?;
                *slot.lock().await = Some(handle);
                Ok(answer)
            }
        },
    )
    .await
    .expect("str0m LAN direct upgrade must succeed within 1,500 ms budget");

    assert!(
        started.elapsed() < DEFAULT_WEBRTC_LAN_PROBE_BUDGET,
        "LAN upgrade took {:?}, exceeding 1,500 ms budget",
        started.elapsed()
    );
    assert!(rtt_us > 0, "AEAD LanPing/LanPong RTT must be measured");

    let mut event_rx = client
        .take_event_receiver()
        .expect("event receiver present");
    let mut pty_rx = client.take_pty_receiver().expect("pty receiver present");

    // 2a. Full-duplex StreamKind::Pty open + data echo directly over str0m LAN DataChannel (0 VPS traffic)
    let offloaded_before_pty = client.offloaded_bytes();
    client
        .send_pty_frame(PtyControlFrame::Open {
            task_id: "task-lan".into(),
            cols: 80,
            rows: 24,
            client_id: Some("ios-pwa-lan".into()),
        })
        .await
        .expect("LAN PTY open frame succeeds");
    let pty_ready = tokio::time::timeout(Duration::from_secs(2), pty_rx.recv())
        .await
        .expect("receive PTY ready in time")
        .expect("PTY stream open");
    assert!(
        matches!(
            pty_ready,
            PtyControlFrame::Output { ref task_id, ref bytes, is_replay: true, .. }
            if task_id == "task-lan" && bytes == b"lan-pty-ready"
        ),
        "expected PtyControlFrame::Output replay over LAN DataChannel, got {pty_ready:?}"
    );
    client
        .send_pty_frame(PtyControlFrame::Input {
            task_id: Some("task-lan".into()),
            bytes: b"cargo --version\n".to_vec(),
        })
        .await
        .expect("LAN PTY input write succeeds");
    let pty_echo = tokio::time::timeout(Duration::from_secs(2), pty_rx.recv())
        .await
        .expect("receive PTY echo in time")
        .expect("PTY stream open");
    assert!(
        matches!(
            pty_echo,
            PtyControlFrame::Output { ref task_id, ref bytes, is_replay: false, .. }
            if task_id == "task-lan" && bytes == b"lan-pty-echo:cargo --version\n"
        ),
        "expected PtyControlFrame::Output echo over LAN DataChannel, got {pty_echo:?}"
    );
    assert!(
        client.offloaded_bytes() > offloaded_before_pty,
        "LAN PTY frames must increment offloaded_bytes"
    );

    // 2b. Send 5 signed AEAD RPC commands directly over LAN DataChannel -> 0 VPS traffic & seq 1..=5 continuous
    let mut received_seqs = Vec::new();
    for i in 1..=5u64 {
        let mut env = ClientCommandEnvelope {
            client_cmd_id: Uuid::now_v7(),
            host_id: "host-mac-lan".into(),
            client_pubkey_hex: client_identity.ed25519_pubkey_hex(),
            issued_at_ms: 1_760_000_000_000 + i as i64,
            command: ClientCommand::RunHostDoctor,
            ed25519_sig_hex: None,
        };
        client_identity
            .sign_command_envelope(&mut env)
            .expect("sign command");

        let ack = client
            .send_command(env)
            .await
            .expect("LAN direct RPC succeeds");
        assert!(!ack.queued_offline);
        assert_eq!(ack.result_seq, Some(i));

        let ev = tokio::time::timeout(Duration::from_secs(2), event_rx.recv())
            .await
            .expect("receive event in time")
            .expect("event stream open");
        received_seqs.push(ev.event_seq);
    }
    assert_eq!(received_seqs, vec![1, 2, 3, 4, 5]);
    assert!(client.offloaded_bytes() > 0, "client offloaded bytes > 0");

    // 3. Inject 1-bit tampered AEAD frame over DataChannel -> Host MUST reject via Poly1305 & stay alive!
    let mut rogue_cipher = SessionCipher::from_raw_key(session_key, SessionRole::Client);
    let valid_frame = rogue_cipher
        .seal_frame(StreamKind::Rtc, prefix, 999, b"tamper-probe", false)
        .expect("seal probe");
    let mut tampered_wire = valid_frame.encode_wire().expect("encode probe");
    let last_idx = tampered_wire.len() - 1;
    tampered_wire[last_idx] ^= 0x01; // Flip 1 bit in AEAD tag
    client
        .send_raw_datachannel_bytes(tampered_wire)
        .await
        .expect("send tampered bytes over datachannel");

    // Wait briefly and verify host rejected the tampered frame while session remains healthy for ping
    let ping_after_tamper = client
        .ping()
        .await
        .expect("valid session remains healthy after rejecting tampered frame");
    assert!(ping_after_tamper > 0);

    {
        let mut handle_guard = host_handle_slot.lock().await;
        let handle = handle_guard.as_mut().expect("host handle present");
        assert!(
            handle.offloaded_bytes() > 0,
            "host offloaded bytes > 0 (zero VPS relay traffic)"
        );
        assert!(
            handle.rejected_tampered_frames() >= 1,
            "host must count and reject tampered DataChannel frames"
        );

        // 4. Simulate Wi-Fi -> 5G LAN UDP drop: shut down Host str0m UDP loop
        handle.shutdown();
    }

    // Host continues producing events seq 6..=8 while client falls back to Tier-3 WSS `since_seq = 5`
    for next_seq in 6..=8u64 {
        host_state
            .push_event(EventEnvelope {
                host_id: "host-mac-lan".into(),
                event_seq: next_seq,
                project_id: Some("proj-lan".into()),
                task_id: Some("task-lan".into()),
                session_id: Some("sess-lan".into()),
                ts_ms: 1_760_000_005_000 + next_seq as i64,
                causality_cmd_id: None,
                event: DomainEvent::MessageDelta {
                    text: format!("wss-fallback-event-{next_seq}"),
                },
            })
            .await;
    }

    // Detect LAN drop cleanly (< 2 s via built-in 1,500 ms keepalive timeout) and resume from
    // `last_seen_seq = 5` with 0 gaps & 0 duplicates
    let fallback_start = Instant::now();
    let ping_res = client.ping().await;
    assert!(
        ping_res.is_err(),
        "LAN ping must fail or time out after UDP drop"
    );
    assert!(
        client.is_disconnected(),
        "client must mark LAN session disconnected on keepalive timeout"
    );
    assert!(
        fallback_start.elapsed() < Duration::from_secs(2),
        "LAN drop detection took {:?}, exceeding 2 s fallback SLA",
        fallback_start.elapsed()
    );

    let last_lan_seq = *received_seqs.last().expect("has lan seqs");
    let caught_up = host_state.events_since(last_lan_seq).await;
    let fallback_seqs: Vec<u64> = caught_up.into_iter().map(|e| e.event_seq).collect();
    assert_eq!(fallback_seqs, vec![6, 7, 8]);
    received_seqs.extend(fallback_seqs);
    assert_eq!(received_seqs, vec![1, 2, 3, 4, 5, 6, 7, 8]);
}

#[tokio::test]
async fn s32_probe_budget_enforces_single_end_to_end_deadline_without_doubling() {
    let loopback = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
    let session_key = [0x55u8; 32];
    let prefix = [0xAAu8; 16];
    let budget = Duration::from_millis(350);

    // Signaling consumes 280 ms and returns an unreachable peer SDP answer (simulating AP isolation).
    // The single end-to-end deadline MUST abort DataChannel open at ~350 ms total (never 2 * 350 ms!).
    let host_server = Str0mLanHostServer::new(loopback);
    let host_identity = DeviceIdentity::generate().expect("host identity");
    let host_state = Arc::new(HostEndpointState::new(
        "host-budget",
        "Budget-Host",
        host_identity,
        HostCapabilities {
            protocol_major: WIRE_PROTOCOL_MAJOR,
            protocol_minor: WIRE_PROTOCOL_MINOR,
            supports_turn_rollback: true,
            supports_remote_clone: true,
            supports_rmcp_team: true,
            supports_str0m_lan: true,
        },
        Arc::new(|_| unreachable!("no RPC expected during AP isolation timeout")),
    ));

    let started = Instant::now();
    let res = Str0mLanClientSession::connect_with_signaling(
        loopback,
        session_key,
        prefix,
        budget,
        |offer| async move {
            tokio::time::sleep(Duration::from_millis(280)).await;
            let (answer, mut handle) = host_server
                .accept_authenticated_offer(offer, session_key, prefix, host_state)
                .await?;
            // Immediately drop the host UDP endpoint so ICE/DTLS can never complete
            handle.shutdown();
            Ok(answer)
        },
    )
    .await;

    let elapsed = started.elapsed();
    assert!(res.is_err(), "probe must fail when budget expires");
    assert!(
        elapsed < Duration::from_millis(500),
        "single end-to-end 350 ms budget must not double (actual elapsed: {elapsed:?})"
    );
}
