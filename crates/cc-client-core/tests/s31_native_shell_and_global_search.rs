//! S-31 L5 integration tests: `NativeTrayBadgeState` multi-host synthesis, muted exclusion,
//! `NativeShellCoordinator` deduplication, `filter_quick_approval_queue` ordering,
//! `MultiHostConnectionPool::compute_tray_badge_state` & `search_global`, and hybrid search
//! `(host_id, event_seq)` deduplication (`S-31` §一, §五 & §六 `6.2`).

use cc_client_core::{
    InMemoryNativeTraySink, MultiHostConnectionPool, NativeShellCoordinator,
    filter_quick_approval_queue, merge_hybrid_search_hits, synthesize_native_tray_badge_state,
};
use cc_crypto::DeviceIdentity;
use cc_db::{ClientReplicaStore, SqliteClientReplicaStore};
use cc_protocol::{
    ApprovalResolution, ConnectionPhase, DisposalPolicy, DomainEvent, EffortLevel, EventEnvelope,
    ExecutorTriple, HarnessKind, HostSummary, PermissionLevel, ProjectSummary, RiskLevel, RoleSlot,
    RouteTier, SearchHit, SupervisorEscalationDto, SupervisorEscalationSeverity,
    SupervisorTrigger, TaskDetail, TaskStatus, UnifiedInboxItem, UnifiedInboxKind, WorkMode,
};
use cc_transport::InMemoryTransport;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn sample_task(
    host_id: &str,
    project_id: &str,
    task_id: &str,
    title: &str,
    muted_until_ms: Option<i64>,
    ts_ms: i64,
) -> TaskDetail {
    TaskDetail {
        host_id: host_id.to_owned(),
        task_id: task_id.to_owned(),
        project_id: project_id.to_owned(),
        title: title.to_owned(),
        work_mode: WorkMode::Worktree,
        status: TaskStatus::Running,
        last_turn_seq: 1,
        permission_level: PermissionLevel::Supervised,
        default_triple: ExecutorTriple {
            harness: HarnessKind::Claude,
            model_id: "claude-opus-5-5".to_owned(),
            effort: EffortLevel::High,
        },
        channel_id: Some("default".to_owned()),
        disposal_policy: DisposalPolicy::CreatePr,
        branch_name: Some(format!("cc/{task_id}")),
        base_branch: Some("main".to_owned()),
        worktree_path: Some(format!("/tmp/wt/{task_id}")),
        pending_approval_count: 0,
        session_trust_rules: vec![],
        checkpoints: None,
        safe_switchback: None,
        external_takeover: None,
        goal_state: None,
        active_plan: None,
        team_topology: None,
        muted_until_ms,
        archived_at_ms: None,
        created_at_ms: ts_ms,
        updated_at_ms: ts_ms,
    }
}

async fn wait_until_cursor(
    replica: &SqliteClientReplicaStore,
    host_id: &str,
    expected_seq: u64,
) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if replica.get_sync_cursor(host_id).await.unwrap_or(0) >= expected_seq {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let actual = replica.get_sync_cursor(host_id).await.unwrap_or(0);
    panic!("timed out waiting for {host_id} cursor >= {expected_seq} (actual {actual})");
}

