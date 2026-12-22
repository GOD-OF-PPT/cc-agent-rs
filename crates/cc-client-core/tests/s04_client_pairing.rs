use cc_client_core::{ClientPairingError, DesktopPairingController};
use cc_crypto::{DeviceIdentity, derive_sas_6digit, verify_command_envelope};
use cc_db::{ClientReplicaStore, SqliteClientReplicaStore};
use cc_protocol::{
    AuthorizedClientSummary, ClientCommand, ClientForm, ErrorCode, HostSummary, PairingChallenge,
    PairingOfferV2, WIRE_PROTOCOL_MAJOR,
};

#[tokio::test]
async fn desktop_pairing_controller_verifies_sas_persists_replica_and_handles_revocation() {
    let host_id = DeviceIdentity::from_seeds([0x11; 32], [0x12; 32]);
    let client_id = DeviceIdentity::from_seeds([0x21; 32], [0x22; 32]);
    let sibling_id = DeviceIdentity::from_seeds([0x31; 32], [0x32; 32]);

    let replica = SqliteClientReplicaStore::open_in_memory().expect("open mem replica");
    let controller = DesktopPairingController::new(client_id.clone(), replica);

    let offer = PairingOfferV2 {
        version: WIRE_PROTOCOL_MAJOR,
        host_id: "host-mac-01".into(),
        host_alias: "MacBook-Pro-M4".into(),
        host_ed25519_pub_hex: host_id.ed25519_pubkey_hex(),
        host_x25519_pub_hex: host_id.x25519_pubkey_hex(),
        iroh_node_id: None,
        lan_addrs: vec![],
        relay_url: None,
        pairing_slot_id: "slot-1".into(),
        one_time_token: "4K9M7P2X".into(),
        expires_at_ms: 1_760_000_300_000,
    };

    let req = controller
        .build_handshake_request(&offer, "Mac Studio · 桌面端")
        .expect("build handshake req");
    assert_eq!(req.client_form, ClientForm::DesktopNative);
    assert_eq!(req.client_ed25519_pub_hex, client_id.ed25519_pubkey_hex());

    // Simulate Host deriving SAS independently
    let host_shared = host_id
        .diffie_hellman(&client_id.x25519_pubkey_bytes())
        .unwrap();
    let host_sas = derive_sas_6digit(
        &host_id.ed25519_pubkey_bytes(),
        &client_id.ed25519_pubkey_bytes(),
        &host_shared,
    )
    .unwrap();

    let good_challenge = PairingChallenge {
        pairing_session_id: "psess-1".into(),
        host_id: offer.host_id.clone(),
        host_alias: offer.host_alias.clone(),
        host_ed25519_pub_hex: offer.host_ed25519_pub_hex.clone(),
        host_x25519_pub_hex: offer.host_x25519_pub_hex.clone(),
        sas_code: host_sas.clone(),
        expires_at_ms: offer.expires_at_ms,
    };
    assert_eq!(
        controller.verify_host_challenge(&offer, &good_challenge).unwrap(),
        host_sas
    );

    // Tampered SAS -> ClientPairingError::SasMismatch -> PAIRING_SAS_MISMATCH
    let mut tampered = good_challenge.clone();
    tampered.sas_code = if host_sas == "000000" {
        "999999".into()
    } else {
        "000000".into()
    };
    let mismatch = controller
        .verify_host_challenge(&offer, &tampered)
        .unwrap_err();
    assert_eq!(
        mismatch.to_app_error(Some("host-mac-01".into())).code,
        ErrorCode::PairingSasMismatch
    );

    // Mismatched host_id or swapped host Ed25519 key in challenge MUST be rejected
    let mut wrong_host_challenge = good_challenge.clone();
    wrong_host_challenge.host_id = "host-evil".into();
    assert!(
        controller
            .verify_host_challenge(&offer, &wrong_host_challenge)
            .is_err()
    );
    let mut swapped_key_challenge = good_challenge;
    swapped_key_challenge.host_ed25519_pub_hex = sibling_id.ed25519_pubkey_hex();
    assert_eq!(
        controller
            .verify_host_challenge(&offer, &swapped_key_challenge)
            .unwrap_err()
            .to_app_error(None)
            .code,
        ErrorCode::PairingSasMismatch
    );

    // Persist confirmed host & authorized clients into SqliteClientReplicaStore
    controller
        .persist_paired_host(
            HostSummary {
                host_id: "host-mac-01".into(),
                alias: "MacBook-Pro-M4".into(),
                os_kind: "macos".into(),
                online: true,
                rtt_ms: None,
                route_tier: None,
                last_event_seq: 1,
                authorized_device_count: 2,
            },
            vec![
                AuthorizedClientSummary {
                    client_pubkey_hex: client_id.ed25519_pubkey_hex(),
                    x25519_pubkey_hex: client_id.x25519_pubkey_hex(),
                    device_alias: "Mac Studio · 桌面端".into(),
                    client_form: ClientForm::DesktopNative,
                    paired_at_ms: 1_760_000_000_000,
                    revoked_at_ms: None,
                    is_current_device: false,
                },
                AuthorizedClientSummary {
                    client_pubkey_hex: sibling_id.ed25519_pubkey_hex(),
                    x25519_pubkey_hex: sibling_id.x25519_pubkey_hex(),
                    device_alias: "iPhone 16 Pro".into(),
                    client_form: ClientForm::MobilePwa,
                    paired_at_ms: 1_760_000_000_100,
                    revoked_at_ms: None,
                    is_current_device: false,
                },
            ],
            1_760_000_000_200,
        )
        .await
        .expect("persist paired host");

    let stored_clients = controller
        .replica()
        .list_authorized_clients("host-mac-01")
        .await
        .unwrap();
    assert_eq!(stored_clients.len(), 2);
    assert!(
        stored_clients
            .iter()
            .any(|c| c.client_pubkey_hex == client_id.ed25519_pubkey_hex() && c.is_current_device)
    );

    // Self-revoke guard (even with uppercase / padded hex)
    let self_err = controller
        .build_signed_revoke_command(
            "host-mac-01",
            &format!(" {} ", client_id.ed25519_pubkey_hex().to_ascii_uppercase()),
            100,
        )
        .unwrap_err();
    assert_eq!(self_err, ClientPairingError::SelfRevokeForbidden);

    // Revoking sibling produces validly signed UUIDv7 command
    let revoke_env = controller
        .build_signed_revoke_command("host-mac-01", &sibling_id.ed25519_pubkey_hex(), 100)
        .expect("build revoke cmd");
    verify_command_envelope(&revoke_env).expect("verify revoke signature");
    assert!(matches!(
        revoke_env.command,
        ClientCommand::RevokeAuthorizedClient { .. }
    ));

    // Remote revocation wipes replica host state & returns canonical DEVICE_REVOKED AppError
    let app_err = controller
        .handle_remote_revocation("host-mac-01")
        .await
        .expect("handle remote revocation");
    assert_eq!(app_err.code, ErrorCode::DeviceRevoked);
    assert!(controller.replica().list_hosts().await.unwrap().is_empty());
}
