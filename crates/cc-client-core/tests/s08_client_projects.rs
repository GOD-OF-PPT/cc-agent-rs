use cc_client_core::DesktopConnectionController;
use cc_crypto::DeviceIdentity;
use cc_db::SqliteClientReplicaStore;
use cc_protocol::{
    ConnectionPhase, DomainEvent, EventEnvelope, ProjectSummary, RouteTier,
};
use cc_transport::InMemoryTransport;

#[tokio::test]
async fn desktop_connection_controller_catches_up_clone_completion_and_project_updates_after_disconnect() {
    let replica = SqliteClientReplicaStore::open_in_memory().expect("open replica");
    let identity = DeviceIdentity::from_seeds([0xD1; 32], [0xD2; 32]);
    let transport = InMemoryTransport::new("host-mac-m4", "MacBook-Pro-M4");
    let ctrl = DesktopConnectionController::new(
        "host-mac-m4",
        "MacBook-Pro-M4",
        identity,
        replica,
        transport.clone(),
    );

    assert!(ctrl.list_projects().await.expect("initial empty").is_empty());

    // Simulate client going offline while Host continues cloning (70% -> 100% -> ProjectRegistered)
    // and another paired device updates project settings (`S-08` §4.2 row 2).
    transport.set_route(ConnectionPhase::Offline, RouteTier::Offline, None);

    let registered = ProjectSummary {
        project_id: "proj-clone-01".into(),
        name: "demo-service".into(),
        repo_path: "/Users/gordon/.cc-agent-rs/repos/demo-service".into(),
        github_repo: Some("GOD-OF-PPT/demo-service".into()),
        default_branch: "main".into(),
        safe_commands: vec![],
        deploy_command: None,
        max_concurrent: 3,
        fallback_chain: vec![],
        created_at_ms: 1_760_000_100_000,
    };
    let updated = ProjectSummary {
        safe_commands: vec!["cargo test".into()],
        deploy_command: Some("pnpm deploy".into()),
        max_concurrent: 5,
        ..registered.clone()
    };

    transport
        .push_host_event(EventEnvelope {
            host_id: "host-mac-m4".into(),
            event_seq: 101,
            project_id: None,
            task_id: None,
            session_id: None,
            ts_ms: 1_760_000_090_000,
            causality_cmd_id: None,
            event: DomainEvent::ProjectCloneProgress {
                clone_job_id: "clone-70".into(),
                repo_url: "https://github.com/GOD-OF-PPT/demo-service.git".into(),
                phase: "接收对象".into(),
                percent: Some(70),
                finished_project_id: None,
                error: None,
            },
        })
        .await;
    transport
        .push_host_event(EventEnvelope {
            host_id: "host-mac-m4".into(),
            event_seq: 102,
            project_id: Some(registered.project_id.clone()),
            task_id: None,
            session_id: None,
            ts_ms: 1_760_000_100_000,
            causality_cmd_id: None,
            event: DomainEvent::ProjectRegistered {
                project: registered,
            },
        })
        .await;
    transport
        .push_host_event(EventEnvelope {
            host_id: "host-mac-m4".into(),
            event_seq: 103,
            project_id: Some(updated.project_id.clone()),
            task_id: None,
            session_id: None,
            ts_ms: 1_760_000_101_000,
            causality_cmd_id: None,
            event: DomainEvent::ProjectCloneProgress {
                clone_job_id: "clone-70".into(),
                repo_url: "https://github.com/GOD-OF-PPT/demo-service.git".into(),
                phase: "克隆完成".into(),
                percent: Some(100),
                finished_project_id: Some("proj-clone-01".into()),
                error: None,
            },
        })
        .await;
    transport
        .push_host_event(EventEnvelope {
            host_id: "host-mac-m4".into(),
            event_seq: 104,
            project_id: Some(updated.project_id.clone()),
            task_id: None,
            session_id: None,
            ts_ms: 1_760_000_105_000,
            causality_cmd_id: None,
            event: DomainEvent::ProjectUpdated {
                project: updated.clone(),
            },
        })
        .await;

    // Reconnect and catch up via `since_seq` -> replica converges to final ProjectSummary
    transport.set_route(ConnectionPhase::Ready, RouteTier::Tier3RelayWss, Some(18_000));
    let synced_seq = ctrl.catchup_event_seq().await;
    assert_eq!(synced_seq, 104);

    let projects = ctrl.list_projects().await.expect("list projected projects");
    assert_eq!(projects, vec![updated]);
}