#[tokio::test]
async fn s31_tray_badge_multi_host_aggregation_dedup_and_approval_zeroing() {
    let identity = DeviceIdentity::generate().expect("generate identity");
    let replica = SqliteClientReplicaStore::open_in_memory().expect("open replica");
    let pool = MultiHostConnectionPool::new(identity, replica.clone());

    let mac_tx = InMemoryTransport::new("host-mac", "MacBook-Pro");
    mac_tx.set_route(ConnectionPhase::Ready, RouteTier::Tier0Ipc, Some(100));

    let win_tx = InMemoryTransport::new("host-win11", "Win11-Workstation");
    win_tx.set_route(ConnectionPhase::Ready, RouteTier::Tier2P2pQuic, Some(14_000));

    let now_ms = 1_760_000_000_000_i64;
    pool.attach_host("host-mac", "MacBook-Pro", "macos", mac_tx.clone(), now_ms)
        .await
        .expect("attach mac");
    pool.attach_host(
        "host-win11",
        "Win11-Workstation",
        "windows",
        win_tx.clone(),
        now_ms,
    )
    .await
    .expect("attach win11");

    let mac_events = vec![
        EventEnvelope {
            host_id: "host-mac".into(),
            event_seq: 1,
            project_id: Some("p-mac".into()),
            task_id: None,
            session_id: None,
            ts_ms: now_ms + 1,
            causality_cmd_id: None,
            event: DomainEvent::ProjectRegistered {
                project: ProjectSummary {
                    project_id: "p-mac".into(),
                    name: "cc-agent-rs".into(),
                    repo_path: "/Users/gordon/githome/cc-agent-rs".into(),
                    github_repo: None,
                    default_branch: "main".into(),
                    safe_commands: vec![],
                    deploy_command: None,
                    max_concurrent: 4,
                    fallback_chain: vec![],
                    created_at_ms: now_ms + 1,
                },
            },
        },
        EventEnvelope {
            host_id: "host-mac".into(),
            event_seq: 2,
            project_id: Some("p-mac".into()),
            task_id: Some("t-mac-unmuted".into()),
            session_id: None,
            ts_ms: now_ms + 2,
            causality_cmd_id: None,
            event: DomainEvent::TaskCreated {
                task: sample_task(
                    "host-mac",
                    "p-mac",
                    "t-mac-unmuted",
                    "Mac 主线构建与测试",
                    None,
                    now_ms + 2,
                ),
            },
        },
        EventEnvelope {
            host_id: "host-mac".into(),
            event_seq: 3,
            project_id: Some("p-mac".into()),
            task_id: Some("t-mac-muted".into()),
            session_id: None,
            ts_ms: now_ms + 3,
            causality_cmd_id: None,
            event: DomainEvent::TaskCreated {
                task: sample_task(
                    "host-mac",
                    "p-mac",
                    "t-mac-muted",
                    "夜间回归脚本（已静音）",
                    Some(-1),
                    now_ms + 3,
                ),
            },
        },
        EventEnvelope {
            host_id: "host-mac".into(),
            event_seq: 4,
            project_id: Some("p-mac".into()),
            task_id: Some("t-mac-unmuted".into()),
            session_id: None,
            ts_ms: now_ms + 4,
            causality_cmd_id: None,
            event: DomainEvent::ApprovalRequested {
                approval_id: "appr-mac-1".into(),
                risk: RiskLevel::Medium,
                tool_name: "Bash".into(),
                input_json: r#"{"command":"cargo test --workspace"}"#.into(),
                supports_updated_input: true,
                session_trust_prefix: Some("cargo test".into()),
                hibernated: false,
            },
        },
        EventEnvelope {
            host_id: "host-mac".into(),
            event_seq: 5,
            project_id: Some("p-mac".into()),
            task_id: Some("t-mac-muted".into()),
            session_id: None,
            ts_ms: now_ms + 5,
            causality_cmd_id: None,
            event: DomainEvent::ApprovalRequested {
                approval_id: "appr-mac-muted".into(),
                risk: RiskLevel::Medium,
                tool_name: "Bash".into(),
                input_json: r#"{"command":"cargo bench"}"#.into(),
                supports_updated_input: false,
                session_trust_prefix: None,
                hibernated: false,
            },
        },
        EventEnvelope {
            host_id: "host-mac".into(),
            event_seq: 6,
            project_id: Some("p-mac".into()),
            task_id: Some("t-mac-unmuted".into()),
            session_id: None,
            ts_ms: now_ms + 6,
            causality_cmd_id: None,
            event: DomainEvent::SupervisorNoted {
                trigger: SupervisorTrigger::Stall20m,
                note: "检测到连续 3 次验证失败，需人工确认方向".into(),
                escalated: true,
                escalation: Some(SupervisorEscalationDto {
                    escalation_id: "esc-mac-1".into(),
                    task_id: "t-mac-unmuted".into(),
                    raised_by: Some(RoleSlot::Supervisor),
                    trigger: SupervisorTrigger::Stall20m,
                    severity: SupervisorEscalationSeverity::Critical,
                    summary: "连续 3 次验证失败需裁决".into(),
                    suggested_action: Some("确认回滚或调整策略".into()),
                    created_at_ms: now_ms + 6,
                    acknowledged: false,
                }),
            },
        },
    ];
    for ev in mac_events {
        mac_tx.push_host_event(ev).await;
    }

    let win_events = vec![
        EventEnvelope {
            host_id: "host-win11".into(),
            event_seq: 1,
            project_id: Some("p-win".into()),
            task_id: Some("t-win-1".into()),
            session_id: None,
            ts_ms: now_ms + 1,
            causality_cmd_id: None,
            event: DomainEvent::TaskCreated {
                task: sample_task(
                    "host-win11",
                    "p-win",
                    "t-win-1",
                    "Win11 渲染管线调优",
                    None,
                    now_ms + 1,
                ),
            },
        },
        EventEnvelope {
            host_id: "host-win11".into(),
            event_seq: 2,
            project_id: Some("p-win".into()),
            task_id: Some("t-win-1".into()),
            session_id: None,
            ts_ms: now_ms + 2,
            causality_cmd_id: None,
            event: DomainEvent::ApprovalRequested {
                approval_id: "appr-win-1".into(),
                risk: RiskLevel::High,
                tool_name: "PowerShell".into(),
                input_json: r#"{"command":"cargo build --release"}"#.into(),
                supports_updated_input: false,
                session_trust_prefix: None,
                hibernated: false,
            },
        },
    ];
    for ev in win_events {
        win_tx.push_host_event(ev).await;
    }

    wait_until_cursor(&replica, "host-mac", 6).await;
    wait_until_cursor(&replica, "host-win11", 2).await;

    let tray_state = pool
        .compute_tray_badge_state(now_ms + 100)
        .await
        .expect("compute tray state");
    // Unmuted items = appr-mac-1 + esc-mac-1 + appr-win-1 = 3 (appr-mac-muted excluded!)
    assert_eq!(tray_state.pending_count, 3);
    assert_eq!(tray_state.urgent_escalation_count, 1);
    assert_eq!(tray_state.online_host_count, 2);
    assert_eq!(tray_state.total_host_count, 2);
    assert!(tray_state.tooltip.contains("待处理 3 项"));
    assert!(tray_state.tooltip.contains("含 1 项监督升级"));

    let sink = Arc::new(InMemoryNativeTraySink::new());
    let coord = NativeShellCoordinator::new(sink.clone());
    assert!(coord.sync_tray_badge(tray_state.clone()));
    assert!(!coord.sync_tray_badge(tray_state.clone()));
    assert_eq!(sink.history().len(), 1);

    let inbox = pool
        .list_unified_inbox(None, now_ms + 100)
        .await
        .expect("list inbox");
    let quick_queue = filter_quick_approval_queue(&inbox);
    assert_eq!(quick_queue.len(), 3);
    assert!(!quick_queue[0].muted);
    assert!(!quick_queue[1].muted);
    assert!(quick_queue[2].muted);
    assert_eq!(quick_queue[2].approval_id.as_deref(), Some("appr-mac-muted"));

    // Resolve both unmuted approvals + take Win11 offline -> tray count & online count drop cleanly
    mac_tx
        .push_host_event(EventEnvelope {
            host_id: "host-mac".into(),
            event_seq: 7,
            project_id: Some("p-mac".into()),
            task_id: Some("t-mac-unmuted".into()),
            session_id: None,
            ts_ms: now_ms + 200,
            causality_cmd_id: None,
            event: DomainEvent::ApprovalResolved {
                approval_id: "appr-mac-1".into(),
                decision: ApprovalResolution::AllowOnce,
                decided_by: "desktop-quick-approval".into(),
                updated_input_json: None,
            },
        })
        .await;
    win_tx
        .push_host_event(EventEnvelope {
            host_id: "host-win11".into(),
            event_seq: 3,
            project_id: Some("p-win".into()),
            task_id: Some("t-win-1".into()),
            session_id: None,
            ts_ms: now_ms + 201,
            causality_cmd_id: None,
            event: DomainEvent::ApprovalResolved {
                approval_id: "appr-win-1".into(),
                decision: ApprovalResolution::AllowOnce,
                decided_by: "desktop-quick-approval".into(),
                updated_input_json: None,
            },
        })
        .await;
    wait_until_cursor(&replica, "host-mac", 7).await;
    wait_until_cursor(&replica, "host-win11", 3).await;

    win_tx.set_route(ConnectionPhase::Offline, RouteTier::Offline, None);
    // Allow controller route watch loop to observe the offline transition
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let state = pool
            .compute_tray_badge_state(now_ms + 300)
            .await
            .expect("poll tray");
        if state.online_host_count == 1 {
            break;
        }
        assert!(Instant::now() < deadline, "timed out waiting for offline host count");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    let updated = pool
        .compute_tray_badge_state(now_ms + 300)
        .await
        .expect("recompute tray");
    assert_eq!(updated.pending_count, 1); // only esc-mac-1 remains unmuted
    assert_eq!(updated.urgent_escalation_count, 1);
    assert_eq!(updated.online_host_count, 1);
    assert_eq!(updated.total_host_count, 2);
    assert!(coord.sync_tray_badge(updated.clone()));
    assert_eq!(sink.history().len(), 2);
    assert_eq!(sink.latest(), Some(updated));

    // Also verify pool.search_global supplements task/project title hits cleanly
    let (title_hits, offline_partial) = pool
        .search_global("渲染管线", None, 20)
        .await
        .expect("title search");
    assert!(!offline_partial);
    assert!(
        title_hits
            .iter()
            .any(|h| h.host_id == "host-win11" && h.task_id.as_deref() == Some("t-win-1"))
    );

    pool.shutdown().await;
}

