use cc_crypto::{
    DeviceIdentity, SessionCipher, SessionRole, derive_sas_6digit, seal_offline_frame,
};
use cc_db::{HostStore, SqliteHostStore};
use cc_engine::{
    HostPairingCoordinator, PAIRING_TTL_MS, PairingAuditEvent, PairingError, decode_pairing_uri,
    encode_pairing_uri, encode_qr_matrix, format_cli_pair_banner, normalize_short_code,
};
use cc_protocol::{
    ClientCommand, ClientCommandEnvelope, ClientForm, ErrorCode, FrameCodec,
    PairingHandshakeRequest, StreamKind,
};
use uuid::Uuid;

fn make_coordinator(seed_byte: u8) -> HostPairingCoordinator<SqliteHostStore> {
    let store = SqliteHostStore::open_in_memory("host-mac-01").expect("open mem host store");
    let host_id = DeviceIdentity::from_seeds([seed_byte; 32], [seed_byte.wrapping_add(1); 32]);
    HostPairingCoordinator::new("host-mac-01", "MacBook-Pro-M4", host_id, store)
}

#[test]
fn pairing_uri_roundtrip_version_guard_and_scannable_qr_matrix() {
    let coord = make_coordinator(0x11);
    let now = 1_760_000_000_000i64;
    let offer = coord
        .create_pairing_offer(
            now,
            Some("iroh-node-abc".into()),
            vec!["192.168.1.50:7443".into()],
            Some("wss://relay.example.com/ws".into()),
        )
        .expect("create offer");

    let uri = encode_pairing_uri(&offer);
    assert!(uri.starts_with("cc-agent://pair?v=2&"));
    let decoded = decode_pairing_uri(&uri).expect("decode URI");
    assert_eq!(decoded, offer);

    // v=1 must trigger ProtocolMajorMismatch
    let v1_uri = uri.replacen("v=2", "v=1", 1);
    let err = decode_pairing_uri(&v1_uri).unwrap_err();
    assert_eq!(
        err.to_app_error(None).code,
        ErrorCode::ProtocolMajorMismatch
    );

    // Fragment, duplicate query keys, empty lan entry, and all-zero keys must be rejected
    assert!(decode_pairing_uri(&format!("{uri}#frag")).is_err());
    assert!(decode_pairing_uri(&format!("{uri}&token=4K9M7P2X")).is_err());
    assert!(decode_pairing_uri(&format!("{uri},")).is_err());
    let zero_ek_uri = uri.replacen(&offer.host_ed25519_pub_hex, &"00".repeat(32), 1);
    assert!(decode_pairing_uri(&zero_ek_uri).is_err());

    // QR matrix encodes full PairingOfferV2 URI cleanly (incl. large v15..20 payloads) with 7x7 finders
    let matrix = encode_qr_matrix(uri.as_bytes()).expect("encode qr matrix");
    assert!((1..=20).contains(&matrix.version));
    assert!(matrix.get(0, 0) && matrix.get(3, 3) && matrix.get(6, 6));
    assert!(matrix.get(matrix.size - 1, 0) && matrix.get(0, matrix.size - 1));
    assert!(!matrix.get(matrix.size + 10, matrix.size + 10));

    let large_payload = vec![b'A'; 600];
    let large_qr = encode_qr_matrix(&large_payload).expect("encode 600-byte v17+ QR");
    assert!((15..=20).contains(&large_qr.version));

    let banner = format_cli_pair_banner(&offer);
    assert!(banner.contains("05:00"));
    assert!(banner.contains(&uri));
}

