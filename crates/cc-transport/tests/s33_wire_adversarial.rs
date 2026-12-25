//! `S-33` Adversarial Wire, Cryptographic, Replay & Instant-Revocation Suite (`cc-transport`).
//!
//! Covers (`docs/specs/S-33-adversarial-security-a11y.md` §一 #1 & §六 6.2):
//! 1. Exhaustive single-bit flip across every byte of the 36B `RoutingHeader`, ciphertext body,
//!    and 16B Poly1305 AEAD tag + truncated wire slices -> 100% `FrameIntegrityFailed` (or
//!    `ProtocolMajorMismatch` on major-version byte) and 0 panic.
//! 2. Pre-allocation oversize frame (`> MAX_FRAME_CIPHERTEXT_LEN` `4 MiB` and `u32::MAX`) and
//!    pure-Rust `ruzstd` decompression bomb (`> MAX_DECOMPRESSED_PAYLOAD_LEN` `16 MiB`) rejected
//!    without OOM.
//! 3. Duplicate `client_cmd_id` replay idempotency, forged `target_key_prefix` rejection, and
//!    unauthorized client Ed25519 pubkey rejection (`DeviceRevoked`).
//! 4. `< 100 ms` active stream teardown upon `AuthorizedClient` revocation on both Tier-0 IPC
//!    streams and pure-Rust `str0m` WebRTC LAN DataChannels, leaving sibling authorized clients alive.

use cc_crypto::{CryptoError, DeviceIdentity, SessionCipher, SessionRole};
use cc_protocol::{
    AppError, ClientCommand, ClientCommandEnvelope, ClientForm, DomainEvent, ErrorCode,
    EventEnvelope, FrameCodec, HostCapabilities, MAX_DECOMPRESSED_PAYLOAD_LEN,
    MAX_FRAME_CIPHERTEXT_LEN, ProtocolError, ROUTING_HEADER_LEN, RouteTier, RoutingHeader,
    StreamKind, WIRE_PROTOCOL_MAJOR, WIRE_PROTOCOL_MINOR, WireFrame,
};
use cc_transport::{
    CommandAck, DEFAULT_QUIC_PROBE_TIMEOUT, DEFAULT_WEBRTC_LAN_PROBE_BUDGET, HostCommandHandler,
    HostEndpointState, IrohQuicServer, RouteState, Str0mLanClientSession, Str0mLanHostServer,
    Str0mLanSessionHandle, Tier0IpcServer, TransportError,
};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, mpsc, watch};
use uuid::Uuid;

fn default_caps() -> HostCapabilities {
    HostCapabilities {
        protocol_major: WIRE_PROTOCOL_MAJOR,
        protocol_minor: WIRE_PROTOCOL_MINOR,
        supports_turn_rollback: true,
        supports_remote_clone: true,
        supports_rmcp_team: true,
        supports_str0m_lan: true,
    }
}

fn short_ipc_path(tag: &str) -> PathBuf {
    let full = Uuid::now_v7().simple().to_string();
    let tail = &full[full.len().saturating_sub(8)..];
    PathBuf::from(format!("/tmp/cc-s33-{tag}-{tail}.sock"))
}