#[test]
fn s31_hybrid_search_merge_deduplicates_by_host_and_event_seq_and_empty_tray() {
    let empty_tray = synthesize_native_tray_badge_state(&[], &HashMap::new(), &[]);
    assert_eq!(empty_tray.pending_count, 0);
    assert_eq!(empty_tray.tooltip, "CC-AGENT · 尚未配对宿主机");

    let local = vec![
        SearchHit {
            host_id: "host-mac".into(),
            event_seq: 42,
            project_id: Some("p1".into()),
            task_id: Some("t1".into()),
            kind: "message_completed".into(),
            ts_ms: 2000,
            snippet: "local hot cache snippet".into(),
            task_title: None,
            host_alias: Some("MacBook-Pro".into()),
        },
        SearchHit {
            host_id: "host-win11".into(),
            event_seq: 0,
            project_id: Some("p-win".into()),
            task_id: Some("t-win".into()),
            kind: "task_title".into(),
            ts_ms: 1500,
            snippet: "Win11 任务标题命中".into(),
            task_title: Some("Win11 任务标题命中".into()),
            host_alias: Some("Win11-Workstation".into()),
        },
    ];
    let remote = vec![
        SearchHit {
            host_id: "host-mac".into(),
            event_seq: 42,
            project_id: Some("p1".into()),
            task_id: Some("t1".into()),
            kind: "message_completed".into(),
            ts_ms: 2000,
            snippet: "remote full FTS5 snippet".into(),
            task_title: Some("核心引擎".into()),
            host_alias: Some("MacBook-Pro".into()),
        },
        SearchHit {
            host_id: "host-mac".into(),
            event_seq: 99,
            project_id: Some("p1".into()),
            task_id: Some("t2".into()),
            kind: "tool_called".into(),
            ts_ms: 3000,
            snippet: "remote older host-only hit".into(),
            task_title: Some("远程补齐任务".into()),
            host_alias: Some("MacBook-Pro".into()),
        },
    ];

    let merged = merge_hybrid_search_hits(local, remote, 10);
    assert_eq!(merged.len(), 3);
    assert_eq!(merged[0].event_seq, 99);
    assert_eq!(merged[1].event_seq, 42);
    assert_eq!(merged[1].snippet, "remote full FTS5 snippet");
    assert_eq!(merged[1].task_title.as_deref(), Some("核心引擎"));
    assert_eq!(merged[2].event_seq, 0);

    let hosts = vec![HostSummary {
        host_id: "host-mac".into(),
        alias: "MacBook-Pro".into(),
        os_kind: "macos".into(),
        online: true,
        rtt_ms: Some(1),
        route_tier: Some("tier0_ipc".into()),
        last_event_seq: 99,
        authorized_device_count: 1,
    }];
    let zero_pending = synthesize_native_tray_badge_state(&hosts, &HashMap::new(), &[]);
    assert_eq!(zero_pending.pending_count, 0);
    assert_eq!(zero_pending.online_host_count, 1);
    assert!(zero_pending.tooltip.contains("无待办项"));

    let items = vec![UnifiedInboxItem {
        item_id: "host-mac:plan:p1".into(),
        host_id: "host-mac".into(),
        host_alias: "MacBook-Pro".into(),
        project_id: "p1".into(),
        task_id: "t1".into(),
        task_title: "Plan".into(),
        kind: UnifiedInboxKind::Plan,
        urgency_rank: 2,
        summary: "Plan".into(),
        muted: false,
        created_at_ms: 1000,
        approval_id: None,
        plan_id: Some("p1".into()),
        proposal_id: None,
        asset_blake3_hex: None,
        escalation_id: None,
    }];
    assert!(filter_quick_approval_queue(&items).is_empty());
}
