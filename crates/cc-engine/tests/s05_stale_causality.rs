use cc_crypto::{DeviceIdentity, seal_offline_frame, verify_mailbox_ack_burn};
use cc_db::{HostMutation, HostStore, SqliteHostStore};
use cc_engine::{
    CausalityWorldSnapshot, HostPairingCoordinator, OfflineDrainItemOutcome,
    process_offline_mailbox_batch,
};
use cc_protocol::{
    ApprovalResolution, ClientCommand, ClientCommandEnvelope, ClientForm, DomainEvent, ErrorCode,
    FrameCodec, OfflineSkipReason, PairingHandshakeRequest, StreamKind, TaskStatus,
};
use uuid::Uuid;

fn build_sealed_cmd(
    host: &DeviceIdentity,
    client: &DeviceIdentity,
    host_id: &str,
    command: ClientCommand,
    now_ms: i64,
) -> (Uuid, cc_protocol::WireFrame) {
    let cmd_id = Uuid::now_v7();
    let mut env = ClientCommandEnvelope {
        client_cmd_id: cmd_id,
        host_id: host_id.to_owned(),
        client_pubkey_hex: client.ed25519_pubkey_hex(),
        issued_at_ms: now_ms,
        command,
        ed25519_sig_hex: None,
    };
    client.sign_command_envelope(&mut env).expect("sign");
    let (payload, compressed) = FrameCodec::encode_named(&env).expect("encode");
    let wf = seal_offline_frame(
        &host.x25519_pubkey_bytes(),
        host.target_key_prefix(),
        StreamKind::Rpc,
        1,
        &payload,
        compressed,
    )
    .expect("seal");
    (cmd_id, wf)
}

fn default_fresh_mutation(cmd: &ClientCommandEnvelope, now_ms: i64) -> HostMutation {
    let (task_id, text) = match &cmd.command {
        ClientCommand::SendTurn {
            task_id, prompt, ..
        } => (Some(task_id.clone()), prompt.clone()),
        _ => (None, "executed offline command".to_owned()),
    };
    HostMutation::AppendEvent {
        project_id: None,
        task_id,
        session_id: None,
        ts_ms: now_ms,
        event: DomainEvent::MessageDelta { text },
    }
}