#[test]
fn s33_bitflip_every_header_ciphertext_tag_byte_and_truncated_slices_zero_panic() {
    let key = [0x5Au8; 32];
    let mut host_cipher = SessionCipher::from_raw_key(key, SessionRole::Host);
    let mut client_cipher = SessionCipher::from_raw_key(key, SessionRole::Client);
    let prefix = [0xC3u8; 16];

    let sample_event = EventEnvelope {
        host_id: "host-s33-wire".into(),
        event_seq: 42,
        project_id: Some("proj-sec".into()),
        task_id: Some("task-sec".into()),
        session_id: Some("sess-sec".into()),
        ts_ms: 1_760_000_000_000,
        causality_cmd_id: None,
        event: DomainEvent::MessageCompleted {
            full_text: "adversarial-frame-integrity-audit".into(),
            tps: 55.0,
        },
    };
    let (payload, compressed) = FrameCodec::encode_named(&sample_event).expect("encode payload");
    let frame = host_cipher
        .seal_frame(StreamKind::Event, prefix, 42, &payload, compressed)
        .expect("seal frame");
    let wire = frame.encode_wire().expect("encode wire");
    assert!(wire.len() > ROUTING_HEADER_LEN + 16);

    // Baseline decrypt succeeds; replaying the exact same frame on the same cipher triggers ReplayDetected!
    let decoded_ok = WireFrame::decode_wire(&wire).expect("decode clean wire");
    let opened_ok = client_cipher
        .open_frame(&decoded_ok)
        .expect("open clean frame");
    let parsed_ok: EventEnvelope =
        FrameCodec::decode_named(&opened_ok, decoded_ok.header.is_compressed())
            .expect("decode clean msgpack");
    assert_eq!(parsed_ok, sample_event);
    let replay_err = client_cipher
        .open_frame(&decoded_ok)
        .expect_err("replaying identical nonce must be rejected");
    assert_eq!(replay_err, CryptoError::ReplayDetected);
    assert_eq!(
        replay_err.to_app_error(Some("host-s33-wire".into())).code,
        ErrorCode::FrameIntegrityFailed
    );

    // 1. Flip 1 bit at EVERY single byte offset across 36B RoutingHeader, 12B Nonce,
    //    Ciphertext body, and 16B Poly1305 AEAD tag using a fresh SessionCipher per probe
    //    so AEAD authentication (not replay window) is strictly exercised on every byte.
    for offset in 0..wire.len() {
        let mut mutated = wire.clone();
        mutated[offset] ^= 0x01;

        match WireFrame::decode_wire(&mutated) {
            Err(ProtocolError::MajorMismatch { .. }) => {
                // Byte 2 is protocol_major; flipping it rejects with ProtocolMajorMismatch
                assert_eq!(offset, 2);
            }
            Err(proto_err) => {
                assert!(
                    matches!(
                        proto_err.to_app_error(Some("host-s33-wire".into())).code,
                        ErrorCode::FrameIntegrityFailed | ErrorCode::AssetTooLarge
                    ),
                    "wire decode error at offset {offset} must map to FrameIntegrityFailed/AssetTooLarge"
                );
            }
            Ok(tampered_frame) => {
                let mut fresh_client = SessionCipher::from_raw_key(key, SessionRole::Client);
                let err = fresh_client
                    .open_frame(&tampered_frame)
                    .expect_err(&format!("AEAD must reject bit-flip at offset {offset}"));
                assert!(
                    matches!(err, CryptoError::AuthFailed | CryptoError::ReplayDetected),
                    "bit-flip at offset {offset} must fail with AuthFailed or ReplayDetected, got {err:?}"
                );
                assert_eq!(
                    err.to_app_error(Some("host-s33-wire".into())).code,
                    ErrorCode::FrameIntegrityFailed
                );
            }
        }
    }

    // 2. Every truncated slice from 0..wire.len() fails cleanly without panic
    for trunc_len in 0..wire.len() {
        let res = WireFrame::decode_wire(&wire[..trunc_len]);
        assert!(
            res.is_err(),
            "truncated frame of length {trunc_len} (expected {}) must fail",
            wire.len()
        );
    }
}

#[test]
fn s33_oversize_frame_preallocation_and_zstd_decompression_bomb_rejected_without_oom() {
    // 1. Header advertising ciphertext_len = MAX_FRAME_CIPHERTEXT_LEN + 1 and u32::MAX inside a 48-byte buffer
    for bad_len in [MAX_FRAME_CIPHERTEXT_LEN + 1, u32::MAX] {
        let mut crafted = vec![0u8; ROUTING_HEADER_LEN + 12];
        crafted[0..2].copy_from_slice(b"CC");
        crafted[2] = WIRE_PROTOCOL_MAJOR;
        crafted[3] = WIRE_PROTOCOL_MINOR;
        crafted[4] = 0; // flags
        crafted[5] = StreamKind::Rpc as u8;
        crafted[6..22].copy_from_slice(&[0xAA; 16]);
        crafted[22..30].copy_from_slice(&1u64.to_le_bytes());
        crafted[30..34].copy_from_slice(&bad_len.to_le_bytes());
        crafted[34..36].copy_from_slice(&0u16.to_le_bytes());

        let err = WireFrame::decode_wire(&crafted)
            .expect_err("oversize ciphertext_len header must be rejected pre-allocation");
        assert!(
            matches!(err, ProtocolError::FrameTooLarge { .. }),
            "expected FrameTooLarge for len={bad_len}, got {err:?}"
        );
        assert_eq!(err.to_app_error(None).code, ErrorCode::AssetTooLarge);

        let header_err = RoutingHeader::new(0, StreamKind::Rpc, [0xAA; 16], 1, bad_len)
            .expect_err("RoutingHeader::new must reject oversize length");
        assert!(matches!(header_err, ProtocolError::FrameTooLarge { .. }));
    }

    // 2. Decompression bomb: 16 MiB + 64 KiB of zero bytes compressed via native zstd(3) into < 4 KiB
    let bomb_raw = vec![0u8; MAX_DECOMPRESSED_PAYLOAD_LEN + 65_536];
    let (bomb_compressed, is_compressed) =
        FrameCodec::maybe_compress_payload(bomb_raw).expect("compress bomb");
    assert!(is_compressed);
    assert!(
        bomb_compressed.len() < 4096,
        "bomb payload should compress tiny ({} B)",
        bomb_compressed.len()
    );

    let err = FrameCodec::decompress_ruzstd(&bomb_compressed)
        .expect_err("ruzstd must abort zip-bomb above MAX_DECOMPRESSED_PAYLOAD_LEN");
    assert_eq!(
        err,
        ProtocolError::FrameTooLarge {
            len: MAX_DECOMPRESSED_PAYLOAD_LEN + 1,
            max: MAX_DECOMPRESSED_PAYLOAD_LEN,
        }
    );
    assert_eq!(err.to_app_error(None).code, ErrorCode::AssetTooLarge);
}

