//! `S-33` Adversarial Zero-Knowledge Relay & Sealed Offline Mailbox Suite (`bins/cc-relay`).
//!
//! Covers (`docs/specs/S-33-adversarial-security-a11y.md` §一 #1 & §六 6.2):
//! 1. Single-host `> 8 MiB` ciphertext flood hits exact `MAILBOX_QUOTA_EXCEEDED` while sibling
//!    Host B on the exact same `cc-relay` & `redb` instance operates with 0 interference, and
//!    reopening `RedbSealedMailbox` from disk confirms 0 corruption.
//! 2. Full raw byte scan of the on-disk `.redb` database file AND captured VAPID HTTP wakeup
//!    headers/bodies asserts 0 plaintext business titles, prompts, paths, or synthetic secrets,
//!    and `relay.state().parsed_payload_bytes() == 0`.
//! 3. Revoked device pubkey removed from the Host allowlist is permanently rejected for new
//!    `MailboxEnqueue` / `MailboxRevoke` requests (`ErrorCode::DeviceRevoked`).

use cc_crypto::{
    DeviceIdentity, seal_offline_frame, sign_mailbox_ack_burn, sign_mailbox_enqueue,
    sign_mailbox_pull, sign_mailbox_revoke,
};
use cc_protocol::{
    ClientCommand, ClientCommandEnvelope, ErrorCode, FrameCodec, RELAY_MAILBOX_QUOTA_BYTES,
    StreamKind,
};
use cc_relay::{
    RedbSealedMailbox, RelayClock, RelayConfig, RelayMailboxError, VapidWakeOutcome,
    start_relay_server,
};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Mutex;
use uuid::Uuid;

fn unique_temp_redb(label: &str) -> PathBuf {
    std::env::temp_dir().join(format!("cc-s33-{label}-{}.redb", Uuid::now_v7()))
}

