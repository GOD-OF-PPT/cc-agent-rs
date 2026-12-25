//! S-29 L4 integration tests: `SetTaskMute` persistence & idempotency (`tasks.muted_until_ms`,
//! zero migration), Host VAPID per-task mute + DND suppression (`B-07`), terminal-task live guard
//! & offline causality guard (`OfflineSkipReason::TaskTerminal`), and redacted `list_pending_approvals`.

use cc_adapters::{MockScenarioId, ScriptedMockHarness};
use cc_db::{HostMutation, HostStore, SqliteHostStore, StoredApprovalRecord};
use cc_engine::{
    CausalityVerdict, CausalityWorldSnapshot, CoalescingVapidEscalationNotifier,
    MinimalTaskStreamPump, StreamCommandOutcome, VapidEscalationOutcome, evaluate_stale_causality,
};
use cc_protocol::{
    ClientCommand, ClientCommandEnvelope, DisposalPolicy, DomainEvent, EffortLevel, ErrorCode,
    ExecutorTriple, HarnessKind, OfflineSkipReason, PermissionLevel, ProjectSummary, RiskLevel,
    TaskDetail, TaskStatus, WorkMode,
};
use std::sync::Arc;
use uuid::Uuid;

fn sample_triple() -> ExecutorTriple {
    ExecutorTriple {
        harness: HarnessKind::Claude,
        model_id: "claude-sonnet-4-6".to_owned(),
        effort: EffortLevel::High,
    }
}

async fn seed_project_and_task(
    store: &SqliteHostStore,
    host_id: &str,
    project_id: &str,
    task_id: &str,
    status: TaskStatus,
    now_ms: i64,
) {
    let project = ProjectSummary {
        project_id: project_id.to_owned(),
        name: "cc-agent-rs".to_owned(),
        repo_path: format!("/tmp/{project_id}"),
        github_repo: None,
        default_branch: "main".to_owned(),
        safe_commands: vec!["cargo test".to_owned()],
        deploy_command: None,
        max_concurrent: 4,
        fallback_chain: vec![],
        created_at_ms: now_ms,
    };
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "pk-client-s29",
            HostMutation::RegisterProject {
                project_id: project.project_id.clone(),
                name: project.name.clone(),
                repo_path: project.repo_path.clone(),
                github_repo: None,
                default_branch: project.default_branch.clone(),
                fallback_chain: vec![],
                created_at_ms: now_ms,
                event: DomainEvent::ProjectRegistered { project },
            },
        )
        .await
        .expect("register project");

    let task = TaskDetail {
        host_id: host_id.to_owned(),
        task_id: task_id.to_owned(),
        project_id: project_id.to_owned(),
        title: "S-29 静音与免打扰任务".to_owned(),
        work_mode: WorkMode::Worktree,
        status,
        last_turn_seq: 1,
        permission_level: PermissionLevel::Supervised,
        default_triple: sample_triple(),
        channel_id: Some("default".to_owned()),
        disposal_policy: DisposalPolicy::CreatePr,
        branch_name: Some("cc/s29-mute".to_owned()),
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
        created_at_ms: now_ms + 1,
        updated_at_ms: now_ms + 1,
    };
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "pk-client-s29",
            HostMutation::CreateTask {
                task_id: task.task_id.clone(),
                project_id: task.project_id.clone(),
                title: task.title.clone(),
                work_mode: task.work_mode,
                branch_name: task.branch_name.clone(),
                base_branch: task.base_branch.clone(),
                worktree_path: task.worktree_path.clone(),
                status: task.status,
                permission_level: task.permission_level,
                default_triple: task.default_triple.clone(),
                channel_id: task.channel_id.clone(),
                team_template_json: None,
                created_at_ms: now_ms + 1,
                event: DomainEvent::TaskCreated { task },
            },
        )
        .await
        .expect("create task");
}

