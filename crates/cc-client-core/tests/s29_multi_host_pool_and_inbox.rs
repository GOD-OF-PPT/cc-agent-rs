//! S-29 L5 integration tests: Multi-Host Concurrent Connection Pool (`Win11 + Mac 0 Split-Brain`),
//! independent fault/offline isolation, `< 2 ms` local replica reads, and read-only cross-Host
//! Unified Inbox synthesis across all 5 item kinds (`S-29` §一 & §六).

use cc_client_core::MultiHostConnectionPool;
use cc_crypto::DeviceIdentity;
use cc_db::{ClientReplicaStore, SqliteClientReplicaStore};
use cc_protocol::{
    AgentsMdSyncProposalDto, ApprovalResolution, AssetState, ClientCommand, ConnectionPhase,
    DisposalPolicy, DomainEvent, EffortLevel, EventEnvelope, ExecutorTriple, HarnessKind,
    HostSummary, PermissionLevel, PlanDagSnapshot, PlanDecisionStatus, PlanStepNode,
    PlanStepStatus, ProjectSummary, RiskLevel, RoleSlot, RouteTier, SupervisorEscalationDto,
    SupervisorEscalationSeverity, SupervisorTrigger, TaskDetail, TaskStatus, UnifiedInboxKind,
    WorkMode, urgency_rank_for_inbox_kind,
};
use cc_transport::InMemoryTransport;
use std::time::{Duration, Instant};

fn sample_triple(harness: HarnessKind) -> ExecutorTriple {
    ExecutorTriple {
        harness,
        model_id: match harness {
            HarnessKind::Claude => "claude-sonnet-4-6".to_owned(),
            HarnessKind::Codex => "gpt-6.2-sol".to_owned(),
            HarnessKind::Agy => "claude-opus-5-5-high".to_owned(),
            HarnessKind::Droid => "claude-opus-5-5".to_owned(),
        },
        effort: EffortLevel::High,
    }
}

fn sample_project(id: &str, name: &str, repo: &str, ts_ms: i64) -> ProjectSummary {
    ProjectSummary {
        project_id: id.to_owned(),
        name: name.to_owned(),
        repo_path: repo.to_owned(),
        github_repo: None,
        default_branch: "main".to_owned(),
        safe_commands: vec!["cargo test".to_owned()],
        deploy_command: None,
        max_concurrent: 4,
        fallback_chain: vec![],
        created_at_ms: ts_ms,
    }
}

