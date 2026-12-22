use cc_crypto::{
    DeviceIdentity, open_offline_frame, seal_offline_frame, sign_mailbox_ack_burn,
    sign_mailbox_enqueue, sign_mailbox_pull, sign_mailbox_revoke, sign_relay_host_register,
    verify_command_envelope,
};
use cc_protocol::{
    ClientCommand, ClientCommandEnvelope, ErrorCode, FrameCodec, RELAY_MAILBOX_QUOTA_BYTES,
    RELAY_MAILBOX_TTL_MS, RelayPacket, RoutingHeader, StreamKind,
};
use cc_relay::{
    MailboxRevokeOutcome, RedbSealedMailbox, RelayClock, RelayConfig, RelayMailboxError,
    VapidWakeOutcome, VapidWakeupCoalescer, decrypt_rfc8291_aes128gcm, is_in_dnd_window,
    start_relay_server, verify_vapid_auth_header,
};
use futures_util::{SinkExt, StreamExt};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{connect_async, tungstenite::Message};
use uuid::Uuid;

fn unique_temp_path(label: &str, ext: &str) -> PathBuf {
    std::env::temp_dir().join(format!("cc-s05-{label}-{}.{ext}", Uuid::now_v7()))
}

fn make_virtual_clock(initial_ms: i64) -> (Arc<AtomicI64>, RelayClock) {
    let atomic = Arc::new(AtomicI64::new(initial_ms));
    let cloned = atomic.clone();
    let clock: RelayClock = Arc::new(move || cloned.load(Ordering::SeqCst));
    (atomic, clock)
}

fn build_signed_sealed_frame(
    host: &DeviceIdentity,
    client: &DeviceIdentity,
    cmd_id: Uuid,
    command: ClientCommand,
    now_ms: i64,
) -> Vec<u8> {
    let mut env = ClientCommandEnvelope {
        client_cmd_id: cmd_id,
        host_id: host.ed25519_pubkey_hex(),
        client_pubkey_hex: client.ed25519_pubkey_hex(),
        issued_at_ms: now_ms,
        command,
        ed25519_sig_hex: None,
    };
    client.sign_command_envelope(&mut env).expect("sign cmd");
    let (payload, compressed) = FrameCodec::encode_named(&env).expect("encode cmd");
    let frame = seal_offline_frame(
        &host.x25519_pubkey_bytes(),
        host.target_key_prefix(),
        StreamKind::Rpc,
        1,
        &payload,
        compressed,
    )
    .expect("seal offline");
    frame.encode_wire().expect("encode wire")
}