#[tokio::test]
async fn s29_set_task_mute_idempotency_persistence_and_vapid_suppression() {
    let store = Arc::new(SqliteHostStore::open_in_memory("host-mac-s29").expect("open store"));
    let adapter = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Claude,
        MockScenarioId::HappyStream,
    ));
    let notifier = Arc::new(CoalescingVapidEscalationNotifier::new());
    let notifier_dyn: Arc<dyn cc_engine::VapidEscalationNotifier> = notifier.clone();
    let pump = MinimalTaskStreamPump::new("host-mac-s29", Arc::clone(&store), adapter)
        .with_vapid_notifier(notifier_dyn);
    let mut bcast = pump.subscribe();

    // Noon UTC base timestamp (`12:00:00`) so DND (23:00-08:00) is NOT active.
    let noon_ms: i64 = (12 * 3600) * 1_000;
    seed_project_and_task(
        &store,
        "host-mac-s29",
        "proj-s29",
        "task-s29-mute",
        TaskStatus::Running,
        noon_ms,
    )
    .await;

    // Configure overnight DND (23:00 -> 08:00) in Host settings.
    let mut settings = store.get_effective_settings().await.expect("settings");
    settings.dnd_start_hhmm = Some("23:00".to_owned());
    settings.dnd_end_hhmm = Some("08:00".to_owned());
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "pk-client-s29",
            HostMutation::UpdateHostSettings {
                settings,
                updated_at_ms: noon_ms + 5,
            },
        )
        .await
        .expect("update dnd");

    // 1. Mute for 1 hour -> persists to `tasks.muted_until_ms`, emits `TaskMuteUpdated`, dedupes cleanly.
    let mute_until_1h = noon_ms + 3_600_000;
    let cmd_id = Uuid::now_v7();
    let env = ClientCommandEnvelope {
        client_cmd_id: cmd_id,
        host_id: "host-mac-s29".into(),
        client_pubkey_hex: "pk-client-s29".into(),
        issued_at_ms: noon_ms + 10,
        command: ClientCommand::SetTaskMute {
            task_id: "task-s29-mute".into(),
            muted_until_ms: Some(mute_until_1h),
        },
        ed25519_sig_hex: None,
    };
    let out = pump
        .handle_command(env.clone(), noon_ms + 10)
        .await
        .expect("mute 1h");
    assert!(matches!(
        out,
        StreamCommandOutcome::TaskMuteUpdated {
            muted_until_ms: Some(v),
            ..
        } if v == mute_until_1h
    ));

    let dup = pump
        .handle_command(env, noon_ms + 11)
        .await
        .expect("duplicate mute");
    assert!(matches!(dup, StreamCommandOutcome::DuplicateIgnored { .. }));

    let persisted = store
        .get_task("task-s29-mute")
        .await
        .expect("get task")
        .expect("task exists");
    assert_eq!(persisted.muted_until_ms, Some(mute_until_1h));

    let ev = bcast.try_recv().expect("broadcast TaskMuteUpdated");
    assert_eq!(
        ev.event,
        DomainEvent::TaskMuteUpdated {
            muted_until_ms: Some(mute_until_1h)
        }
    );

    // 2. While muted (`noon + 60s < mute_until_1h`), VAPID wakeup is suppressed by task mute.
    let v1 = pump
        .dispatch_task_vapid_wakeup("task-s29-mute", noon_ms + 60_000)
        .await;
    assert!(matches!(
        v1,
        VapidEscalationOutcome::SuppressedTaskMuted {
            muted_until_ms,
            ..
        } if muted_until_ms == mute_until_1h
    ));

    // 3. After mute window expires (`mute_until_1h + 1s`, still outside DND), VAPID dispatches normally.
    let v2 = pump
        .dispatch_task_vapid_wakeup("task-s29-mute", mute_until_1h + 1_000)
        .await;
    assert!(matches!(v2, VapidEscalationOutcome::Dispatched { .. }));

    // 4. Permanent mute (`-1`) suppresses indefinitely.
    pump.handle_command(
        ClientCommandEnvelope {
            client_cmd_id: Uuid::now_v7(),
            host_id: "host-mac-s29".into(),
            client_pubkey_hex: "pk-client-s29".into(),
            issued_at_ms: mute_until_1h + 2_000,
            command: ClientCommand::SetTaskMute {
                task_id: "task-s29-mute".into(),
                muted_until_ms: Some(-1),
            },
            ed25519_sig_hex: None,
        },
        mute_until_1h + 2_000,
    )
    .await
    .expect("permanent mute");
    let v3 = pump
        .dispatch_task_vapid_wakeup("task-s29-mute", mute_until_1h + 90_000_000)
        .await;
    assert!(matches!(
        v3,
        VapidEscalationOutcome::SuppressedTaskMuted {
            muted_until_ms: -1,
            ..
        }
    ));

    // 5. Clear mute (`None`) -> dispatches outside DND, suppressed inside DND (23:30 UTC).
    pump.handle_command(
        ClientCommandEnvelope {
            client_cmd_id: Uuid::now_v7(),
            host_id: "host-mac-s29".into(),
            client_pubkey_hex: "pk-client-s29".into(),
            issued_at_ms: mute_until_1h + 30_000,
            command: ClientCommand::SetTaskMute {
                task_id: "task-s29-mute".into(),
                muted_until_ms: None,
            },
            ed25519_sig_hex: None,
        },
        mute_until_1h + 30_000,
    )
    .await
    .expect("clear mute");
    let unmuted_task = store
        .get_task("task-s29-mute")
        .await
        .expect("get unmuted")
        .expect("task");
    assert_eq!(unmuted_task.muted_until_ms, None);

    let v4 = pump
        .dispatch_task_vapid_wakeup("task-s29-mute", mute_until_1h + 40_000)
        .await;
    assert!(matches!(v4, VapidEscalationOutcome::Dispatched { .. }));

    let dnd_night_ms: i64 = (23 * 3600 + 30 * 60) * 1_000;
    let v5 = pump
        .dispatch_task_vapid_wakeup("task-s29-mute", dnd_night_ms)
        .await;
    assert!(matches!(v5, VapidEscalationOutcome::SuppressedDnd { .. }));
    assert!(notifier.recorded_outcomes().len() >= 5);
}