#[cfg(unix)]
#[tokio::test]
async fn s33_replay_dedup_unauthorized_pubkey_forged_prefix_and_sub_100ms_revocation_teardown() {
    let host_identity = DeviceIdentity::generate().expect("host identity");
    let client_a = DeviceIdentity::generate().expect("client A");
    let client_b = DeviceIdentity::generate().expect("client B");
    let rogue_client = DeviceIdentity::generate().expect("rogue client");

    let host_x_pub = host_identity.x25519_pubkey_bytes();
    let host_prefix = host_identity.target_key_prefix();
    let seq_counter = Arc::new(AtomicU64::new(0));
    let dedup_map: Arc<std::sync::Mutex<HashMap<Uuid, u64>>> =
        Arc::new(std::sync::Mutex::new(HashMap::new()));
    let exec_count = Arc::new(AtomicU64::new(0));

    let cmd_seq = Arc::clone(&seq_counter);
    let cmd_dedup = Arc::clone(&dedup_map);
    let cmd_exec = Arc::clone(&exec_count);
    let on_command: HostCommandHandler = Arc::new(move |env| {
        let mut seen = cmd_dedup.lock().expect("dedup lock");
        if let Some(&existing_seq) = seen.get(&env.client_cmd_id) {
            return Ok((
                CommandAck {
                    client_cmd_id: env.client_cmd_id,
                    queued_offline: false,
                    result_seq: Some(existing_seq),
                    already_consumed: true,
                },
                Vec::new(),
            ));
        }
        cmd_exec.fetch_add(1, Ordering::SeqCst);
        let next_seq = cmd_seq.fetch_add(1, Ordering::SeqCst) + 1;
        seen.insert(env.client_cmd_id, next_seq);
        let ev = EventEnvelope {
            host_id: env.host_id,
            event_seq: next_seq,
            project_id: Some("proj-s33".into()),
            task_id: Some("task-s33".into()),
            session_id: None,
            ts_ms: env.issued_at_ms,
            causality_cmd_id: Some(env.client_cmd_id),
            event: DomainEvent::MessageDelta {
                text: format!("ok-{next_seq}"),
            },
        };
        Ok((
            CommandAck {
                client_cmd_id: env.client_cmd_id,
                queued_offline: false,
                result_seq: Some(next_seq),
                already_consumed: false,
            },
            vec![ev],
        ))
    });

    let host_state = Arc::new(HostEndpointState::new(
        "host-s33-mac",
        "MacBook-Pro-S33",
        host_identity,
        default_caps(),
        on_command,
    ));
    host_state
        .set_authorized_clients([
            client_a.ed25519_pubkey_hex(),
            client_b.ed25519_pubkey_hex(),
        ])
        .await;

    let sock_path = short_ipc_path("ipc");
    let server = Tier0IpcServer::bind(sock_path.clone(), Arc::clone(&host_state))
        .await
        .expect("bind tier0 ipc");

    // 1. Unauthorized rogue client MUST be rejected with DeviceRevoked at handshake
    let rogue_env = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: "host-s33-mac".into(),
        client_pubkey_hex: rogue_client.ed25519_pubkey_hex(),
        issued_at_ms: 1_760_000_000_001,
        command: ClientCommand::RunHostDoctor,
        ed25519_sig_hex: None,
    };
    let rogue_err = cc_transport::ipc::send_command_tier0_ipc(
        &sock_path,
        &rogue_client,
        &host_x_pub,
        host_prefix,
        &rogue_env,
        WIRE_PROTOCOL_MAJOR,
        WIRE_PROTOCOL_MINOR,
    )
    .await
    .expect_err("rogue client must be rejected");
    assert_eq!(rogue_err, TransportError::DeviceRevoked);

    // 2. Duplicate client_cmd_id replay executes side-effect exactly once
    let replay_cmd_id = Uuid::now_v7();
    let replay_env = ClientCommandEnvelope {
        client_cmd_id: replay_cmd_id,
        host_id: "host-s33-mac".into(),
        client_pubkey_hex: client_a.ed25519_pubkey_hex(),
        issued_at_ms: 1_760_000_000_010,
        command: ClientCommand::RunHostDoctor,
        ed25519_sig_hex: None,
    };
    let (ack1, _, _) = cc_transport::ipc::send_command_tier0_ipc(
        &sock_path,
        &client_a,
        &host_x_pub,
        host_prefix,
        &replay_env,
        WIRE_PROTOCOL_MAJOR,
        WIRE_PROTOCOL_MINOR,
    )
    .await
    .expect("first command succeeds");
    assert!(!ack1.already_consumed);
    assert_eq!(ack1.result_seq, Some(1));

    let (ack2, _, _) = cc_transport::ipc::send_command_tier0_ipc(
        &sock_path,
        &client_a,
        &host_x_pub,
        host_prefix,
        &replay_env,
        WIRE_PROTOCOL_MAJOR,
        WIRE_PROTOCOL_MINOR,
    )
    .await
    .expect("replayed command deduplicated");
    assert!(ack2.already_consumed);
    assert_eq!(ack2.result_seq, Some(1));
    assert_eq!(exec_count.load(Ordering::SeqCst), 1);

    // 3. Forged client_pubkey_hex inside an authorized connection is rejected with DeviceRevoked
    let spoofed_env = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: "host-s33-mac".into(),
        client_pubkey_hex: client_b.ed25519_pubkey_hex(),
        issued_at_ms: 1_760_000_000_020,
        command: ClientCommand::RunHostDoctor,
        ed25519_sig_hex: None,
    };
    let spoofed_err = cc_transport::ipc::send_command_tier0_ipc(
        &sock_path,
        &client_a,
        &host_x_pub,
        host_prefix,
        &spoofed_env,
        WIRE_PROTOCOL_MAJOR,
        WIRE_PROTOCOL_MINOR,
    )
    .await
    .expect_err("spoofed client_pubkey_hex must be rejected");
    assert_eq!(spoofed_err, TransportError::DeviceRevoked);

    // 3b. Forged ClientCommandEnvelope.host_id is rejected with FrameIntegrityFailed
    let forged_host_env = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: "host-forged-other".into(),
        client_pubkey_hex: client_a.ed25519_pubkey_hex(),
        issued_at_ms: 1_760_000_000_025,
        command: ClientCommand::RunHostDoctor,
        ed25519_sig_hex: None,
    };
    let forged_host_err = cc_transport::ipc::send_command_tier0_ipc(
        &sock_path,
        &client_a,
        &host_x_pub,
        host_prefix,
        &forged_host_env,
        WIRE_PROTOCOL_MAJOR,
        WIRE_PROTOCOL_MINOR,
    )
    .await
    .expect_err("forged host_id must be rejected on IPC");
    let expected_integrity_summary =
        AppError::from_code(ErrorCode::FrameIntegrityFailed, None, None).summary;
    assert_eq!(
        forged_host_err,
        TransportError::Protocol(expected_integrity_summary)
    );
    assert_eq!(exec_count.load(Ordering::SeqCst), 1);

    // 4. Open active live event streams for BOTH client A and sibling client B
    let (tx_a, mut rx_a) = mpsc::unbounded_channel();
    let (route_tx_a, _route_rx_a) =
        watch::channel(RouteState::initial("host-s33-mac", "MacBook-Pro-S33"));
    let (_seq_a, handle_a) = cc_transport::ipc::stream_events_tier0_ipc(
        &sock_path,
        &client_a,
        &host_x_pub,
        0,
        WIRE_PROTOCOL_MAJOR,
        WIRE_PROTOCOL_MINOR,
        tx_a,
        Arc::new(route_tx_a),
    )
    .await
    .expect("client A stream open");

    let (tx_b, mut rx_b) = mpsc::unbounded_channel();
    let (route_tx_b, _route_rx_b) =
        watch::channel(RouteState::initial("host-s33-mac", "MacBook-Pro-S33"));
    let (_seq_b, handle_b) = cc_transport::ipc::stream_events_tier0_ipc(
        &sock_path,
        &client_b,
        &host_x_pub,
        0,
        WIRE_PROTOCOL_MAJOR,
        WIRE_PROTOCOL_MINOR,
        tx_b,
        Arc::new(route_tx_b),
    )
    .await
    .expect("client B stream open");

    // Drain initial backlog event seq=1
    let _ = tokio::time::timeout(Duration::from_millis(200), rx_a.recv())
        .await
        .expect("backlog A");
    let _ = tokio::time::timeout(Duration::from_millis(200), rx_b.recv())
        .await
        .expect("backlog B");

    // 5. Revoke client A via AuthorizedClientUpdated event -> active stream MUST disconnect in < 100 ms!
    let revoke_start = Instant::now();
    host_state
        .push_event(EventEnvelope {
            host_id: "host-s33-mac".into(),
            event_seq: 2,
            project_id: None,
            task_id: None,
            session_id: None,
            ts_ms: 1_760_000_000_050,
            causality_cmd_id: None,
            event: DomainEvent::AuthorizedClientUpdated {
                client_pubkey_hex: client_a.ed25519_pubkey_hex(),
                device_alias: "Revoked-iPhone".into(),
                client_form: ClientForm::MobilePwa,
                revoked: true,
            },
        })
        .await;

    let close_res = tokio::time::timeout(Duration::from_millis(100), handle_a)
        .await
        .expect("revoked client A active stream MUST disconnect within 100 ms");
    assert!(close_res.is_ok());
    let teardown_ms = revoke_start.elapsed().as_millis();
    assert!(
        teardown_ms < 100,
        "active stream teardown took {teardown_ms} ms, expected < 100 ms"
    );

    // Subsequent attempt by revoked client A immediately fails with DeviceRevoked
    let post_revoke_env = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: "host-s33-mac".into(),
        client_pubkey_hex: client_a.ed25519_pubkey_hex(),
        issued_at_ms: 1_760_000_000_060,
        command: ClientCommand::RunHostDoctor,
        ed25519_sig_hex: None,
    };
    let post_revoke_err = cc_transport::ipc::send_command_tier0_ipc(
        &sock_path,
        &client_a,
        &host_x_pub,
        host_prefix,
        &post_revoke_env,
        WIRE_PROTOCOL_MAJOR,
        WIRE_PROTOCOL_MINOR,
    )
    .await
    .expect_err("revoked client A cannot reconnect");
    assert_eq!(post_revoke_err, TransportError::DeviceRevoked);

    // Sibling authorized client B remains 100% alive and continues receiving live events!
    host_state
        .push_event(EventEnvelope {
            host_id: "host-s33-mac".into(),
            event_seq: 3,
            project_id: Some("proj-s33".into()),
            task_id: Some("task-s33".into()),
            session_id: None,
            ts_ms: 1_760_000_000_070,
            causality_cmd_id: None,
            event: DomainEvent::MessageDelta {
                text: "sibling-b-alive".into(),
            },
        })
        .await;

    let mut saw_seq3 = false;
    for _ in 0..3 {
        if let Ok(Some(ev)) = tokio::time::timeout(Duration::from_millis(200), rx_b.recv()).await
            && ev.event_seq == 3
        {
            saw_seq3 = true;
            break;
        }
    }
    assert!(saw_seq3, "sibling authorized client B must keep receiving events");

    handle_b.abort();
    server.shutdown().await;
    let _ = std::fs::remove_file(&sock_path);
}