#[test]
fn redb_mailbox_enforces_8mib_quota_server_clock_ttl_skew_guard_zero_plaintext_and_ack_burn() {
    let db_path = unique_temp_path("mailbox", "redb");
    let base_ms = 1_760_000_000_000i64;
    let (vclock, clock_fn) = make_virtual_clock(base_ms);
    let mailbox = RedbSealedMailbox::open_with_clock(&db_path, clock_fn).expect("open redb mailbox");
    let host = DeviceIdentity::from_seeds([0x11; 32], [0x12; 32]);
    let client = DeviceIdentity::from_seeds([0x21; 32], [0x22; 32]);
    let prefix = host.target_key_prefix();

    mailbox
        .set_authorized_clients(prefix, [client.ed25519_pubkey_hex()])
        .expect("set allowlist");

    let secret_marker = "TOP_SECRET_OFFLINE_PROMPT_ZERO_KNOWLEDGE_AUDIT_9981";
    let cmd1 = Uuid::now_v7();
    let cmd2 = Uuid::now_v7();
    let frame1 = build_signed_sealed_frame(
        &host,
        &client,
        cmd1,
        ClientCommand::SendTurn {
            task_id: "task-1".into(),
            prompt: "cmd to revoke before host wakes".into(),
            mentions: vec![],
            asset_hashes: vec![],
            expected_last_turn_seq: Some(1),
        },
        base_ms,
    );
    let frame2 = build_signed_sealed_frame(
        &host,
        &client,
        cmd2,
        ClientCommand::SendTurn {
            task_id: "task-1".into(),
            prompt: secret_marker.into(),
            mentions: vec![],
            asset_hashes: vec![],
            expected_last_turn_seq: Some(2),
        },
        base_ms + 10,
    );

    let sig1 = sign_mailbox_enqueue(&client, &prefix, cmd1, &frame1, base_ms);
    let out1 = mailbox
        .enqueue(prefix, cmd1, &client.ed25519_pubkey_hex(), frame1.clone(), base_ms, &sig1)
        .expect("enqueue cmd1");
    assert_eq!(out1.queued_count, 1);
    assert!(!out1.duplicate);

    // Idempotent duplicate enqueue does not double-count quota
    let dup = mailbox
        .enqueue(prefix, cmd1, &client.ed25519_pubkey_hex(), frame1, base_ms, &sig1)
        .expect("idempotent duplicate");
    assert!(dup.duplicate);
    assert_eq!(dup.queued_count, 1);

    let sig2 = sign_mailbox_enqueue(&client, &prefix, cmd2, &frame2, base_ms + 10);
    let out2 = mailbox
        .enqueue(prefix, cmd2, &client.ed25519_pubkey_hex(), frame2, base_ms + 10, &sig2)
        .expect("enqueue cmd2");
    assert_eq!(out2.queued_count, 2);

    // 1. Forged future client timestamp (+8 days) MUST be rejected and CANNOT wipe existing records!
    let forged_future_ms = base_ms + RELAY_MAILBOX_TTL_MS + 60_000;
    let forged_cmd = Uuid::now_v7();
    let forged_frame = build_signed_sealed_frame(
        &host,
        &client,
        forged_cmd,
        ClientCommand::RunHostDoctor,
        forged_future_ms,
    );
    let forged_sig = sign_mailbox_enqueue(&client, &prefix, forged_cmd, &forged_frame, forged_future_ms);
    let skew_err = mailbox
        .enqueue(
            prefix,
            forged_cmd,
            &client.ed25519_pubkey_hex(),
            forged_frame,
            forged_future_ms,
            &forged_sig,
        )
        .unwrap_err();
    assert!(matches!(skew_err, RelayMailboxError::SignatureInvalid(_)));
    assert_eq!(mailbox.stats_for_host(prefix).expect("stats intact").0, 2);

    // 2. Raw disk scan MUST contain zero plaintext bytes of the secret prompt!
    let raw_disk = std::fs::read(&db_path).expect("read raw redb file");
    assert!(
        !raw_disk
            .windows(secret_marker.len())
            .any(|w| w == secret_marker.as_bytes()),
        "redb file leaked plaintext bytes!"
    );

    // 3. 8 MiB quota enforcement: fill with three 3 MiB frames -> 3rd frame exceeds 8 MiB cap
    let quota_db = unique_temp_path("quota", "redb");
    let (_, quota_clock) = make_virtual_clock(base_ms);
    let quota_mb = RedbSealedMailbox::open_with_clock(&quota_db, quota_clock).expect("open quota mb");
    let chunk_3mib = vec![0xABu8; 3 * 1024 * 1024];
    for i in 0..3u64 {
        let cid = Uuid::now_v7();
        let sealed = seal_offline_frame(
            &host.x25519_pubkey_bytes(),
            prefix,
            StreamKind::Rpc,
            i + 1,
            &chunk_3mib,
            false,
        )
        .expect("seal 3mib")
        .encode_wire()
        .expect("encode 3mib");
        let sig = sign_mailbox_enqueue(&client, &prefix, cid, &sealed, base_ms + i as i64);
        let res = quota_mb.enqueue(
            prefix,
            cid,
            &client.ed25519_pubkey_hex(),
            sealed,
            base_ms + i as i64,
            &sig,
        );
        if i < 2 {
            assert!(res.is_ok(), "frame {i} should fit under 8 MiB");
        } else {
            let err = res.unwrap_err();
            assert!(matches!(
                err,
                RelayMailboxError::QuotaExceeded {
                    quota_bytes: RELAY_MAILBOX_QUOTA_BYTES,
                    ..
                }
            ));
            assert_eq!(err.to_app_error(None).code, ErrorCode::MailboxQuotaExceeded);
        }
    }

    // 4. Client signed revoke removes cmd1 cleanly
    let rev_sig = sign_mailbox_revoke(&client, &prefix, cmd1, base_ms + 20);
    let rev = mailbox
        .revoke(prefix, cmd1, &client.ed25519_pubkey_hex(), base_ms + 20, &rev_sig)
        .expect("revoke cmd1");
    assert!(matches!(rev, MailboxRevokeOutcome::Removed { .. }));

    // 5. Host pulls remaining cmd2, verifies & decrypts, then sends Ed25519-signed ACK to burn
    let pull_sig = sign_mailbox_pull(&host, &prefix, base_ms + 30);
    let pulled = mailbox
        .pull_pending(prefix, &host.ed25519_pubkey_hex(), base_ms + 30, &pull_sig)
        .expect("host pull");
    assert_eq!(pulled.len(), 1);
    assert_eq!(pulled[0].cmd_id, cmd2);

    let wf = cc_protocol::WireFrame::decode_wire(&pulled[0].raw_sealed_frame).expect("wire");
    let pt = open_offline_frame(&host.x25519_seed(), &wf).expect("decrypt");
    let decoded: ClientCommandEnvelope =
        FrameCodec::decode_named(&pt, wf.header.is_compressed()).expect("decode");
    verify_command_envelope(&decoded).expect("verify sig");

    let ack_sig = sign_mailbox_ack_burn(&host, &prefix, &[cmd2]);
    let burned = mailbox
        .ack_and_burn(prefix, &host.ed25519_pubkey_hex(), &[cmd2], &ack_sig)
        .expect("burn");
    assert_eq!(burned, 1);
    assert_eq!(mailbox.stats_for_host(prefix).expect("stats"), (0, 0));

    // 6. Client attempting to revoke cmd2 after Host burned it gets AlreadyConsumed (S-05 §4.2)
    let late_rev_sig = sign_mailbox_revoke(&client, &prefix, cmd2, base_ms + 40);
    let late_rev = mailbox
        .revoke(prefix, cmd2, &client.ed25519_pubkey_hex(), base_ms + 40, &late_rev_sig)
        .expect("late revoke");
    assert!(matches!(late_rev, MailboxRevokeOutcome::AlreadyConsumed { .. }));

    // 7. 7d TTL expiry pruning driven strictly by authoritative server clock
    let cmd3 = Uuid::now_v7();
    let frame3 = build_signed_sealed_frame(&host, &client, cmd3, ClientCommand::RunHostDoctor, base_ms);
    let sig3 = sign_mailbox_enqueue(&client, &prefix, cmd3, &frame3, base_ms);
    mailbox
        .enqueue(prefix, cmd3, &client.ed25519_pubkey_hex(), frame3, base_ms, &sig3)
        .expect("enqueue cmd3");

    let expired_at = base_ms + RELAY_MAILBOX_TTL_MS + 1;
    vclock.store(expired_at, Ordering::SeqCst);
    let pull_expired_sig = sign_mailbox_pull(&host, &prefix, expired_at);
    let after_ttl = mailbox
        .pull_pending(prefix, &host.ed25519_pubkey_hex(), expired_at, &pull_expired_sig)
        .expect("pull after server 7d ttl");
    assert!(after_ttl.is_empty());

    let _ = std::fs::remove_file(db_path);
    let _ = std::fs::remove_file(quota_db);
}

