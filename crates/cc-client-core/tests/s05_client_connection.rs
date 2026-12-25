use cc_client_core::{
    DesktopConnectionController, OfflineRevokeUiOutcome, list_pending_upgrade_capabilities,
};
use cc_crypto::DeviceIdentity;
use cc_db::{ClientReplicaStore, SqliteClientReplicaStore};
use cc_protocol::{
    ClientCommand, ConnectionPhase, DomainEvent, ErrorCode, EventEnvelope, HostCapabilities,
    OfflineSkipReason, RouteTier,
};
use cc_transport::InMemoryTransport;
use uuid::Uuid;

#[tokio::test]
async fn desktop_connection_controller_handles_skew_offline_revoke_race_catchup_and_skipped_drafts() {
    let replica = SqliteClientReplicaStore::open_in_memory().expect("open replica");
    let identity = DeviceIdentity::from_seeds([0xC1; 32], [0xC2; 32]);
    let transport = InMemoryTransport::new("host-win11", "Win11-Workstation");
    let ctrl = DesktopConnectionController::new(
        "host-win11",
        "Win11-Workstation",
        identity,
        replica,
        transport.clone(),
    );

    // 1. Offline queue + AlreadyConsumed race converts to calm non-error message AND catches up event_seq!
    transport.set_route(ConnectionPhase::Offline, RouteTier::Offline, None);
    let ack = ctrl
        .dispatch_command(ClientCommand::RunHostDoctor, 1_760_000_000_000)
        .await
        .expect("enqueue offline");
    assert!(ack.queued_offline);

    transport
        .mark_offline_command_consumed_by_host(ack.client_cmd_id)
        .await;
    transport
        .push_host_event(EventEnvelope {
            host_id: "host-win11".into(),
            event_seq: 17,
            project_id: None,
            task_id: Some("task-1".into()),
            session_id: None,
            ts_ms: 1_760_000_000_900,
            causality_cmd_id: Some(ack.client_cmd_id),
            event: DomainEvent::MessageDelta {
                text: "host executed consumed offline command".into(),
            },
        })
        .await;

    let revoke_out = ctrl
        .revoke_offline_command(ack.client_cmd_id, 1_760_000_001_000)
        .await
        .expect("calm non-error outcome");
    assert_eq!(
        revoke_out,
        OfflineRevokeUiOutcome::AlreadyConsumedByHost {
            message: "宿主机已上线接收执行".to_owned(),
            synced_event_seq: 17,
        }
    );
    assert_eq!(
        ctrl.replica()
            .get_sync_cursor("host-win11")
            .await
            .expect("cursor synced"),
        17
    );

    // 2. OfflineCommandSkipped extraction preserves restored_draft verbatim
    let skipped_id = Uuid::now_v7();
    let notices = ctrl.extract_skipped_notices(&[EventEnvelope {
        host_id: "host-win11".into(),
        event_seq: 18,
        project_id: None,
        task_id: Some("task-1".into()),
        session_id: None,
        ts_ms: 1_760_000_002_000,
        causality_cmd_id: Some(skipped_id),
        event: DomainEvent::OfflineCommandSkipped {
            client_cmd_id: skipped_id,
            reason: OfflineSkipReason::TurnSeqStale,
            restored_draft: Some("原离线草稿内容".into()),
        },
    }]);
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].restored_draft.as_deref(), Some("原离线草稿内容"));

    // 3. Minor skew capability inspection (S-32 unlocked supports_str0m_lan!) vs Major mismatch write block
    let old_minor_caps = HostCapabilities {
        protocol_major: 2,
        protocol_minor: 0,
        supports_turn_rollback: false,
        supports_remote_clone: true,
        supports_rmcp_team: true,
        supports_str0m_lan: true,
    };
    let pending = list_pending_upgrade_capabilities(&old_minor_caps);
    assert_eq!(pending, vec!["Turn 单轮快照回滚"]);

    let legacy_no_str0m = HostCapabilities {
        supports_str0m_lan: false,
        ..old_minor_caps
    };
    assert_eq!(
        list_pending_upgrade_capabilities(&legacy_no_str0m),
        vec!["Turn 单轮快照回滚", "str0m WebRTC 局域网直连"]
    );

    transport.set_capabilities(
        HostCapabilities {
            protocol_major: 1,
            protocol_minor: 0,
            supports_turn_rollback: false,
            supports_remote_clone: false,
            supports_rmcp_team: false,
            supports_str0m_lan: false,
        },
        2,
        1,
    );
    let err = ctrl
        .dispatch_command(ClientCommand::RunHostDoctor, 1_760_000_003_000)
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::ProtocolMajorMismatch);
    assert!(err.summary.contains("v2.1"));
    assert!(err.summary.contains("v1.0"));
}