#[tokio::test]
async fn s33_iroh_quic_forged_host_unauthorized_and_instant_revocation_under_100ms() {
    let host_identity = DeviceIdentity::generate().expect("host identity");
    let client_a = DeviceIdentity::generate().expect("client A");
    let client_b = DeviceIdentity::generate().expect("client B");
    let rogue = DeviceIdentity::generate().expect("rogue client");

    let host_x_pub = host_identity.x25519_pubkey_bytes();
    let host_prefix = host_identity.target_key_prefix();
    let exec_count = Arc::new(AtomicU64::new(0));
    let exec_count_cl = Arc::clone(&exec_count);

    let on_command: HostCommandHandler = Arc::new(move |env| {
        let seq = exec_count_cl.fetch_add(1, Ordering::SeqCst) + 1;
        Ok((
            CommandAck {
                client_cmd_id: env.client_cmd_id,
                queued_offline: false,
                result_seq: Some(seq),
                already_consumed: false,
            },
            Vec::new(),
        ))
    });

    let host_state = Arc::new(HostEndpointState::new(
        "host-s33-quic",
        "MacBook-QUIC-S33",
        host_identity,
        default_caps(),
        on_command,
    ));
    host_state
        .set_authorized_clients([client_a.ed25519_pubkey_hex(), client_b.ed25519_pubkey_hex()])
        .await;

    let server = IrohQuicServer::bind(Arc::clone(&host_state))
        .await
        .expect("bind iroh QUIC server");
    let endpoint_addr = server.endpoint_addr();

    // 1. Unauthorized rogue client rejected with DeviceRevoked
    let rogue_env = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: "host-s33-quic".into(),
        client_pubkey_hex: rogue.ed25519_pubkey_hex(),
        issued_at_ms: 1_760_000_000_001,
        command: ClientCommand::RunHostDoctor,
        ed25519_sig_hex: None,
    };
    let rogue_err = cc_transport::quic::send_command_iroh_quic(
        endpoint_addr.clone(),
        &rogue,
        &host_x_pub,
        host_prefix,
        &rogue_env,
        WIRE_PROTOCOL_MAJOR,
        WIRE_PROTOCOL_MINOR,
        DEFAULT_QUIC_PROBE_TIMEOUT,
    )
    .await
    .expect_err("rogue QUIC client must be rejected");
    assert_eq!(rogue_err, TransportError::DeviceRevoked);

    // 2. Forged host_id rejected with FrameIntegrityFailed and 0 command execution
    let forged_host_env = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: "host-forged-quic".into(),
        client_pubkey_hex: client_a.ed25519_pubkey_hex(),
        issued_at_ms: 1_760_000_000_002,
        command: ClientCommand::RunHostDoctor,
        ed25519_sig_hex: None,
    };
    let forged_err = cc_transport::quic::send_command_iroh_quic(
        endpoint_addr.clone(),
        &client_a,
        &host_x_pub,
        host_prefix,
        &forged_host_env,
        WIRE_PROTOCOL_MAJOR,
        WIRE_PROTOCOL_MINOR,
        DEFAULT_QUIC_PROBE_TIMEOUT,
    )
    .await
    .expect_err("forged host_id must be rejected on QUIC");
    let expected_integrity_summary =
        AppError::from_code(ErrorCode::FrameIntegrityFailed, None, None).summary;
    assert_eq!(
        forged_err,
        TransportError::Protocol(expected_integrity_summary)
    );
    assert_eq!(exec_count.load(Ordering::SeqCst), 0);

    // 3. Active QUIC streams for client A and sibling client B; revoking A tears down A in < 100 ms
    let (tx_a, mut rx_a) = mpsc::unbounded_channel();
    let (route_tx_a, _route_rx_a) =
        watch::channel(RouteState::initial("host-s33-quic", "MacBook-QUIC-S33"));
    let (_seq_a, handle_a) = cc_transport::quic::stream_events_iroh_quic(
        endpoint_addr.clone(),
        RouteTier::Tier1LanQuic,
        &client_a,
        &host_x_pub,
        0,
        WIRE_PROTOCOL_MAJOR,
        WIRE_PROTOCOL_MINOR,
        DEFAULT_QUIC_PROBE_TIMEOUT,
        tx_a,
        Arc::new(route_tx_a),
    )
    .await
    .expect("client A QUIC stream open");

    let (tx_b, mut rx_b) = mpsc::unbounded_channel();
    let (route_tx_b, _route_rx_b) =
        watch::channel(RouteState::initial("host-s33-quic", "MacBook-QUIC-S33"));
    let (_seq_b, handle_b) = cc_transport::quic::stream_events_iroh_quic(
        endpoint_addr.clone(),
        RouteTier::Tier1LanQuic,
        &client_b,
        &host_x_pub,
        0,
        WIRE_PROTOCOL_MAJOR,
        WIRE_PROTOCOL_MINOR,
        DEFAULT_QUIC_PROBE_TIMEOUT,
        tx_b,
        Arc::new(route_tx_b),
    )
    .await
    .expect("client B QUIC stream open");

    host_state
        .push_event(EventEnvelope {
            host_id: "host-s33-quic".into(),
            event_seq: 1,
            project_id: None,
            task_id: None,
            session_id: None,
            ts_ms: 1_760_000_000_030,
            causality_cmd_id: None,
            event: DomainEvent::MessageDelta {
                text: "quic-pre-revoke".into(),
            },
        })
        .await;
    assert_eq!(
        tokio::time::timeout(Duration::from_millis(300), rx_a.recv())
            .await
            .expect("rx_a timeout")
            .expect("rx_a ev")
            .event_seq,
        1
    );
    assert_eq!(
        tokio::time::timeout(Duration::from_millis(300), rx_b.recv())
            .await
            .expect("rx_b timeout")
            .expect("rx_b ev")
            .event_seq,
        1
    );

    let revoke_t0 = Instant::now();
    host_state
        .push_event(EventEnvelope {
            host_id: "host-s33-quic".into(),
            event_seq: 2,
            project_id: None,
            task_id: None,
            session_id: None,
            ts_ms: 1_760_000_000_040,
            causality_cmd_id: None,
            event: DomainEvent::AuthorizedClientUpdated {
                client_pubkey_hex: client_a.ed25519_pubkey_hex(),
                device_alias: "Revoked QUIC Client A".into(),
                client_form: ClientForm::DesktopNative,
                revoked: true,
            },
        })
        .await;

    let close_res = tokio::time::timeout(Duration::from_millis(100), handle_a).await;
    let close_elapsed = revoke_t0.elapsed();
    assert!(
        close_res.is_ok(),
        "revoked client A QUIC stream MUST terminate within 100 ms (elapsed={close_elapsed:?})"
    );
    assert!(
        close_elapsed < Duration::from_millis(100),
        "revoked client A QUIC teardown exceeded 100 ms SLA: {close_elapsed:?}"
    );

    // Sibling authorized client B remains alive on QUIC
    host_state
        .push_event(EventEnvelope {
            host_id: "host-s33-quic".into(),
            event_seq: 3,
            project_id: None,
            task_id: None,
            session_id: None,
            ts_ms: 1_760_000_000_050,
            causality_cmd_id: None,
            event: DomainEvent::MessageDelta {
                text: "quic-sibling-b-alive".into(),
            },
        })
        .await;
    let mut saw_seq3 = false;
    for _ in 0..3 {
        if let Ok(Some(ev)) = tokio::time::timeout(Duration::from_millis(200), rx_b.recv()).await
            && ev.event_seq == 3
        {
            saw_seq3 = true;
            break;
        }
    }
    assert!(
        saw_seq3,
        "sibling authorized client B must keep receiving live QUIC events"
    );

    handle_b.abort();
    server.shutdown().await;
}