#[tokio::test]
async fn s04_happy_sas_consistency_and_host_confirmation_persists_authorized_client() {
    let coord = make_coordinator(0x21);
    let client_id = DeviceIdentity::from_seeds([0x41; 32], [0x42; 32]);
    let now = 1_760_000_000_000i64;

    let offer = coord
        .create_pairing_offer(now, None, vec![], None)
        .expect("create offer");

    // Client submits hyphenated lowercase short code -> normalized cleanly
    let formatted_input = format!(
        "{}-{}",
        offer.one_time_token[..4].to_ascii_lowercase(),
        offer.one_time_token[4..].to_ascii_lowercase()
    );
    assert_eq!(
        normalize_short_code(&formatted_input).unwrap(),
        offer.one_time_token
    );

    let challenge = coord
        .begin_handshake(
            PairingHandshakeRequest {
                pairing_slot_id: offer.pairing_slot_id.clone(),
                one_time_token: formatted_input,
                client_ed25519_pub_hex: client_id.ed25519_pubkey_hex(),
                client_x25519_pub_hex: client_id.x25519_pubkey_hex(),
                device_alias: "iPhone 16 Pro".into(),
                client_form: ClientForm::MobilePwa,
            },
            now + 10_000,
        )
        .expect("begin handshake");

    // Client computes SAS independently using Host's public keys from the offer
    let shared_client = client_id
        .diffie_hellman(&coord.identity().x25519_pubkey_bytes())
        .expect("client ecdh");
    let client_sas = derive_sas_6digit(
        &coord.identity().ed25519_pubkey_bytes(),
        &client_id.ed25519_pubkey_bytes(),
        &shared_client,
    )
    .expect("derive client sas");
    assert_eq!(challenge.sas_code, client_sas);
    assert_eq!(challenge.sas_code.len(), 6);

    // Not authorized BEFORE Host human confirms SAS
    assert!(
        !coord
            .store()
            .is_client_authorized(&client_id.ed25519_pubkey_hex())
            .await
            .unwrap()
    );

    // Host confirms matching grouped SAS -> writes authorized_clients atomically
    let grouped = HostPairingCoordinator::<SqliteHostStore>::format_sas(&client_sas);
    let summary = coord
        .confirm_host_sas(&challenge.pairing_session_id, &grouped, now + 15_000)
        .await
        .expect("confirm sas");
    assert_eq!(summary.client_pubkey_hex, client_id.ed25519_pubkey_hex());
    assert_eq!(summary.device_alias, "iPhone 16 Pro");
    assert!(
        coord
            .store()
            .is_client_authorized(&client_id.ed25519_pubkey_hex())
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn s04_three_strike_lockout_ttl_expiry_single_consumption_and_sas_mismatch() {
    let coord = make_coordinator(0x31);
    let dev_a = DeviceIdentity::from_seeds([0x51; 32], [0x52; 32]);
    let dev_b = DeviceIdentity::from_seeds([0x61; 32], [0x62; 32]);
    let now = 1_760_000_000_000i64;

    // 1. 3 consecutive wrong codes burn the slot permanently (even genuine code fails after!)
    let offer_brute = coord.create_pairing_offer(now, None, vec![], None).unwrap();
    for strike in 1..=3 {
        let wrong = if offer_brute.one_time_token == "AAAAAAAA" {
            "BBBBBBBB"
        } else {
            "AAAAAAAA"
        };
        let err = coord
            .begin_handshake(
                PairingHandshakeRequest {
                    pairing_slot_id: offer_brute.pairing_slot_id.clone(),
                    one_time_token: wrong.into(),
                    client_ed25519_pub_hex: dev_a.ed25519_pubkey_hex(),
                    client_x25519_pub_hex: dev_a.x25519_pubkey_hex(),
                    device_alias: "Attacker".into(),
                    client_form: ClientForm::MobilePwa,
                },
                now + strike * 1000,
            )
            .unwrap_err();
        assert_eq!(err.to_app_error(None).code, ErrorCode::PairingTokenExpired);
    }
    let post_burn_err = coord
        .begin_handshake(
            PairingHandshakeRequest {
                pairing_slot_id: offer_brute.pairing_slot_id.clone(),
                one_time_token: offer_brute.one_time_token.clone(),
                client_ed25519_pub_hex: dev_a.ed25519_pubkey_hex(),
                client_x25519_pub_hex: dev_a.x25519_pubkey_hex(),
                device_alias: "Legit After Burn".into(),
                client_form: ClientForm::DesktopNative,
            },
            now + 5_000,
        )
        .unwrap_err();
    assert_eq!(
        post_burn_err.to_app_error(None).code,
        ErrorCode::PairingTokenExpired
    );

    // 2. 5-minute TTL expiration -> PAIRING_TOKEN_EXPIRED
    let offer_ttl = coord.create_pairing_offer(now, None, vec![], None).unwrap();
    let ttl_err = coord
        .begin_handshake(
            PairingHandshakeRequest {
                pairing_slot_id: offer_ttl.pairing_slot_id.clone(),
                one_time_token: offer_ttl.one_time_token.clone(),
                client_ed25519_pub_hex: dev_a.ed25519_pubkey_hex(),
                client_x25519_pub_hex: dev_a.x25519_pubkey_hex(),
                device_alias: "Late Device".into(),
                client_form: ClientForm::DesktopNative,
            },
            now + PAIRING_TTL_MS + 1,
        )
        .unwrap_err();
    assert_eq!(
        ttl_err.to_app_error(None).code,
        ErrorCode::PairingTokenExpired
    );

    // 3. Single-consumption race: Device A consumes offer; Device B immediately gets PAIRING_TOKEN_EXPIRED
    let offer_race = coord.create_pairing_offer(now, None, vec![], None).unwrap();
    let ch_a = coord
        .begin_handshake(
            PairingHandshakeRequest {
                pairing_slot_id: offer_race.pairing_slot_id.clone(),
                one_time_token: offer_race.one_time_token.clone(),
                client_ed25519_pub_hex: dev_a.ed25519_pubkey_hex(),
                client_x25519_pub_hex: dev_a.x25519_pubkey_hex(),
                device_alias: "Device A".into(),
                client_form: ClientForm::DesktopNative,
            },
            now + 100,
        )
        .expect("first racer succeeds");

    let race_err = coord
        .begin_handshake(
            PairingHandshakeRequest {
                pairing_slot_id: offer_race.pairing_slot_id.clone(),
                one_time_token: offer_race.one_time_token.clone(),
                client_ed25519_pub_hex: dev_b.ed25519_pubkey_hex(),
                client_x25519_pub_hex: dev_b.x25519_pubkey_hex(),
                device_alias: "Device B".into(),
                client_form: ClientForm::MobilePwa,
            },
            now + 101,
        )
        .unwrap_err();
    assert_eq!(
        race_err.to_app_error(None).code,
        ErrorCode::PairingTokenExpired
    );

    // 4. SAS mismatch aborts cleanly, writes audit log, and does NOT authorize device A
    let mismatch_err = coord
        .reject_sas_mismatch(&ch_a.pairing_session_id, now + 200)
        .unwrap_err();
    assert_eq!(mismatch_err, PairingError::SasMismatch);
    assert_eq!(
        mismatch_err.to_app_error(None).code,
        ErrorCode::PairingSasMismatch
    );
    assert!(
        !coord
            .store()
            .is_client_authorized(&dev_a.ed25519_pubkey_hex())
            .await
            .unwrap()
    );
    assert!(coord.audit_log().iter().any(|entry| matches!(
        entry.event,
        PairingAuditEvent::SasMismatchAborted { .. }
    )));
}

#[tokio::test]
async fn s04_instant_revocation_blocks_online_frames_and_offline_sealed_box_commands() {
    let coord = make_coordinator(0x71);
    let dev_a = DeviceIdentity::from_seeds([0x81; 32], [0x82; 32]);
    let dev_b = DeviceIdentity::from_seeds([0x91; 32], [0x92; 32]);
    let now = 1_760_000_000_000i64;

    // Pair Device A and Device B
    for (dev, alias, form) in [
        (&dev_a, "Mac Studio", ClientForm::DesktopNative),
        (&dev_b, "iPhone 16 Pro", ClientForm::MobilePwa),
    ] {
        let offer = coord.create_pairing_offer(now, None, vec![], None).unwrap();
        let ch = coord
            .begin_handshake(
                PairingHandshakeRequest {
                    pairing_slot_id: offer.pairing_slot_id,
                    one_time_token: offer.one_time_token,
                    client_ed25519_pub_hex: dev.ed25519_pubkey_hex(),
                    client_x25519_pub_hex: dev.x25519_pubkey_hex(),
                    device_alias: alias.into(),
                    client_form: form,
                },
                now + 100,
            )
            .unwrap();
        coord
            .confirm_host_sas(&ch.pairing_session_id, &ch.sas_code, now + 200)
            .await
            .unwrap();
    }

    // Track an active online session + establish AEAD SessionCipher for Device A
    coord
        .register_active_session(&dev_a.ed25519_pubkey_hex(), "live-conn-1")
        .unwrap();
    assert_eq!(coord.active_session_count(&dev_a.ed25519_pubkey_hex()), 1);

    let shared_a = dev_a
        .diffie_hellman(&coord.identity().x25519_pubkey_bytes())
        .unwrap();
    let salt = [0xCD; 32];
    let mut client_cipher =
        SessionCipher::from_session_material(&shared_a, &salt, SessionRole::Client).unwrap();
    let mut host_cipher =
        SessionCipher::from_session_material(&shared_a, &salt, SessionRole::Host).unwrap();

    // Online frame works BEFORE revocation
    let frame_before = client_cipher
        .seal_frame(
            StreamKind::Rpc,
            coord.identity().target_key_prefix(),
            1,
            b"ping-before",
            false,
        )
        .unwrap();
    let opened = coord
        .authorize_online_frame(&dev_a.ed25519_pubkey_hex(), &mut host_cipher, &frame_before)
        .await
        .expect("authorized frame before revoke");
    assert_eq!(opened, b"ping-before");

    // Self-revocation (Device A revoking Device A, even with uppercase/whitespace hex) MUST be forbidden
    let self_err = coord
        .revoke_authorized_client(
            Uuid::now_v7(),
            &dev_a.ed25519_pubkey_hex(),
            &format!("  {}  ", dev_a.ed25519_pubkey_hex().to_ascii_uppercase()),
            now + 300,
        )
        .await
        .unwrap_err();
    assert_eq!(self_err, PairingError::SelfRevokeForbidden);

    // Cross-host Sealed Box command (signed for another host_id) MUST be rejected before acceptance
    let mut wrong_host_cmd = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: "host-other-99".into(),
        client_pubkey_hex: dev_a.ed25519_pubkey_hex(),
        issued_at_ms: now + 350,
        command: ClientCommand::RunHostDoctor,
        ed25519_sig_hex: None,
    };
    dev_a.sign_command_envelope(&mut wrong_host_cmd).unwrap();
    let (wh_encoded, wh_compressed) = FrameCodec::encode_named(&wrong_host_cmd).unwrap();
    let sealed_wrong_host = seal_offline_frame(
        &coord.identity().x25519_pubkey_bytes(),
        coord.identity().target_key_prefix(),
        StreamKind::Rpc,
        9,
        &wh_encoded,
        wh_compressed,
    )
    .unwrap();
    assert!(
        coord
            .authorize_offline_command_frame(&sealed_wrong_host)
            .await
            .is_err()
    );

    // Device B revokes Device A -> immediately severs active session & flips authorized_clients
    let severed = coord
        .revoke_authorized_client(
            Uuid::now_v7(),
            &dev_b.ed25519_pubkey_hex(),
            &dev_a.ed25519_pubkey_hex(),
            now + 400,
        )
        .await
        .expect("revoke A by B");
    assert_eq!(severed, 1);
    assert_eq!(coord.active_session_count(&dev_a.ed25519_pubkey_hex()), 0);

    // 1. Subsequent online AEAD frame from revoked Device A MUST be rejected with DEVICE_REVOKED
    let frame_after = client_cipher
        .seal_frame(
            StreamKind::Rpc,
            coord.identity().target_key_prefix(),
            2,
            b"ping-after-revoke",
            false,
        )
        .unwrap();
    let online_err = coord
        .authorize_online_frame(&dev_a.ed25519_pubkey_hex(), &mut host_cipher, &frame_after)
        .await
        .unwrap_err();
    assert_eq!(
        online_err.to_app_error(Some("host-mac-01".into())).code,
        ErrorCode::DeviceRevoked
    );

    // 2. Subsequent Sealed Offline Mailbox command signed by revoked Device A MUST ALSO be rejected
    let mut offline_cmd = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: "host-mac-01".into(),
        client_pubkey_hex: dev_a.ed25519_pubkey_hex(),
        issued_at_ms: now + 500,
        command: ClientCommand::RunHostDoctor,
        ed25519_sig_hex: None,
    };
    dev_a.sign_command_envelope(&mut offline_cmd).unwrap();
    let (encoded, compressed) = FrameCodec::encode_named(&offline_cmd).unwrap();
    let sealed_offline = seal_offline_frame(
        &coord.identity().x25519_pubkey_bytes(),
        coord.identity().target_key_prefix(),
        StreamKind::Rpc,
        10,
        &encoded,
        compressed,
    )
    .unwrap();
    let offline_err = coord
        .authorize_offline_command_frame(&sealed_offline)
        .await
        .unwrap_err();
    assert_eq!(
        offline_err.to_app_error(Some("host-mac-01".into())).code,
        ErrorCode::DeviceRevoked
    );
}