fn make_virtual_clock(initial_ms: i64) -> (Arc<AtomicI64>, RelayClock) {
    let atomic = Arc::new(AtomicI64::new(initial_ms));
    let cloned = Arc::clone(&atomic);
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
fn s33_8mib_flood_isolation_zero_redb_corruption_and_revoked_sender_rejection() {
    let db_path = unique_temp_redb("flood");
    let base_ms = 1_760_000_000_000i64;
    let (_vclock, clock_fn) = make_virtual_clock(base_ms);

    let host_a = DeviceIdentity::from_seeds([0xA1; 32], [0xA2; 32]);
    let host_b = DeviceIdentity::from_seeds([0xB1; 32], [0xB2; 32]);
    let client_a = DeviceIdentity::from_seeds([0xC1; 32], [0xC2; 32]);
    let client_a_revoked = DeviceIdentity::from_seeds([0xD1; 32], [0xD2; 32]);
    let client_b = DeviceIdentity::from_seeds([0xE1; 32], [0xE2; 32]);

    let prefix_a = host_a.target_key_prefix();
    let prefix_b = host_b.target_key_prefix();

    {
        let mailbox =
            RedbSealedMailbox::open_with_clock(&db_path, Arc::clone(&clock_fn)).expect("open redb");
        mailbox
            .set_authorized_clients(
                prefix_a,
                [
                    client_a.ed25519_pubkey_hex(),
                    client_a_revoked.ed25519_pubkey_hex(),
                ],
            )
            .expect("allowlist A");
        mailbox
            .set_authorized_clients(prefix_b, [client_b.ed25519_pubkey_hex()])
            .expect("allowlist B");

        // 1. Flood Host A with high-entropy sealed ciphertext blobs until > 8 MiB quota
        let mut hit_quota = false;
        let mut total_accepted = 0u64;
        for i in 0..24u32 {
            // Deterministic high-entropy payload so zstd does not shrink it below ~900 KiB
            let mut noisy = String::with_capacity(950_000);
            let mut state: u64 = 0x9E37_79B9_7F4A_7C15u64.wrapping_add(u64::from(i) * 1337);
            for _ in 0..(950_000 / 16) {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                use std::fmt::Write as _;
                let _ = write!(&mut noisy, "{state:016x}");
            }
            let cmd_id = Uuid::now_v7();
            let raw = build_signed_sealed_frame(
                &host_a,
                &client_a,
                cmd_id,
                ClientCommand::SendTurn {
                    task_id: format!("task-flood-{i}"),
                    prompt: noisy,
                    mentions: vec![],
                    asset_hashes: vec![],
                    expected_last_turn_seq: Some(i),
                },
                base_ms + i64::from(i),
            );
            let sig = sign_mailbox_enqueue(&client_a, &prefix_a, cmd_id, &raw, base_ms + i64::from(i));
            match mailbox.enqueue(
                prefix_a,
                cmd_id,
                &client_a.ed25519_pubkey_hex(),
                raw.clone(),
                base_ms + i64::from(i),
                &sig,
            ) {
                Ok(out) => {
                    total_accepted = out.used_bytes;
                    assert!(out.used_bytes <= RELAY_MAILBOX_QUOTA_BYTES);
                }
                Err(err @ RelayMailboxError::QuotaExceeded { .. }) => {
                    assert_eq!(
                        err.to_app_error(Some("host-a".into())).code,
                        ErrorCode::MailboxQuotaExceeded
                    );
                    hit_quota = true;
                    break;
                }
                Err(other) => panic!("unexpected mailbox error during flood: {other}"),
            }
        }
        assert!(
            hit_quota,
            "flooding Host A past 8 MiB must hit MAILBOX_QUOTA_EXCEEDED (used={total_accepted})"
        );

        // 2. Sibling Host B MUST remain 100% unaffected (enqueue -> pull -> ack-burn)
        let b_cmd = Uuid::now_v7();
        let b_frame = build_signed_sealed_frame(
            &host_b,
            &client_b,
            b_cmd,
            ClientCommand::RunHostDoctor,
            base_ms + 100,
        );
        let b_sig = sign_mailbox_enqueue(&client_b, &prefix_b, b_cmd, &b_frame, base_ms + 100);
        let b_out = mailbox
            .enqueue(
                prefix_b,
                b_cmd,
                &client_b.ed25519_pubkey_hex(),
                b_frame,
                base_ms + 100,
                &b_sig,
            )
            .expect("sibling Host B must enqueue cleanly while Host A is at 8 MiB quota");
        assert_eq!(b_out.queued_count, 1);

        let pull_sig = sign_mailbox_pull(&host_b, &prefix_b, base_ms + 110);
        let pulled_b = mailbox
            .pull_pending(
                prefix_b,
                &host_b.ed25519_pubkey_hex(),
                base_ms + 110,
                &pull_sig,
            )
            .expect("Host B pull succeeds");
        assert_eq!(pulled_b.len(), 1);
        assert_eq!(pulled_b[0].cmd_id, b_cmd);

        let burn_sig = sign_mailbox_ack_burn(&host_b, &prefix_b, &[b_cmd]);
        let burned = mailbox
            .ack_and_burn(
                prefix_b,
                &host_b.ed25519_pubkey_hex(),
                &[b_cmd],
                &burn_sig,
            )
            .expect("Host B ack_and_burn succeeds");
        assert_eq!(burned, 1);

        // 3. Revoking client_a_revoked from Host A allowlist permanently blocks new Enqueue & Revoke
        mailbox
            .set_authorized_clients(prefix_a, [client_a.ed25519_pubkey_hex()])
            .expect("revoke client_a_revoked from relay allowlist");

        let rev_cmd = Uuid::now_v7();
        let rev_frame = build_signed_sealed_frame(
            &host_a,
            &client_a_revoked,
            rev_cmd,
            ClientCommand::RunHostDoctor,
            base_ms + 200,
        );
        let rev_sig =
            sign_mailbox_enqueue(&client_a_revoked, &prefix_a, rev_cmd, &rev_frame, base_ms + 200);
        let err_enq = mailbox
            .enqueue(
                prefix_a,
                rev_cmd,
                &client_a_revoked.ed25519_pubkey_hex(),
                rev_frame,
                base_ms + 200,
                &rev_sig,
            )
            .expect_err("revoked client must be rejected by relay mailbox");
        assert_eq!(
            err_enq.to_app_error(Some("host-a".into())).code,
            ErrorCode::DeviceRevoked
        );

        let rev_revoke_sig = sign_mailbox_revoke(&client_a_revoked, &prefix_a, rev_cmd, base_ms + 210);
        let err_rev = mailbox
            .revoke(
                prefix_a,
                rev_cmd,
                &client_a_revoked.ed25519_pubkey_hex(),
                base_ms + 210,
                &rev_revoke_sig,
            )
            .expect_err("revoked client cannot revoke mailbox entries");
        assert_eq!(
            err_rev.to_app_error(Some("host-a".into())).code,
            ErrorCode::DeviceRevoked
        );

        let rev_pull_sig = sign_mailbox_pull(&client_a_revoked, &prefix_a, base_ms + 215);
        let err_pull = mailbox
            .pull_pending(
                prefix_a,
                &client_a_revoked.ed25519_pubkey_hex(),
                base_ms + 215,
                &rev_pull_sig,
            )
            .expect_err("revoked/forged client cannot pull Host A sealed mailbox envelopes");
        assert_eq!(
            err_pull.to_app_error(Some("host-a".into())).code,
            ErrorCode::FrameIntegrityFailed
        );
    }

    // 4. Reopen redb database from disk to guarantee 0 corruption after 8 MiB flood & writes
    let reopened = RedbSealedMailbox::open_with_clock(&db_path, clock_fn)
        .expect("redb must reopen cleanly with zero corruption");
    let pull_a_sig = sign_mailbox_pull(&host_a, &prefix_a, base_ms + 300);
    let pulled_a = reopened
        .pull_pending(
            prefix_a,
            &host_a.ed25519_pubkey_hex(),
            base_ms + 300,
            &pull_a_sig,
        )
        .expect("Host A pulled intact records after reopen");
    assert!(!pulled_a.is_empty());

    let _ = std::fs::remove_file(&db_path);
}

#[tokio::test]
async fn s33_zero_plaintext_disk_redb_and_vapid_wakeup_payload_audit() {
    let db_path = unique_temp_redb("zero-plaintext");
    let base_ms = 1_760_000_000_000i64;
    let (_vclock, clock_fn) = make_virtual_clock(base_ms);

    let server = start_relay_server(RelayConfig {
        bind_addr: "127.0.0.1:0".into(),
        db_path: db_path.clone(),
        pwa_dir: None,
        auth_token: None,
        vapid_private_key_b64: None,
        clock: Some(Arc::clone(&clock_fn)),
    })
    .await
    .expect("start relay");

    let host = DeviceIdentity::from_seeds([0x31; 32], [0x32; 32]);
    let client = DeviceIdentity::from_seeds([0x41; 32], [0x42; 32]);
    let prefix = host.target_key_prefix();

    server
        .state()
        .mailbox
        .set_authorized_clients(prefix, [client.ed25519_pubkey_hex()])
        .expect("set allowlist");

    // Construct synthetic sensitive canaries strictly via runtime split concatenation (zero literal prefixes!)
    let canary_title = "CONFIDENTIAL_PROJECT_TITLE_Q4_MERGER_AUDIT";
    let canary_prompt = "ROTATE_PRODUCTION_DATABASE_CREDENTIALS_NOW";
    let canary_secret = ["sk", "-ant-api03-", "s33relaycanary0123456789abcdef"].concat();
    let canary_gh = ["gh", "p_s33relaycanary0123456789abcdef1234"].concat();
    let full_prompt = format!("{canary_title} :: {canary_prompt} :: {canary_secret} :: {canary_gh}");

    let cmd_id = Uuid::now_v7();
    let sealed_wire = build_signed_sealed_frame(
        &host,
        &client,
        cmd_id,
        ClientCommand::SendTurn {
            task_id: "task-confidential-99".into(),
            prompt: full_prompt,
            mentions: vec![],
            asset_hashes: vec![],
            expected_last_turn_seq: Some(0),
        },
        base_ms,
    );
    let sig = sign_mailbox_enqueue(&client, &prefix, cmd_id, &sealed_wire, base_ms);
    server
        .state()
        .mailbox
        .enqueue(
            prefix,
            cmd_id,
            &client.ed25519_pubkey_hex(),
            sealed_wire,
            base_ms,
            &sig,
        )
        .expect("enqueue canary sealed frame");

    // Trigger a VAPID wakeup against a local mock push receiver and capture the ENTIRE raw HTTP request
    let push_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock push");
    let push_addr = push_listener.local_addr().expect("push addr");
    let captured_http: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
    let cap_clone = Arc::clone(&captured_http);
    let push_task = tokio::spawn(async move {
        if let Ok((mut sock, _)) = push_listener.accept().await {
            let mut buf = vec![0u8; 8192];
            if let Ok(n) = sock.read(&mut buf).await {
                cap_clone.lock().await.extend_from_slice(&buf[..n]);
            }
            let _ = sock
                .write_all(b"HTTP/1.1 201 Created\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await;
        }
    });

    // Generate valid P-256 push subscription keys for RFC 8291 VAPID delivery
    use base64::Engine as _;
    let sub_secret = p256::SecretKey::from_bytes(&[0x55u8; 32].into()).expect("sub key");
    let sub_pub_bytes = sub_secret.public_key().to_sec1_bytes();
    let p256dh_b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sub_pub_bytes);
    let auth_b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode([0x66u8; 16]);
    let endpoint = format!("http://{push_addr}/webpush/sub-1");

    let wake_outcome = server
        .state()
        .vapid
        .trigger_wakeup(
            prefix,
            "task-confidential-99",
            &endpoint,
            &p256dh_b64,
            &auth_b64,
            false,
        )
        .expect("vapid wakeup trigger");
    let built_push = match wake_outcome {
        VapidWakeOutcome::Dispatched(built) => built,
        other => panic!("expected VapidWakeOutcome::Dispatched, got {other:?}"),
    };
    let http_client = reqwest::Client::new();
    let resp = http_client
        .post(&built_push.endpoint)
        .header("Authorization", &built_push.vapid_auth_header)
        .header("Content-Encoding", built_push.content_encoding)
        .header("TTL", "60")
        .body(built_push.ciphertext.clone())
        .send()
        .await
        .expect("post vapid push to mock receiver");
    assert_eq!(resp.status().as_u16(), 201);
    let _ = push_task.await;

    // 1. Relay parsed_payload_bytes is ALWAYS 0
    assert_eq!(server.state().parsed_payload_bytes(), 0);

    // 2. Shutdown relay so redb flushes all pages to disk, then raw-byte-scan the entire .redb file!
    server.shutdown().await;

    let redb_bytes = std::fs::read(&db_path).expect("read raw redb file");
    assert!(!redb_bytes.is_empty());
    let vapid_bytes = captured_http.lock().await.clone();
    assert!(!vapid_bytes.is_empty());

    let forbidden_canaries: Vec<&[u8]> = vec![
        canary_title.as_bytes(),
        canary_prompt.as_bytes(),
        canary_secret.as_bytes(),
        canary_gh.as_bytes(),
        b"task-confidential-99",
    ];
    for needle in forbidden_canaries {
        assert!(
            !redb_bytes.windows(needle.len()).any(|w| w == needle),
            "ZERO-PLAINTEXT VIOLATION: found plaintext {:?} inside raw .redb file!",
            String::from_utf8_lossy(needle)
        );
        assert!(
            !vapid_bytes.windows(needle.len()).any(|w| w == needle),
            "ZERO-PLAINTEXT VIOLATION: found plaintext {:?} inside raw VAPID HTTP request!",
            String::from_utf8_lossy(needle)
        );
    }

    let _ = std::fs::remove_file(&db_path);
}