#[test]
fn vapid_coalesces_15s_bursts_respects_overnight_dnd_window_and_emits_zero_plaintext() {
    // 2025-10-15T12:00:00Z = 1_760_529_600_000 ms (UTC minute 720 = 12:00)
    let noon_utc_ms = 1_760_529_600_000i64;
    let (vclock, clock_fn) = make_virtual_clock(noon_utc_ms);
    let coalescer = VapidWakeupCoalescer::dev_default_with_clock(clock_fn);
    let prefix = [0x42u8; 16];
    let endpoint = "https://web.push.apple.com/QBSomeEndpointTokenForIOSHomeScreenPWA";

    let ua_secret_bytes = [0x33u8; 32];
    let ua_priv_b64 = base64::Engine::encode(
        &base64::engine::general_purpose::URL_SAFE_NO_PAD,
        ua_secret_bytes,
    );
    let ua_secret = p256::SecretKey::from_slice(&ua_secret_bytes).expect("ua secret");
    let ua_pub_b64 = base64::Engine::encode(
        &base64::engine::general_purpose::URL_SAFE_NO_PAD,
        p256::elliptic_curve::sec1::ToEncodedPoint::to_encoded_point(&ua_secret.public_key(), false)
            .as_bytes(),
    );
    let p256dh = ua_pub_b64.as_str();
    let auth = "sBXU5_tIYz-5w7G2B25BEw";

    // Overnight DND window 23:00..07:00 UTC (1380..420)
    assert!(is_in_dnd_window(23 * 60, 7 * 60, noon_utc_ms + 11 * 3_600_000 + 30 * 60_000)); // 23:30 UTC
    assert!(is_in_dnd_window(23 * 60, 7 * 60, noon_utc_ms - 10 * 3_600_000)); // 02:00 UTC
    assert!(!is_in_dnd_window(23 * 60, 7 * 60, noon_utc_ms)); // 12:00 UTC
    coalescer
        .set_host_dnd_window(prefix, Some((23 * 60, 7 * 60)))
        .expect("set dnd window");

    // 1. Explicit dnd_active flag suppresses pushes
    let dnd = coalescer
        .trigger_wakeup(prefix, "secret-task-auth-fix", endpoint, p256dh, auth, true)
        .expect("dnd check");
    assert_eq!(dnd, VapidWakeOutcome::SuppressedDnd);

    // 2. Host overnight DND schedule suppresses push at 02:00 UTC even with dnd_active = false
    vclock.store(noon_utc_ms - 10 * 3_600_000, Ordering::SeqCst);
    let dnd_sched = coalescer
        .trigger_wakeup(prefix, "secret-task-auth-fix", endpoint, p256dh, auth, false)
        .expect("dnd schedule check");
    assert_eq!(dnd_sched, VapidWakeOutcome::SuppressedDnd);

    // Move back to 12:00 UTC (outside DND)
    vclock.store(noon_utc_ms, Ordering::SeqCst);

    // 3. Burst of 10 rapid wakeups for the same task inside 15 s -> strictly 1 push dispatched!
    let mut dispatched = 0usize;
    let mut coalesced = 0usize;
    for i in 0..10i64 {
        vclock.store(noon_utc_ms + i * 1_000, Ordering::SeqCst);
        match coalescer
            .trigger_wakeup(prefix, "secret-task-auth-fix", endpoint, p256dh, auth, false)
            .expect("burst wakeup")
        {
            VapidWakeOutcome::Dispatched(push) => {
                dispatched += 1;
                assert!(push.ciphertext.len() <= 4096 && push.ciphertext.len() >= 100);
                assert!(
                    !push
                        .ciphertext
                        .windows(b"secret-task-auth-fix".len())
                        .any(|w| w == b"secret-task-auth-fix")
                );
                let claims = verify_vapid_auth_header(&push.vapid_auth_header)
                    .expect("valid ES256 VAPID JWT");
                assert_eq!(claims["aud"], "https://web.push.apple.com");
                let decrypted = decrypt_rfc8291_aes128gcm(&ua_priv_b64, auth, &push.ciphertext)
                    .expect("subscriber aes128gcm decrypt");
                let body: serde_json::Value =
                    serde_json::from_slice(&decrypted).expect("decrypted wakeup json");
                assert_eq!(body["v"], 2);
                assert_eq!(body["t"], "wake");
                assert!(!String::from_utf8_lossy(&decrypted).contains("secret-task-auth-fix"));
            }
            VapidWakeOutcome::Coalesced { .. } => coalesced += 1,
            VapidWakeOutcome::SuppressedDnd => panic!("unexpected DND at noon UTC"),
        }
    }
    assert_eq!(dispatched, 1);
    assert_eq!(coalesced, 9);

    // 4. Independent task in same 15 s window still dispatches immediately
    vclock.store(noon_utc_ms + 2_000, Ordering::SeqCst);
    let other_task = coalescer
        .trigger_wakeup(prefix, "other-task-billing", endpoint, p256dh, auth, false)
        .expect("other task");
    assert!(matches!(other_task, VapidWakeOutcome::Dispatched(_)));

    // 5. After 15 s server window elapses, next wakeup for original task dispatches again
    vclock.store(noon_utc_ms + 15_001, Ordering::SeqCst);
    let after_window = coalescer
        .trigger_wakeup(prefix, "secret-task-auth-fix", endpoint, p256dh, auth, false)
        .expect("after 15s window");
    assert!(matches!(after_window, VapidWakeOutcome::Dispatched(_)));
}