#[tokio::test]
async fn s33_str0m_webrtc_lan_revocation_disconnects_and_rejects_forged_prefix() {
    let host_identity = DeviceIdentity::generate().expect("host identity");
    let client_a = DeviceIdentity::generate().expect("client A");
    let client_b = DeviceIdentity::generate().expect("client B");
    let prefix = host_identity.target_key_prefix();
    let session_key = [0x77u8; 32];
    let exec_count = Arc::new(AtomicU64::new(0));
    let exec_count_cl = Arc::clone(&exec_count);

    let on_command: HostCommandHandler = Arc::new(move |env| {
        let seq = exec_count_cl.fetch_add(1, Ordering::SeqCst) + 1;
        Ok((
            CommandAck {
                client_cmd_id: env.client_cmd_id,
                queued_offline: false,
                result_seq: Some(seq),
                already_consumed: false,
            },
            Vec::new(),
        ))
    });

    let host_state = Arc::new(HostEndpointState::new(
        "host-s33-lan",
        "MacBook-LAN",
        host_identity,
        default_caps(),
        on_command,
    ));
    host_state
        .set_authorized_clients([client_a.ed25519_pubkey_hex(), client_b.ed25519_pubkey_hex()])
        .await;

    let bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
    let host_server = Str0mLanHostServer::new(bind_addr);
    let host_handle_slot: Arc<Mutex<Option<Str0mLanSessionHandle>>> = Arc::new(Mutex::new(None));

    let hs_sig = Arc::clone(&host_state);
    let slot_sig = Arc::clone(&host_handle_slot);
    let srv_sig = host_server.clone();
    let client_a_pk = client_a.ed25519_pubkey_hex();
    let (client_session, _rtt_us) = Str0mLanClientSession::connect_with_signaling(
        bind_addr,
        session_key,
        prefix,
        DEFAULT_WEBRTC_LAN_PROBE_BUDGET,
        |offer| {
            let srv = srv_sig.clone();
            let state = Arc::clone(&hs_sig);
            let slot = Arc::clone(&slot_sig);
            let pk = client_a_pk.clone();
            async move {
                let (answer, handle) = srv
                    .accept_authenticated_offer_for_client(offer, session_key, prefix, state, Some(pk))
                    .await?;
                *slot.lock().await = Some(handle);
                Ok(answer)
            }
        },
    )
    .await
    .expect("str0m handshake completes");

    // 1. Forged target_key_prefix frame injected over UDP DataChannel is rejected & counted
    let mut wrong_prefix = prefix;
    wrong_prefix[0] ^= 0xFF;
    let mut forged_cipher = SessionCipher::from_raw_key(session_key, SessionRole::Client);
    let forged_wf = forged_cipher
        .seal_frame(StreamKind::Rpc, wrong_prefix, 99, b"forged", false)
        .expect("seal forged prefix frame");
    let forged_wire = forged_wf.encode_wire().expect("encode forged");
    client_session
        .send_raw_datachannel_bytes(forged_wire)
        .await
        .expect("send forged raw bytes");
    let _ = client_session.ping().await.expect("session healthy before revoke");
    {
        let guard = host_handle_slot.lock().await;
        let handle = guard.as_ref().expect("host handle");
        assert!(
            handle.rejected_tampered_frames() >= 1,
            "forged target_key_prefix frame must be rejected by str0m host"
        );
    }

    // 1b. Forged ClientCommandEnvelope.host_id rejected with FrameIntegrityFailed (0 execution)
    let forged_host_err = client_session
        .send_command(ClientCommandEnvelope {
            client_cmd_id: Uuid::now_v7(),
            host_id: "host-forged-lan".into(),
            client_pubkey_hex: client_a.ed25519_pubkey_hex(),
            issued_at_ms: 1_760_000_000_010,
            command: ClientCommand::RunHostDoctor,
            ed25519_sig_hex: None,
        })
        .await
        .expect_err("forged host_id must be rejected on str0m LAN");
    let expected_integrity_summary =
        AppError::from_code(ErrorCode::FrameIntegrityFailed, None, None).summary;
    assert_eq!(
        forged_host_err,
        TransportError::Protocol(expected_integrity_summary)
    );

    // 1c. Spoofed client_pubkey_hex (client_b inside client_a's bound LAN session) rejected with DeviceRevoked
    let spoofed_pk_err = client_session
        .send_command(ClientCommandEnvelope {
            client_cmd_id: Uuid::now_v7(),
            host_id: "host-s33-lan".into(),
            client_pubkey_hex: client_b.ed25519_pubkey_hex(),
            issued_at_ms: 1_760_000_000_015,
            command: ClientCommand::RunHostDoctor,
            ed25519_sig_hex: None,
        })
        .await
        .expect_err("spoofed client_pubkey_hex must be rejected on str0m LAN");
    assert_eq!(spoofed_pk_err, TransportError::DeviceRevoked);
    assert_eq!(exec_count.load(Ordering::SeqCst), 0);

    // 2. Revoking client A tears down the Host str0m session loop in strictly < 100 ms
    let revoke_t0 = Instant::now();
    host_state.revoke_client(&client_a.ed25519_pubkey_hex()).await;
    let mut host_torn_down = false;
    while revoke_t0.elapsed() < Duration::from_millis(100) {
        let probe_ev = EventEnvelope {
            host_id: "host-s33-lan".into(),
            event_seq: 99,
            project_id: None,
            task_id: None,
            session_id: None,
            ts_ms: 1_760_000_000_099,
            causality_cmd_id: None,
            event: DomainEvent::MessageDelta {
                text: "post-revoke-probe".into(),
            },
        };
        let guard = host_handle_slot.lock().await;
        let handle = guard.as_ref().expect("host handle");
        if matches!(handle.push_event(probe_ev), Err(TransportError::HostOffline(_))) {
            host_torn_down = true;
            break;
        }
        drop(guard);
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    let teardown_elapsed = revoke_t0.elapsed();
    assert!(
        host_torn_down && teardown_elapsed < Duration::from_millis(100),
        "revoked str0m host session MUST tear down in < 100 ms (torn_down={host_torn_down}, elapsed={teardown_elapsed:?})"
    );

    // New offer from revoked client A is immediately rejected with DeviceRevoked
    let hs_sig2 = Arc::clone(&host_state);
    let srv_sig2 = host_server.clone();
    let reject_err = Str0mLanClientSession::connect_with_signaling(
        bind_addr,
        session_key,
        prefix,
        DEFAULT_WEBRTC_LAN_PROBE_BUDGET,
        |offer| {
            let srv = srv_sig2.clone();
            let state = Arc::clone(&hs_sig2);
            let pk = client_a_pk.clone();
            async move {
                let (answer, _handle) = srv
                    .accept_authenticated_offer_for_client(offer, session_key, prefix, state, Some(pk))
                    .await?;
                Ok(answer)
            }
        },
    )
    .await
    .err()
    .expect("revoked client offer must be rejected");
    assert_eq!(reject_err, TransportError::DeviceRevoked);

    drop(client_session);
    drop(host_handle_slot);
}