#[tokio::test]
async fn stale_causality_guard_isolates_bad_frames_commits_fresh_before_burn_and_skips_stale() {
    let host_id_str = "host-mac-01";
    let host_identity = DeviceIdentity::from_seeds([0xA1; 32], [0xA2; 32]);
    let client_identity = DeviceIdentity::from_seeds([0xB1; 32], [0xB2; 32]);
    let revoked_identity = DeviceIdentity::from_seeds([0xC1; 32], [0xC2; 32]);
    let store = SqliteHostStore::open_in_memory(host_id_str).expect("open host store");
    let coordinator = HostPairingCoordinator::new(
        host_id_str,
        "MacBook-Pro-M4",
        host_identity.clone(),
        store.clone(),
    );

    // Pair the authorized client so offline commands pass authorization
    let now_ms = 1_760_000_000_000i64;
    let offer = coordinator
        .create_pairing_offer(now_ms, None, vec![], None)
        .expect("offer");
    let challenge = coordinator
        .begin_handshake(
            PairingHandshakeRequest {
                pairing_slot_id: offer.pairing_slot_id.clone(),
                one_time_token: offer.one_time_token.clone(),
                client_ed25519_pub_hex: client_identity.ed25519_pubkey_hex(),
                client_x25519_pub_hex: client_identity.x25519_pubkey_hex(),
                device_alias: "iPhone 16 Pro".into(),
                client_form: ClientForm::MobilePwa,
            },
            now_ms + 1_000,
        )
        .expect("challenge");
    coordinator
        .confirm_host_sas(&challenge.pairing_session_id, &challenge.sas_code, now_ms + 2_000)
        .await
        .expect("confirm");

    // 0. Unauthorized / revoked client frame at start of batch -> MUST NOT abort remaining valid frames!
    let (revoked_id, revoked_wf) = build_sealed_cmd(
        &host_identity,
        &revoked_identity,
        host_id_str,
        ClientCommand::RunHostDoctor,
        now_ms + 2_500,
    );

    // 1. Stale SendTurn (expected_last_turn_seq = 2 < current 4)
    let draft_text = "请把 cc-transport 重连退避改成抖动指数退避并补充单测";
    let (stale_turn_id, stale_turn_wf) = build_sealed_cmd(
        &host_identity,
        &client_identity,
        host_id_str,
        ClientCommand::SendTurn {
            task_id: "task-1".into(),
            prompt: draft_text.into(),
            mentions: vec![],
            asset_hashes: vec![],
            expected_last_turn_seq: Some(2),
        },
        now_ms + 3_000,
    );

    // 2. Stale Approval (approval already resolved on Desktop)
    let (stale_apr_id, stale_apr_wf) = build_sealed_cmd(
        &host_identity,
        &client_identity,
        host_id_str,
        ClientCommand::ResolveApproval {
            approval_id: "apr-9".into(),
            decision: ApprovalResolution::AllowOnce,
            updated_input_json: Some("{\"cmd\":\"cargo test\"}".into()),
            trust_prefix: None,
        },
        now_ms + 3_100,
    );

    // 3. Fresh SendTurn on task-2 (expected_last_turn_seq == current 1) -> MUST commit to cmd_dedup_log BEFORE burn ACK!
    let (fresh_id, fresh_wf) = build_sealed_cmd(
        &host_identity,
        &client_identity,
        host_id_str,
        ClientCommand::SendTurn {
            task_id: "task-2".into(),
            prompt: "fresh command".into(),
            mentions: vec![],
            asset_hashes: vec![],
            expected_last_turn_seq: Some(1),
        },
        now_ms + 3_200,
    );

    let mut world = CausalityWorldSnapshot::default();
    world.tasks.insert("task-1".into(), (TaskStatus::Running, 4));
    world.tasks.insert("task-2".into(), (TaskStatus::Running, 1));
    world.approval_pending.insert("apr-9".into(), false);

    let batch = process_offline_mailbox_batch(
        &coordinator,
        &host_identity,
        &store,
        &[
            (revoked_id, revoked_wf),
            (stale_turn_id, stale_turn_wf.clone()),
            (stale_apr_id, stale_apr_wf),
            (fresh_id, fresh_wf.clone()),
        ],
        &world,
        now_ms + 4_000,
        default_fresh_mutation,
    )
    .await
    .expect("drain batch with isolated revoked frame");

    assert_eq!(
        batch.acked_cmd_ids,
        vec![revoked_id, stale_turn_id, stale_apr_id, fresh_id]
    );
    verify_mailbox_ack_burn(
        &host_identity.ed25519_pubkey_hex(),
        &host_identity.target_key_prefix(),
        &batch.acked_cmd_ids,
        &batch.ack_burn_sig_hex,
    )
    .expect("signed relay burn ack valid");

    assert!(matches!(
        &batch.items[0],
        OfflineDrainItemOutcome::RejectedUnauthorized { relay_cmd_id, error }
            if *relay_cmd_id == revoked_id && error.code == ErrorCode::DeviceRevoked
    ));
    assert!(matches!(
        &batch.items[1],
        OfflineDrainItemOutcome::SkippedStale {
            client_cmd_id,
            reason: OfflineSkipReason::TurnSeqStale,
            restored_draft: Some(draft),
            ..
        } if *client_cmd_id == stale_turn_id && draft == draft_text
    ));
    assert!(matches!(
        &batch.items[2],
        OfflineDrainItemOutcome::SkippedStale {
            client_cmd_id,
            reason: OfflineSkipReason::ApprovalAlreadyResolved,
            ..
        } if *client_cmd_id == stale_apr_id
    ));
    assert!(matches!(
        &batch.items[3],
        OfflineDrainItemOutcome::ExecutedFresh { cmd, event_seq }
            if cmd.client_cmd_id == fresh_id && *event_seq > 0
    ));

    // Verify monotonic event_log contains BOTH OfflineCommandSkipped AND durable Fresh execution
    let replayed = store.replay_since(0, 50).await.expect("replay");
    let skipped = replayed.iter().find_map(|ev| match &ev.event {
        DomainEvent::OfflineCommandSkipped {
            client_cmd_id,
            reason,
            restored_draft,
        } if *client_cmd_id == stale_turn_id => Some((*reason, restored_draft.clone())),
        _ => None,
    });
    assert_eq!(
        skipped,
        Some((OfflineSkipReason::TurnSeqStale, Some(draft_text.to_owned())))
    );
    assert!(replayed.iter().any(|ev| {
        matches!(&ev.event, DomainEvent::MessageDelta { text } if text == "fresh command")
    }));

    // Re-delivering BOTH the stale frame AND the fresh frame is idempotent via cmd_dedup_log!
    let replay_batch = process_offline_mailbox_batch(
        &coordinator,
        &host_identity,
        &store,
        &[(stale_turn_id, stale_turn_wf), (fresh_id, fresh_wf)],
        &world,
        now_ms + 5_000,
        default_fresh_mutation,
    )
    .await
    .expect("idempotent re-drain");
    assert!(matches!(
        replay_batch.items[0],
        OfflineDrainItemOutcome::DuplicateIgnored { .. }
    ));
    assert!(matches!(
        replay_batch.items[1],
        OfflineDrainItemOutcome::DuplicateIgnored { .. }
    ));
}