#[tokio::test]
async fn relay_embeds_iroh_relay_enforces_allowlist_and_delivers_real_http_vapid_post() {
    let db_path = unique_temp_path("srv", "redb");
    let pwa_dir = unique_temp_path("pwa", "dir");
    std::fs::create_dir_all(&pwa_dir).expect("mkdir pwa");
    std::fs::write(pwa_dir.join("index.html"), "<!doctype html><title>CC PWA</title>")
        .expect("write index");

    let base_ms = 1_760_529_600_000i64; // 12:00 UTC
    let (_vclock, clock_fn) = make_virtual_clock(base_ms);

    let relay = start_relay_server(RelayConfig {
        bind_addr: "127.0.0.1:0".into(),
        db_path: db_path.clone(),
        pwa_dir: Some(pwa_dir.clone()),
        auth_token: None,
        vapid_private_key_b64: None,
        clock: Some(clock_fn),
    })
    .await
    .expect("start relay");

    let http_get = |path: &str| {
        let addr = relay.addr();
        let req = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
        async move {
            let mut s = TcpStream::connect(addr).await.expect("connect http");
            s.write_all(req.as_bytes()).await.expect("write req");
            let mut resp = Vec::new();
            s.read_to_end(&mut resp).await.expect("read resp");
            String::from_utf8_lossy(&resp).into_owned()
        }
    };

    // 1. /healthz + static index.html + traversal block (403)
    let health = http_get("/healthz").await;
    assert!(health.starts_with("HTTP/1.1 200 OK"));
    assert!(health.contains("\"irohRelayEmbedded\":true"));
    let index = http_get("/").await;
    assert!(index.starts_with("HTTP/1.1 200 OK"));
    assert!(index.contains("CC PWA"));
    let traversal = http_get("/../../etc/passwd").await;
    assert!(traversal.starts_with("HTTP/1.1 403 Forbidden"));

    // 2. Embedded real `iroh-relay`: GET /ping -> 200 OK with CORS & WS upgrade on /relay negotiates `iroh-relay-v2`!
    let ping = http_get("/ping").await;
    assert!(ping.starts_with("HTTP/1.1 200 OK"), "unexpected /ping response: {ping}");
    assert!(ping.to_ascii_lowercase().contains("access-control-allow-origin: *"));

    let mut iroh_req = format!("ws://{}/relay", relay.addr())
        .into_client_request()
        .expect("iroh ws req");
    iroh_req.headers_mut().insert(
        "sec-websocket-protocol",
        tokio_tungstenite::tungstenite::http::HeaderValue::from_static("iroh-relay-v2"),
    );
    let (mut iroh_ws, iroh_resp) = connect_async(iroh_req).await.expect("connect embedded iroh-relay");
    assert_eq!(
        iroh_resp
            .headers()
            .get("sec-websocket-protocol")
            .and_then(|v| v.to_str().ok()),
        Some("iroh-relay-v2")
    );
    // Embedded iroh-relay server immediately sends a binary ServerChallenge frame
    let first_iroh_msg = tokio::time::timeout(Duration::from_secs(2), iroh_ws.next())
        .await
        .expect("iroh challenge timeout")
        .expect("iroh frame")
        .expect("iroh ws ok");
    assert!(matches!(first_iroh_msg, Message::Binary(b) if !b.is_empty()));
    let _ = iroh_ws.close(None).await;

    // 3. Host registers with authorized_client_pubkeys allowlist & publishes opaque WireFrame
    let host = DeviceIdentity::from_seeds([0x31; 32], [0x32; 32]);
    let allowed_client = DeviceIdentity::from_seeds([0x41; 32], [0x42; 32]);
    let revoked_client = DeviceIdentity::from_seeds([0x51; 32], [0x52; 32]);
    let prefix = host.target_key_prefix();

    let (mut host_ws, _) = connect_async(relay.ws_url()).await.expect("host ws");
    let reg_sig = sign_relay_host_register(&host, &prefix, base_ms);
    let reg_pkt = RelayPacket::RegisterHost {
        target_key_prefix: prefix,
        host_ed25519_pub_hex: host.ed25519_pubkey_hex(),
        ts_ms: base_ms,
        sig_hex: reg_sig,
        authorized_client_pubkeys: Some(vec![allowed_client.ed25519_pubkey_hex()]),
        dnd_window_utc: Some((23 * 60, 7 * 60)),
    };
    host_ws
        .send(Message::Binary(rmp_serde::to_vec_named(&reg_pkt).unwrap().into()))
        .await
        .unwrap();
    let ack: RelayPacket =
        rmp_serde::from_slice(&host_ws.next().await.unwrap().unwrap().into_data()).unwrap();
    assert!(matches!(ack, RelayPacket::RegisterHostAck { ok: true, .. }));

    // Unlisted/revoked client attempting MailboxEnqueue MUST be rejected with DeviceRevoked!
    let (mut bad_ws, _) = connect_async(relay.ws_url()).await.expect("bad client ws");
    let bad_cmd = Uuid::now_v7();
    let bad_frame = build_signed_sealed_frame(&host, &revoked_client, bad_cmd, ClientCommand::RunHostDoctor, base_ms);
    let bad_sig = sign_mailbox_enqueue(&revoked_client, &prefix, bad_cmd, &bad_frame, base_ms);
    bad_ws
        .send(Message::Binary(
            rmp_serde::to_vec_named(&RelayPacket::MailboxEnqueue {
                target_key_prefix: prefix,
                cmd_id: bad_cmd,
                sender_pubkey_hex: revoked_client.ed25519_pubkey_hex(),
                raw_sealed_frame: bad_frame,
                now_ms: base_ms,
                sig_hex: bad_sig,
            })
            .unwrap()
            .into(),
        ))
        .await
        .unwrap();
    let bad_ack: RelayPacket =
        rmp_serde::from_slice(&bad_ws.next().await.unwrap().unwrap().into_data()).unwrap();
    assert!(matches!(
        bad_ack,
        RelayPacket::MailboxEnqueueAck {
            ok: false,
            error: Some(err),
            ..
        } if err.code == ErrorCode::DeviceRevoked
    ));

    // Blind WireFrame forwarding checks
    let hdr = RoutingHeader::new(0, StreamKind::Event, prefix, 5, 16).unwrap();
    let wf = cc_protocol::WireFrame {
        header: hdr,
        nonce: [9u8; 12],
        ciphertext: vec![0xEE; 16],
    }
    .encode_wire()
    .unwrap();
    host_ws
        .send(Message::Binary(
            rmp_serde::to_vec_named(&RelayPacket::BlindWireFrame {
                raw_wire_frame: wf.clone(),
            })
            .unwrap()
            .into(),
        ))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(30)).await;

    let (mut client_ws, _) = connect_async(relay.ws_url()).await.expect("client ws");
    client_ws
        .send(Message::Binary(
            rmp_serde::to_vec_named(&RelayPacket::SubscribeClient {
                target_key_prefix: prefix,
                since_seq: 0,
            })
            .unwrap()
            .into(),
        ))
        .await
        .unwrap();
    let sub_ack: RelayPacket =
        rmp_serde::from_slice(&client_ws.next().await.unwrap().unwrap().into_data()).unwrap();
    assert!(matches!(
        sub_ack,
        RelayPacket::SubscribeClientAck {
            host_online: true,
            replayed_frames: 1,
            ..
        }
    ));
    let replayed: RelayPacket =
        rmp_serde::from_slice(&client_ws.next().await.unwrap().unwrap().into_data()).unwrap();
    assert_eq!(replayed, RelayPacket::BlindWireFrame { raw_wire_frame: wf });
    assert_eq!(relay.state().parsed_payload_bytes(), 0);
    assert!(relay.state().blind_frames_forwarded() >= 1);

    // 4. Real HTTP POST Web Push delivery with 15 s burst coalescing (even against forged client now_ms!)
    let push_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock push");
    let push_addr = push_listener.local_addr().expect("push addr");
    let received_posts = Arc::new(AtomicUsize::new(0));
    type PushCapture = Arc<Mutex<Option<(String, Vec<u8>)>>>;
    let last_push_capture: PushCapture = Arc::new(Mutex::new(None));
    let posts_c = received_posts.clone();
    let cap_c = last_push_capture.clone();
    let push_task = tokio::spawn(async move {
        while let Ok((mut conn, _)) = push_listener.accept().await {
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            let mut header_end = None;
            let mut content_len = 0usize;
            while let Ok(n) = conn.read(&mut chunk).await {
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
                if header_end.is_none()
                    && let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n")
                {
                    header_end = Some(pos + 4);
                    let hdr_str = String::from_utf8_lossy(&buf[..pos]);
                    for line in hdr_str.lines() {
                        if let Some((k, v)) = line.split_once(':')
                            && k.trim().eq_ignore_ascii_case("content-length")
                        {
                            content_len = v.trim().parse().unwrap_or(0);
                        }
                    }
                }
                if let Some(hend) = header_end
                    && buf.len() >= hend + content_len
                {
                    let headers = String::from_utf8_lossy(&buf[..hend]).into_owned();
                    let body = buf[hend..hend + content_len].to_vec();
                    posts_c.fetch_add(1, Ordering::SeqCst);
                    *cap_c.lock().await = Some((headers, body));
                    let _ = conn
                        .write_all(b"HTTP/1.1 201 Created\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                    break;
                }
            }
        }
    });

    let ua_secret_bytes = [0x37u8; 32];
    let ua_priv_b64 = base64::Engine::encode(
        &base64::engine::general_purpose::URL_SAFE_NO_PAD,
        ua_secret_bytes,
    );
    let ua_secret = p256::SecretKey::from_slice(&ua_secret_bytes).expect("ua secret");
    let ua_pub_b64 = base64::Engine::encode(
        &base64::engine::general_purpose::URL_SAFE_NO_PAD,
        p256::elliptic_curve::sec1::ToEncodedPoint::to_encoded_point(&ua_secret.public_key(), false)
            .as_bytes(),
    );
    let push_endpoint = format!("http://{push_addr}/wpush/ios-device-1");
    let push_auth = "sBXU5_tIYz-5w7G2B25BEw";

    for burst_idx in 0..5i64 {
        // Deliberately send forged client timestamps (+999s) — server clock must coalesce all 4 repeats!
        let trig = RelayPacket::VapidWakeTrigger {
            target_key_prefix: prefix,
            task_tag: "confidential-refactor-task".into(),
            subscription_endpoint: push_endpoint.clone(),
            subscription_p256dh: ua_pub_b64.clone(),
            subscription_auth: push_auth.into(),
            now_ms: base_ms + burst_idx * 999_000,
            dnd_active: false,
        };
        host_ws
            .send(Message::Binary(rmp_serde::to_vec_named(&trig).unwrap().into()))
            .await
            .unwrap();
        let resp: RelayPacket =
            rmp_serde::from_slice(&host_ws.next().await.unwrap().unwrap().into_data()).unwrap();
        if burst_idx == 0 {
            assert!(matches!(
                resp,
                RelayPacket::VapidWakeResp {
                    dispatched: true,
                    coalesced: false,
                    suppressed_dnd: false,
                    http_status: Some(201),
                    ciphertext_len,
                } if ciphertext_len >= 100
            ));
        } else {
            assert!(matches!(
                resp,
                RelayPacket::VapidWakeResp {
                    dispatched: false,
                    coalesced: true,
                    suppressed_dnd: false,
                    ..
                }
            ));
        }
    }

    assert_eq!(received_posts.load(Ordering::SeqCst), 1);
    let (headers, body) = last_push_capture
        .lock()
        .await
        .clone()
        .expect("captured real HTTP POST");
    let headers_lower = headers.to_ascii_lowercase();
    assert!(headers_lower.contains("content-encoding: aes128gcm"));
    assert!(headers_lower.contains("ttl: 60"));
    let auth_header_val = headers
        .lines()
        .find_map(|line| {
            let (k, v) = line.split_once(':')?;
            k.trim().eq_ignore_ascii_case("authorization").then(|| v.trim().to_owned())
        })
        .expect("authorization header");
    verify_vapid_auth_header(&auth_header_val).expect("verify delivered ES256 VAPID JWT");
    let decrypted =
        decrypt_rfc8291_aes128gcm(&ua_priv_b64, push_auth, &body).expect("decrypt delivered POST");
    assert!(!String::from_utf8_lossy(&decrypted).contains("confidential-refactor-task"));

    push_task.abort();
    relay.shutdown().await;
    let _ = std::fs::remove_file(db_path);
    let _ = std::fs::remove_dir_all(pwa_dir);
}