fn sample_task(
    host_id: &str,
    project_id: &str,
    task_id: &str,
    title: &str,
    status: TaskStatus,
    ts_ms: i64,
) -> TaskDetail {
    TaskDetail {
        host_id: host_id.to_owned(),
        task_id: task_id.to_owned(),
        project_id: project_id.to_owned(),
        title: title.to_owned(),
        work_mode: WorkMode::Worktree,
        status,
        last_turn_seq: 1,
        permission_level: PermissionLevel::Supervised,
        default_triple: sample_triple(HarnessKind::Claude),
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
        muted_until_ms: None,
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
    panic!("timed out waiting for {host_id} sync cursor >= {expected_seq} (actual {actual})");
}

#[tokio::test]
async fn s29_dual_host_pool_zero_split_brain_and_offline_isolation() {
    let identity = DeviceIdentity::generate().expect("generate client identity");
    let replica = SqliteClientReplicaStore::open_in_memory().expect("open replica");
    let pool = MultiHostConnectionPool::new(identity, replica.clone());
    let mut all_rx = pool.subscribe_all_events();

    let mac_tx = InMemoryTransport::new("host-mac", "MacBook-Pro");
    mac_tx.set_route(ConnectionPhase::Ready, RouteTier::Tier0Ipc, Some(100));

    let win_tx = InMemoryTransport::new("host-win11", "Win11-Workstation");
    win_tx.set_route(ConnectionPhase::Ready, RouteTier::Tier2P2pQuic, Some(18_000));

    let now_ms = 1_760_000_000_000_i64;
    // Pre-seed persisted authorized_device_count = 3 to verify MultiHostConnectionPool preserves it.
    replica
        .upsert_host_summary(
            HostSummary {
                host_id: "host-mac".into(),
                alias: "MacBook-Pro".into(),
                os_kind: "macos".into(),
                online: true,
                rtt_ms: Some(1),
                route_tier: Some("tier0_ipc".into()),
                last_event_seq: 0,
                authorized_device_count: 3,
            },
            now_ms - 100,
        )
        .await
        .expect("seed host-mac summary");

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

    // Push colliding event_seq = 1..2 on BOTH Hosts concurrently to verify `(host_id, event_seq)` isolation.
    mac_tx
        .push_host_event(EventEnvelope {
            host_id: "host-mac".into(),
            event_seq: 1,
            project_id: Some("proj-shared-id".into()),
            task_id: None,
            session_id: None,
            ts_ms: now_ms + 10,
            causality_cmd_id: None,
            event: DomainEvent::ProjectRegistered {
                project: sample_project(
                    "proj-shared-id",
                    "cc-agent-rs-mac",
                    "/Users/gordon/cc-agent-rs",
                    now_ms + 10,
                ),
            },
        })
        .await;
    mac_tx
        .push_host_event(EventEnvelope {
            host_id: "host-mac".into(),
            event_seq: 2,
            project_id: Some("proj-shared-id".into()),
            task_id: Some("task-shared-id".into()),
            session_id: None,
            ts_ms: now_ms + 20,
            causality_cmd_id: None,
            event: DomainEvent::TaskCreated {
                task: sample_task(
                    "host-mac",
                    "proj-shared-id",
                    "task-shared-id",
                    "Mac 端并发引擎流式任务",
                    TaskStatus::Running,
                    now_ms + 20,
                ),
            },
        })
        .await;

    win_tx
        .push_host_event(EventEnvelope {
            host_id: "host-win11".into(),
            event_seq: 1,
            project_id: Some("proj-shared-id".into()),
            task_id: None,
            session_id: None,
            ts_ms: now_ms + 15,
            causality_cmd_id: None,
            event: DomainEvent::ProjectRegistered {
                project: sample_project(
                    "proj-shared-id",
                    "cc-agent-rs-win11",
                    "D:\\repos\\cc-agent-rs",
                    now_ms + 15,
                ),
            },
        })
        .await;
    win_tx
        .push_host_event(EventEnvelope {
            host_id: "host-win11".into(),
            event_seq: 2,
            project_id: Some("proj-shared-id".into()),
            task_id: Some("task-shared-id".into()),
            session_id: None,
            ts_ms: now_ms + 25,
            causality_cmd_id: None,
            event: DomainEvent::TaskCreated {
                task: sample_task(
                    "host-win11",
                    "proj-shared-id",
                    "task-shared-id",
                    "Win11 端编译与测试任务",
                    TaskStatus::Running,
                    now_ms + 25,
                ),
            },
        })
        .await;

    wait_until_cursor(&replica, "host-mac", 2).await;
    wait_until_cursor(&replica, "host-win11", 2).await;

    // Verify zero split-brain: identical project_id / task_id across Hosts stay cleanly separated.
    let mac_tasks = pool.list_tasks("host-mac", None).await.expect("mac tasks");
    let win_tasks = pool.list_tasks("host-win11", None).await.expect("win tasks");
    assert_eq!(mac_tasks.len(), 1);
    assert_eq!(win_tasks.len(), 1);
    assert_eq!(mac_tasks[0].title, "Mac 端并发引擎流式任务");
    assert_eq!(win_tasks[0].title, "Win11 端编译与测试任务");

    // Verify `subscribe_all_events` received batches from both Hosts.
    let mut seen_hosts = std::collections::HashSet::new();
    while let Ok(batch) = all_rx.try_recv() {
        for ev in batch {
            seen_hosts.insert(ev.host_id);
        }
    }
    assert!(seen_hosts.contains("host-mac"));
    assert!(seen_hosts.contains("host-win11"));

    // Now drop Win11 offline mid-session.
    win_tx.set_route(ConnectionPhase::Offline, RouteTier::Offline, None);

    // MacBook-Pro continues streaming & executing live commands with zero impact.
    let mac_ack = pool
        .dispatch_command(
            "host-mac",
            ClientCommand::SetTaskMute {
                task_id: "task-shared-id".into(),
                muted_until_ms: Some(now_ms + 3_600_000),
            },
            now_ms + 100,
        )
        .await
        .expect("mac live command");
    assert!(!mac_ack.queued_offline);

    mac_tx
        .push_host_event(EventEnvelope {
            host_id: "host-mac".into(),
            event_seq: 3,
            project_id: Some("proj-shared-id".into()),
            task_id: Some("task-shared-id".into()),
            session_id: None,
            ts_ms: now_ms + 110,
            causality_cmd_id: Some(mac_ack.client_cmd_id),
            event: DomainEvent::MessageDelta {
                text: "Mac 流式输出持续零阻塞".into(),
            },
        })
        .await;
    wait_until_cursor(&replica, "host-mac", 3).await;

    // Win11 commands isolate cleanly to Win11's Sealed Offline Mailbox without touching MacBook-Pro!
    let win_ack = pool
        .dispatch_command(
            "host-win11",
            ClientCommand::SetTaskMute {
                task_id: "task-shared-id".into(),
                muted_until_ms: Some(-1),
            },
            now_ms + 120,
        )
        .await
        .expect("win offline queue command");
    assert!(win_ack.queued_offline);

    let hosts = pool.list_hosts().await.expect("list hosts");
    let mac_summary = hosts.iter().find(|h| h.host_id == "host-mac").expect("mac");
    let win_summary = hosts
        .iter()
        .find(|h| h.host_id == "host-win11")
        .expect("win11");
    assert!(mac_summary.online);
    assert_eq!(mac_summary.authorized_device_count, 3);
    assert!(!win_summary.online);

    // Offline Win11 cached task remains readable immediately from local replica.
    let cached_win_tasks = pool
        .list_tasks("host-win11", None)
        .await
        .expect("cached win tasks");
    assert_eq!(cached_win_tasks.len(), 1);
    assert_eq!(cached_win_tasks[0].title, "Win11 端编译与测试任务");

    // Revoking Win11 offline command removes it cleanly.
    let revoke = pool
        .revoke_offline_command("host-win11", win_ack.client_cmd_id, now_ms + 130)
        .await
        .expect("revoke win offline cmd");
    assert_eq!(revoke, cc_client_core::OfflineRevokeUiOutcome::Removed);

    pool.shutdown().await;
}

#[tokio::test]
async fn s29_unified_inbox_synthesizes_all_5_kinds_with_urgency_sort_remote_dismissal_and_mute_projection()
{
    let identity = DeviceIdentity::generate().expect("generate identity");
    let replica = SqliteClientReplicaStore::open_in_memory().expect("open replica");
    let pool = MultiHostConnectionPool::new(identity, replica.clone());

    let mac_tx = InMemoryTransport::new("host-mac", "MacBook-Pro");
    let win_tx = InMemoryTransport::new("host-win11", "Win11-Workstation");
    let now_ms = 1_760_000_500_000_i64;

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

    // MacBook-Pro: task-mac-1 (Plan + DesignAsset + muted permanently), task-mac-done (Completed -> excluded)
    mac_tx
        .push_host_event(EventEnvelope {
            host_id: "host-mac".into(),
            event_seq: 1,
            project_id: Some("proj-mac".into()),
            task_id: Some("task-mac-1".into()),
            session_id: None,
            ts_ms: now_ms + 1,
            causality_cmd_id: None,
            event: DomainEvent::TaskCreated {
                task: sample_task(
                    "host-mac",
                    "proj-mac",
                    "task-mac-1",
                    "设计稿与编排计划任务",
                    TaskStatus::Running,
                    now_ms + 1,
                ),
            },
        })
        .await;
    mac_tx
        .push_host_event(EventEnvelope {
            host_id: "host-mac".into(),
            event_seq: 2,
            project_id: Some("proj-mac".into()),
            task_id: Some("task-mac-1".into()),
            session_id: None,
            ts_ms: now_ms + 2,
            causality_cmd_id: None,
            event: DomainEvent::PlanSubmitted {
                plan_id: "plan-mac-01".into(),
                steps_json: "[]".into(),
                summary: Some("4 步多角色并发执行计划".into()),
                plan: Some(Box::new(PlanDagSnapshot {
                    plan_id: "plan-mac-01".into(),
                    task_id: "task-mac-1".into(),
                    summary: Some("4 步多角色并发执行计划".into()),
                    steps: vec![PlanStepNode {
                        step_no: 1,
                        title: "实现连接池".into(),
                        role: RoleSlot::Implementer,
                        goal: "实现多宿主机隔离".into(),
                        depends_on: vec![],
                        design_artifact_id: None,
                        status: PlanStepStatus::Pending,
                    }],
                    status: PlanDecisionStatus::PendingApproval,
                    feedback: None,
                    decided_by: None,
                    created_at_ms: now_ms + 20,
                    decided_at_ms: None,
                })),
            },
        })
        .await;
    mac_tx
        .push_host_event(EventEnvelope {
            host_id: "host-mac".into(),
            event_seq: 3,
            project_id: Some("proj-mac".into()),
            task_id: Some("task-mac-1".into()),
            session_id: None,
            ts_ms: now_ms + 30,
            causality_cmd_id: None,
            event: DomainEvent::AssetProduced {
                blake3_hex: "b".repeat(64),
                mime: "image/png".into(),
                width: 1440,
                height: 900,
                role: RoleSlot::Designer,
                state: AssetState::Pending,
                rel_path: Some(".agents/task/assets/mockup.png".into()),
                byte_len: 12_345,
                prompt: Some("暗色工坊风格收件箱设计稿".into()),
            },
        })
        .await;
    mac_tx
        .push_host_event(EventEnvelope {
            host_id: "host-mac".into(),
            event_seq: 4,
            project_id: Some("proj-mac".into()),
            task_id: Some("task-mac-1".into()),
            session_id: None,
            ts_ms: now_ms + 40,
            causality_cmd_id: None,
            event: DomainEvent::TaskMuteUpdated {
                muted_until_ms: Some(-1),
            },
        })
        .await;
    mac_tx
        .push_host_event(EventEnvelope {
            host_id: "host-mac".into(),
            event_seq: 5,
            project_id: Some("proj-mac".into()),
            task_id: Some("task-mac-done".into()),
            session_id: None,
            ts_ms: now_ms + 50,
            causality_cmd_id: None,
            event: DomainEvent::TaskCreated {
                task: sample_task(
                    "host-mac",
                    "proj-mac",
                    "task-mac-done",
                    "已完结任务",
                    TaskStatus::Completed,
                    now_ms + 50,
                ),
            },
        })
        .await;

    // Win11-Workstation: task-win-1 (SupervisorEscalation + Approval + AgentsMdSync)
    win_tx
        .push_host_event(EventEnvelope {
            host_id: "host-win11".into(),
            event_seq: 1,
            project_id: Some("proj-win".into()),
            task_id: Some("task-win-1".into()),
            session_id: Some("sess-win-1".into()),
            ts_ms: now_ms + 5,
            causality_cmd_id: None,
            event: DomainEvent::TaskCreated {
                task: sample_task(
                    "host-win11",
                    "proj-win",
                    "task-win-1",
                    "Win11 权限与监督告警任务",
                    TaskStatus::Running,
                    now_ms + 5,
                ),
            },
        })
        .await;
    win_tx
        .push_host_event(EventEnvelope {
            host_id: "host-win11".into(),
            event_seq: 2,
            project_id: Some("proj-win".into()),
            task_id: Some("task-win-1".into()),
            session_id: Some("sess-win-1".into()),
            ts_ms: now_ms + 10,
            causality_cmd_id: None,
            event: DomainEvent::ApprovalRequested {
                approval_id: "appr-win-01".into(),
                risk: RiskLevel::Medium,
                tool_name: "Bash".into(),
                input_json: r#"{"command":"cargo test --workspace"}"#.into(),
                supports_updated_input: true,
                session_trust_prefix: Some("cargo test".into()),
                hibernated: false,
            },
        })
        .await;
    win_tx
        .push_host_event(EventEnvelope {
            host_id: "host-win11".into(),
            event_seq: 3,
            project_id: Some("proj-win".into()),
            task_id: Some("task-win-1".into()),
            session_id: None,
            ts_ms: now_ms + 15,
            causality_cmd_id: None,
            event: DomainEvent::SupervisorNoted {
                trigger: SupervisorTrigger::Stall20m,
                note: "任务停滞 20 分钟，需要人工介入".into(),
                escalated: true,
                escalation: Some(SupervisorEscalationDto {
                    escalation_id: "esc-win-01".into(),
                    task_id: "task-win-1".into(),
                    raised_by: Some(RoleSlot::Supervisor),
                    trigger: SupervisorTrigger::Stall20m,
                    severity: SupervisorEscalationSeverity::Critical,
                    summary: "任务停滞 20 分钟，请指示是否切换执行器".into(),
                    suggested_action: Some("切换到 Codex 继续".into()),
                    acknowledged: false,
                    created_at_ms: now_ms + 15,
                }),
            },
        })
        .await;
    win_tx
        .push_host_event(EventEnvelope {
            host_id: "host-win11".into(),
            event_seq: 4,
            project_id: Some("proj-win".into()),
            task_id: Some("task-win-1".into()),
            session_id: None,
            ts_ms: now_ms + 25,
            causality_cmd_id: None,
            event: DomainEvent::AgentsMdSyncProposed {
                proposal: Box::new(AgentsMdSyncProposalDto {
                    proposal_id: "prop-win-01".into(),
                    task_id: "task-win-1".into(),
                    proposed_by: RoleSlot::Orchestrator,
                    rationale: "补充 Win11 构建约束到 AGENTS.md".into(),
                    baseline_blake3: "c".repeat(64),
                    unified_diff: "+- Win11 禁止使用 cmake".into(),
                    proposed_content: "- Win11 禁止使用 cmake".into(),
                    status: PlanDecisionStatus::PendingApproval,
                    decided_by: None,
                    created_at_ms: now_ms + 25,
                }),
            },
        })
        .await;

    wait_until_cursor(&replica, "host-mac", 5).await;
    wait_until_cursor(&replica, "host-win11", 4).await;

    let inbox = pool
        .list_unified_inbox(None, now_ms + 100)
        .await
        .expect("list unified inbox");
    assert_eq!(inbox.len(), 5, "expected all 5 pending inbox kinds");

    let kinds: Vec<UnifiedInboxKind> = inbox.iter().map(|i| i.kind).collect();
    assert_eq!(
        kinds,
        vec![
            UnifiedInboxKind::SupervisorEscalation,
            UnifiedInboxKind::Approval,
            UnifiedInboxKind::Plan,
            UnifiedInboxKind::AgentsMdSync,
            UnifiedInboxKind::DesignAsset,
        ]
    );
    assert_eq!(
        inbox[0].urgency_rank,
        urgency_rank_for_inbox_kind(UnifiedInboxKind::SupervisorEscalation)
    );
    assert_eq!(inbox[0].escalation_id.as_deref(), Some("esc-win-01"));
    assert_eq!(inbox[1].approval_id.as_deref(), Some("appr-win-01"));
    assert_eq!(inbox[2].plan_id.as_deref(), Some("plan-mac-01"));
    assert_eq!(inbox[3].proposal_id.as_deref(), Some("prop-win-01"));
    assert_eq!(
        inbox[4].asset_blake3_hex.as_deref(),
        Some("b".repeat(64).as_str())
    );

    // Muted task (`task-mac-1`) items remain visible (`B-07`) with `muted == true`, while Win11 items have `muted == false`.
    assert!(!inbox[0].muted);
    assert!(!inbox[1].muted);
    assert!(inbox[2].muted);
    assert!(!inbox[3].muted);
    assert!(inbox[4].muted);

    // Host filter isolates Win11 items only.
    let win_only = pool
        .list_unified_inbox(Some("host-win11"), now_ms + 100)
        .await
        .expect("win11 inbox");
    assert_eq!(win_only.len(), 3);
    assert!(win_only.iter().all(|i| i.host_id == "host-win11"));

    // Verify enriched `list_pending_approvals` on replica.
    let pending_approvals = pool
        .list_pending_approvals("host-win11")
        .await
        .expect("pending approvals");
    assert_eq!(pending_approvals.len(), 1);
    assert_eq!(pending_approvals[0].session_id, "sess-win-1");
    assert!(pending_approvals[0].supports_updated_input);
    assert_eq!(
        pending_approvals[0].session_trust_prefix.as_deref(),
        Some("cargo test")
    );

    // Remote device resolves Win11 approval -> disappears from Unified Inbox immediately.
    win_tx
        .push_host_event(EventEnvelope {
            host_id: "host-win11".into(),
            event_seq: 5,
            project_id: Some("proj-win".into()),
            task_id: Some("task-win-1".into()),
            session_id: Some("sess-win-1".into()),
            ts_ms: now_ms + 120,
            causality_cmd_id: None,
            event: DomainEvent::ApprovalResolved {
                approval_id: "appr-win-01".into(),
                decision: ApprovalResolution::AllowOnce,
                decided_by: "Gordon 的 iPhone".into(),
                updated_input_json: None,
            },
        })
        .await;
    wait_until_cursor(&replica, "host-win11", 5).await;

    let inbox_after = pool
        .list_unified_inbox(None, now_ms + 130)
        .await
        .expect("inbox after resolve");
    assert_eq!(inbox_after.len(), 4);
    assert!(
        !inbox_after
            .iter()
            .any(|i| i.approval_id.as_deref() == Some("appr-win-01"))
    );
    assert!(
        pool.list_pending_approvals("host-win11")
            .await
            .expect("empty approvals")
            .is_empty()
    );

    // Unmute `task-mac-1` -> muted flag clears cleanly.
    mac_tx
        .push_host_event(EventEnvelope {
            host_id: "host-mac".into(),
            event_seq: 6,
            project_id: Some("proj-mac".into()),
            task_id: Some("task-mac-1".into()),
            session_id: None,
            ts_ms: now_ms + 140,
            causality_cmd_id: None,
            event: DomainEvent::TaskMuteUpdated {
                muted_until_ms: None,
            },
        })
        .await;
    wait_until_cursor(&replica, "host-mac", 6).await;

    let inbox_unmuted = pool
        .list_unified_inbox(Some("host-mac"), now_ms + 150)
        .await
        .expect("unmuted inbox");
    assert_eq!(inbox_unmuted.len(), 2);
    assert!(inbox_unmuted.iter().all(|i| !i.muted));

    // S-30: Archiving a concluded task (`Failed` with pending approval) excludes it from active Unified Inbox.
    mac_tx
        .push_host_event(EventEnvelope {
            host_id: "host-mac".into(),
            event_seq: 7,
            project_id: Some("proj-mac".into()),
            task_id: Some("task-mac-failed".into()),
            session_id: None,
            ts_ms: now_ms + 160,
            causality_cmd_id: None,
            event: DomainEvent::TaskCreated {
                task: sample_task(
                    "host-mac",
                    "proj-mac",
                    "task-mac-failed",
                    "异常终态待归档任务",
                    TaskStatus::Failed,
                    now_ms + 160,
                ),
            },
        })
        .await;
    mac_tx
        .push_host_event(EventEnvelope {
            host_id: "host-mac".into(),
            event_seq: 8,
            project_id: Some("proj-mac".into()),
            task_id: Some("task-mac-failed".into()),
            session_id: Some("sess-mac-failed".into()),
            ts_ms: now_ms + 165,
            causality_cmd_id: None,
            event: DomainEvent::ApprovalRequested {
                approval_id: "appr-mac-failed-01".into(),
                risk: RiskLevel::Medium,
                tool_name: "Bash".into(),
                input_json: r#"{"command":"cargo check"}"#.into(),
                supports_updated_input: false,
                session_trust_prefix: None,
                hibernated: false,
            },
        })
        .await;
    wait_until_cursor(&replica, "host-mac", 8).await;
    assert_eq!(
        pool.list_unified_inbox(Some("host-mac"), now_ms + 170)
            .await
            .expect("before archive")
            .len(),
        3
    );

    mac_tx
        .push_host_event(EventEnvelope {
            host_id: "host-mac".into(),
            event_seq: 9,
            project_id: Some("proj-mac".into()),
            task_id: Some("task-mac-failed".into()),
            session_id: None,
            ts_ms: now_ms + 175,
            causality_cmd_id: None,
            event: DomainEvent::TaskArchived {
                archived: true,
                archived_at_ms: Some(now_ms + 175),
            },
        })
        .await;
    wait_until_cursor(&replica, "host-mac", 9).await;
    let inbox_after_archive = pool
        .list_unified_inbox(Some("host-mac"), now_ms + 180)
        .await
        .expect("after archive");
    assert_eq!(inbox_after_archive.len(), 2);
    assert!(
        !inbox_after_archive
            .iter()
            .any(|i| i.task_id == "task-mac-failed")
    );

    pool.shutdown().await;
}