#[tokio::test]
async fn s29_set_task_mute_rejects_terminal_live_and_skips_offline_terminal() {
    let store = Arc::new(SqliteHostStore::open_in_memory("host-mac-term").expect("open store"));
    let adapter = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Claude,
        MockScenarioId::HappyStream,
    ));
    let pump = MinimalTaskStreamPump::new("host-mac-term", Arc::clone(&store), adapter);
    let now_ms = 1_760_000_000_000_i64;

    seed_project_and_task(
        &store,
        "host-mac-term",
        "proj-term",
        "task-completed",
        TaskStatus::Completed,
        now_ms,
    )
    .await;

    // Live command on terminal task returns structured `TASK_ALREADY_IDLE`.
    let err = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-mac-term".into(),
                client_pubkey_hex: "pk-client-s29".into(),
                issued_at_ms: now_ms + 10,
                command: ClientCommand::SetTaskMute {
                    task_id: "task-completed".into(),
                    muted_until_ms: Some(-1),
                },
                ed25519_sig_hex: None,
            },
            now_ms + 10,
        )
        .await
        .expect_err("terminal task mute must fail");
    assert_eq!(err.code, ErrorCode::TaskAlreadyIdle);
    assert!(err.summary.contains("已完结任务"));

    // Offline Stale Causality Guard skips stale `SetTaskMute` with `OfflineSkipReason::TaskTerminal`.
    let world = CausalityWorldSnapshot::from_host_store(store.as_ref())
        .await
        .expect("hydrate world");
    let verdict = evaluate_stale_causality(
        &ClientCommand::SetTaskMute {
            task_id: "task-completed".into(),
            muted_until_ms: Some(-1),
        },
        &world,
    );
    assert_eq!(
        verdict,
        CausalityVerdict::Stale {
            reason: OfflineSkipReason::TaskTerminal,
            restored_draft: None,
            task_id: Some("task-completed".to_owned()),
        }
    );

    // Retryable `TaskStatus::Failed` is NOT terminal (`domain-spec.md` §1.3 / `FD-6.2`):
    // both live `SetTaskMute` and offline causality guard MUST allow muting/unmuting it.
    seed_project_and_task(
        &store,
        "host-mac-term",
        "proj-failed",
        "task-failed",
        TaskStatus::Failed,
        now_ms + 20,
    )
    .await;

    let failed_world = CausalityWorldSnapshot::from_host_store(store.as_ref())
        .await
        .expect("hydrate failed world");
    assert_eq!(
        evaluate_stale_causality(
            &ClientCommand::SetTaskMute {
                task_id: "task-failed".into(),
                muted_until_ms: Some(-1),
            },
            &failed_world,
        ),
        CausalityVerdict::Fresh
    );

    let failed_mute = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-mac-term".into(),
                client_pubkey_hex: "pk-client-s29".into(),
                issued_at_ms: now_ms + 30,
                command: ClientCommand::SetTaskMute {
                    task_id: "task-failed".into(),
                    muted_until_ms: Some(-1),
                },
                ed25519_sig_hex: None,
            },
            now_ms + 30,
        )
        .await
        .expect("failed task must allow SetTaskMute");
    assert!(matches!(
        failed_mute,
        StreamCommandOutcome::TaskMuteUpdated {
            muted_until_ms: Some(-1),
            ..
        }
    ));
}

#[tokio::test]
async fn s29_list_pending_approvals_redacts_secrets_and_matches_protocol_dto() {
    let store = Arc::new(SqliteHostStore::open_in_memory("host-mac-appr").expect("open store"));
    let adapter = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Claude,
        MockScenarioId::HappyStream,
    ));
    let pump = MinimalTaskStreamPump::new("host-mac-appr", Arc::clone(&store), adapter);
    let now_ms = 1_760_000_000_000_i64;

    seed_project_and_task(
        &store,
        "host-mac-appr",
        "proj-appr",
        "task-appr-1",
        TaskStatus::AwaitingApproval,
        now_ms,
    )
    .await;

    let synthetic_token = ["s", "k", "-live-0123456789abcdefghij"].concat();
    store
        .create_pending_approval(
            StoredApprovalRecord {
                approval_id: "appr-s29-redact".into(),
                task_id: "task-appr-1".into(),
                session_id: "sess-1".into(),
                risk_level: RiskLevel::High,
                tool_name: "Bash".into(),
                input_json: format!(r#"{{"command":"curl -H 'Authorization: Bearer {synthetic_token}' https://example.com"}}"#),
                supports_rewrite: true,
                session_trust_prefix: None,
                hibernated: false,
                status: "pending".into(),
                updated_input_json: None,
                decided_by_client: None,
                created_at_ms: now_ms + 50,
                resolved_at_ms: None,
            },
            Some("proj-appr".into()),
        )
        .await
        .expect("insert approval");

    let approvals = pump
        .list_pending_approvals(None)
        .await
        .expect("list pending approvals");
    assert_eq!(approvals.len(), 1);
    assert_eq!(approvals[0].approval_id, "appr-s29-redact");
    assert!(!approvals[0].input_json.contains(&synthetic_token));
    assert!(approvals[0].input_json.contains("[REDACTED]"));
}