#[tokio::test]
async fn standalone_cc_relay_binary_stays_under_30mb_rss_with_10_concurrent_wss_streams() {
    let bin = env!("CARGO_BIN_EXE_cc-relay");
    let db_path = unique_temp_path("rss", "redb");

    let mut child = tokio::process::Command::new(bin)
        .args([
            "--bind",
            "127.0.0.1:0",
            "--db",
            db_path.to_str().unwrap(),
            "--print-ready-json",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn cc-relay binary");

    let stdout = child.stdout.take().expect("stdout");
    let mut lines = BufReader::new(stdout).lines();
    let ready_line = tokio::time::timeout(Duration::from_secs(5), lines.next_line())
        .await
        .expect("ready timeout")
        .expect("read ready")
        .expect("ready line");
    let parsed: serde_json::Value = serde_json::from_str(&ready_line).expect("ready json");
    let ws_url = parsed["wsUrl"].as_str().expect("wsUrl").to_owned();

    let pid = child.id().expect("child pid");
    let idle_rss_mib = read_rss_mib(pid);

    // Open 10 concurrent active binary WSS client streams subscribing to 10 Host prefixes
    let mut conns = Vec::with_capacity(10);
    for idx in 0..10u8 {
        let (mut ws, _) = connect_async(&ws_url).await.expect("connect stream");
        let pkt = RelayPacket::SubscribeClient {
            target_key_prefix: [idx + 1; 16],
            since_seq: 0,
        };
        ws.send(Message::Binary(rmp_serde::to_vec_named(&pkt).unwrap().into()))
            .await
            .unwrap();
        let _ = ws.next().await.expect("sub ack").expect("ok");
        conns.push(ws);
    }

    let t0 = Instant::now();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let active_rss_mib = read_rss_mib(pid);
    eprintln!(
        "[SR-02 cc-relay RSS] idle={idle_rss_mib:.2} MiB, 10_streams={active_rss_mib:.2} MiB (elapsed={:?})",
        t0.elapsed()
    );
    assert!(
        active_rss_mib > 0.0 && active_rss_mib < 30.0,
        "cc-relay 10-stream RSS {active_rss_mib:.2} MiB exceeded 30 MiB budget!"
    );

    drop(conns);
    let _ = child.kill().await;
    let _ = child.wait().await;
    let _ = std::fs::remove_file(db_path);
}

fn read_rss_mib(pid: u32) -> f64 {
    let out = Command::new("ps")
        .args(["-o", "rss=", "-p", &pid.to_string()])
        .output()
        .expect("ps rss");
    let kb: f64 = String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .unwrap_or(0.0);
    kb / 1024.0
}
