//! Vertical integration tests for `S-26` (`UC-13` / `B-04` / `B-07` / `FD-5`):
//! 1. `scenario-26-stateless-three-triggers-zero-idle-proc`:
//!    - Injectable `ManualSupervisorClock`: `15m` with 0 new events -> **0 wakeups, 0 subprocesses, 0 tokens**;
//!    - Appending new progress + advancing `15m` -> **1 stateless wakeup**, `.agents/task/supervisor.md`
//!      redacted write, immediate exit to **0 resident processes** (`zero_resident_process == true`);
//!    - Shared subscription `>= 80%` `Warning` -> `Shared Quota Guard` throttles to `45m (15m × 3)` + `EffortLevel::Low`;
//!    - Role whitelists (`Supervisor` -> `record_supervisor_note` / `request_changes` / `escalate_to_user`,
//!      `Orchestrator` -> `escalate_to_user`, `Implementer` -> `ROLE_DENIED`) & `FullAuto` `ReadOnly` lock;
//!    - `SqliteClientReplicaStore` hydration of `TaskDetail.team_topology.supervisor`.
//! 2. `scenario-26-single-flight-coalesce-and-20m-stall-escalation`:
//!    - Concurrent `Event` + `Periodic15m` while a patrol is in-flight coalesce into 1 single follow-up
//!      resumed flight (`peak_supervisor_procs == 1`, idle returns to `0`);
//!    - `20m` zero progress on active `Running` task triggers `Stall20m` watchdog -> `escalate_to_user`
//!      with `S-05` `15s` burst-coalesced + DND-aware VAPID notification.
//! 3. `scenario-26-escalation-banner-steer-and-dismiss` + `FD-6` Offline Causality Guard:
//!    - `ResolveSupervisorEscalation` steer injection, safe `pause_task -> PausedStandby`, dual-device
//!      calm convergence, and `EscalationAlreadyResolved` / `TaskTerminal` `restored_draft` preservation.

use cc_adapters::{MockScenarioId, MockTurnGate, ScriptedMockHarness, TurnApprovalHandler};
use cc_db::{
    ClientReplicaStore, HostMutation, HostStore, NewHostEvent, SqliteClientReplicaStore,
    SqliteHostStore,
};
use cc_engine::{
    CausalityVerdict, CausalityWorldSnapshot, CoalescingVapidEscalationNotifier,
    ManualSupervisorClock, MinimalTaskStreamPump, ReadOnlyEnforcingApprovalHandler,
    SUPERVISOR_DEFAULT_PERIODIC_MS, SUPERVISOR_STALL_WATCHDOG_MS,
    SUPERVISOR_THROTTLED_PERIODIC_MS, StreamCommandOutcome,
    SupervisorClock, TaskCommandOutcome, TaskManager, TaskManagerConfig, VapidEscalationOutcome,
    WorktreeLeaseManager, evaluate_stale_causality, read_scoped_task_artifact,
};
use cc_protocol::{
    BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID, ClientCommand, ClientCommandEnvelope, ClientForm,
    DomainEvent, EffortLevel, ExecutorTriple, HarnessKind, OfflineSkipReason, PermissionLevel,
    ProjectSummary, QuotaHealth, RoleSlot, SupervisorTrigger, TaskStatus, WorkMode,
    builtin_team_templates,
};
use rmcp::model::CallToolRequestParams;
use rmcp::serve_client;
use rmcp::service::{RoleClient, RunningService};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::process::Command;
use uuid::Uuid;

async fn init_temp_git_repo(prefix: &str) -> (PathBuf, PathBuf) {
    let base = std::env::temp_dir().join(format!("cc-{prefix}-{}", Uuid::now_v7().simple()));
    let repo = base.join("repo");
    let wt_root = base.join("worktrees");
    std::fs::create_dir_all(&repo).expect("mkdir repo");
    std::fs::create_dir_all(&wt_root).expect("mkdir wt");

    let run = |args: &[&str]| {
        let repo_c = repo.clone();
        let args_v: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
        async move {
            let out = Command::new("git")
                .current_dir(&repo_c)
                .args(&args_v)
                .output()
                .await
                .expect("run git");
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args_v,
                String::from_utf8_lossy(&out.stderr)
            );
        }
    };

    run(&["init", "-b", "main"]).await;
    run(&["config", "user.email", "test@cc-agent-rs.local"]).await;
    run(&["config", "user.name", "CC Test"]).await;
    std::fs::write(repo.join("README.md"), "# S-26 Stateless Supervisor\n").expect("write readme");
    run(&["add", "."]).await;
    run(&["commit", "-m", "initial commit"]).await;

    (base, repo)
}

async fn setup_store_and_project(
    host_id: &str,
    repo: &Path,
    wt_root: &Path,
    now_ms: i64,
) -> (Arc<SqliteHostStore>, TaskManager<SqliteHostStore>, String) {
    let store = Arc::new(
        SqliteHostStore::open_file(wt_root.join("host.sqlite3"), host_id)
            .expect("open WAL host store"),
    );
    let project_id = "proj-s26".to_owned();
    let project = ProjectSummary {
        project_id: project_id.clone(),
        name: "S26 Supervisor Repo".to_owned(),
        repo_path: repo.to_string_lossy().into_owned(),
        github_repo: Some("GOD-OF-PPT/cc-agent-rs".to_owned()),
        default_branch: "main".to_owned(),
        safe_commands: vec!["cargo test".to_owned()],
        deploy_command: None,
        max_concurrent: 3,
        fallback_chain: Vec::new(),
        created_at_ms: now_ms,
    };
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "pk-desktop",
            HostMutation::RegisterProject {
                project_id: project.project_id.clone(),
                name: project.name.clone(),
                repo_path: project.repo_path.clone(),
                github_repo: project.github_repo.clone(),
                default_branch: project.default_branch.clone(),
                fallback_chain: project.fallback_chain.clone(),
                created_at_ms: project.created_at_ms,
                event: DomainEvent::ProjectRegistered { project },
            },
        )
        .await
        .expect("register project");

    // Register Desktop & Mobile (with VAPID push subscription) authorized clients
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "pk-desktop",
            HostMutation::PairAuthorizedClient {
                client_pubkey_hex: "pk-desktop".to_owned(),
                x25519_pubkey_hex: "x25519-desktop".to_owned(),
                device_alias: "Mac Studio 桌面端".to_owned(),
                client_form: ClientForm::DesktopNative,
                paired_at_ms: now_ms,
                vapid_sub_json: None,
            },
        )
        .await
        .expect("authorize desktop");

    store
        .commit_idempotent(
            Uuid::now_v7(),
            "pk-ios",
            HostMutation::PairAuthorizedClient {
                client_pubkey_hex: "pk-ios".to_owned(),
                x25519_pubkey_hex: "x25519-ios".to_owned(),
                device_alias: "iPhone 16 Pro PWA".to_owned(),
                client_form: ClientForm::MobilePwa,
                paired_at_ms: now_ms,
                vapid_sub_json: Some(
                    r#"{"endpoint":"https://web.push.apple.com/s26-demo","keys":{"p256dh":"p256","auth":"auth"}}"#
                        .to_owned(),
                ),
            },
        )
        .await
        .expect("authorize ios");

    let leases = Arc::new(WorktreeLeaseManager::new());
    let tm = TaskManager::new(
        host_id,
        Arc::clone(&store),
        leases,
        TaskManagerConfig::for_testing(wt_root.to_path_buf(), wt_root.to_path_buf()),
    );
    (store, tm, project_id)
}

fn cmd_env(host_id: &str, pk: &str, command: ClientCommand, ts_ms: i64) -> ClientCommandEnvelope {
    ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: host_id.to_owned(),
        client_pubkey_hex: pk.to_owned(),
        ed25519_sig_hex: Some("00".repeat(64)),
        issued_at_ms: ts_ms,
        command,
    }
}

#[cfg(unix)]
async fn connect_uds_mcp_client(path: &Path) -> RunningService<RoleClient, ()> {
    let stream = tokio::net::UnixStream::connect(path)
        .await
        .expect("connect scoped UDS");
    serve_client((), stream)
        .await
        .expect("rmcp client handshake")
}

#[cfg(unix)]
fn mk_args(val: Value) -> Map<String, Value> {
    val.as_object().cloned().expect("json object args")
}

#[cfg(unix)]
#[tokio::test]
async fn scenario_26_stateless_three_triggers_zero_idle_proc_and_shared_quota_guard() {
    let host_id = "host-s26-t1";
    // Start at 2025-10-09 12:00:00 UTC (outside overnight DND)
    let t0_ms: i64 = 1_760_011_200_000;
    let clock = Arc::new(ManualSupervisorClock::new(t0_ms));
    let (base, repo) = init_temp_git_repo("s26-t1").await;
    let wt_root = base.join("worktrees");
    let (store, tm, project_id) = setup_store_and_project(host_id, &repo, &wt_root, t0_ms).await;

    // Seed custom team template where Implementer & Supervisor SHARE Claude `default` subscription
    let mut shared_tpl = builtin_team_templates().into_iter().next().expect("builtin");
    shared_tpl.template_id = "tpl-s26-shared".to_owned();
    shared_tpl.name = "S26 共享额度团队".to_owned();
    shared_tpl.is_builtin = false;
    if let Some(imp) = shared_tpl
        .bindings
        .iter_mut()
        .find(|b| b.role == RoleSlot::Implementer)
    {
        imp.primary_triple = ExecutorTriple {
            harness: HarnessKind::Claude,
            model_id: "claude-sonnet-4-6".to_owned(),
            effort: EffortLevel::High,
        };
        imp.channel_id = Some("default".to_owned());
    }
    store
        .upsert_team_template_idempotent(Uuid::now_v7(), "pk-desktop", shared_tpl.clone(), t0_ms)
        .await
        .expect("upsert shared template");

    // Create a FullAuto team task to verify hard ReadOnly enforcement on Supervisor
    let created = tm
        .handle_command(
            cmd_env(
                host_id,
                "pk-desktop",
                ClientCommand::CreateTask {
                    project_id: project_id.clone(),
                    title: "S26 无状态只读监督验证".to_owned(),
                    work_mode: WorkMode::Worktree,
                    base_branch: Some("main".to_owned()),
                    triple: ExecutorTriple {
                        harness: HarnessKind::Claude,
                        model_id: "claude-sonnet-4-6".to_owned(),
                        effort: EffortLevel::High,
                    },
                    channel_id: Some("default".to_owned()),
                    permission_level: Some(PermissionLevel::FullAuto),
                    team_template_id: Some("tpl-s26-shared".to_owned()),
                },
                t0_ms,
            ),
            t0_ms,
        )
        .await
        .expect("create team task");
    let TaskCommandOutcome::TaskCreated { task, .. } = created else {
        panic!("expected TaskCreated");
    };
    let task_id = task.task_id.clone();
    let worktree = PathBuf::from(task.worktree_path.as_deref().expect("worktree"));

    let adapter = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Claude,
        MockScenarioId::Scenario26StatelessThreeTriggersZeroIdleProc,
    ));
    let vapid = Arc::new(CoalescingVapidEscalationNotifier::new());
    let pump = MinimalTaskStreamPump::new(host_id, Arc::clone(&store), adapter)
        .with_supervisor_clock(Arc::clone(&clock) as Arc<dyn cc_engine::SupervisorClock>)
        .with_vapid_notifier(Arc::clone(&vapid) as Arc<dyn cc_engine::VapidEscalationNotifier>);

    // 1) Advance 15m with ZERO new progress events -> MUST yield 0 wakeups, 0 subprocesses, 0 tokens!
    clock.advance_ms(SUPERVISOR_DEFAULT_PERIODIC_MS);
    let woken = pump
        .tick_supervisor_schedulers()
        .await
        .expect("tick 15m no events");
    assert_eq!(woken, 0, "15m with 0 new events must not wake supervisor");
    assert_eq!(pump.supervisor_wakeup_count(&task_id).await, 0);
    assert_eq!(
        pump.active_role_process_count(&task_id, &RoleSlot::Supervisor)
            .await,
        0
    );
    let detail_after_skip = store.get_task(&task_id).await.expect("get").expect("task");
    let sup_after_skip = detail_after_skip
        .team_topology
        .as_ref()
        .and_then(|t| t.supervisor.as_ref())
        .expect("supervisor snapshot");
    assert!(sup_after_skip.zero_resident_process);
    assert!(!sup_after_skip.active_flight);

    // 2) Append a new progress event, advance 15m -> MUST trigger 1 stateless wakeup and exit to 0 procs!
    store
        .append_system_events(vec![NewHostEvent {
            project_id: Some(project_id.clone()),
            task_id: Some(task_id.clone()),
            session_id: Some("sess-imp".to_owned()),
            ts_ms: clock.now_ms() + 1_000,
            causality_cmd_id: None,
            event: DomainEvent::TurnCompleted {
                turn_seq: 1,
                token_in: 120,
                token_out: 48,
                context_usage_pct: 9.0,
                duration_ms: 400,
            },
        }])
        .await
        .expect("append progress");

    clock.advance_ms(SUPERVISOR_DEFAULT_PERIODIC_MS);
    let woken2 = pump
        .tick_supervisor_schedulers()
        .await
        .expect("tick 15m with progress");
    assert_eq!(woken2, 1, "15m with new progress must wake supervisor once");
    assert!(
        pump.wait_supervisor_idle(&task_id, Duration::from_secs(5))
            .await,
        "supervisor must exit immediately to 0 resident processes"
    );
    assert_eq!(pump.supervisor_wakeup_count(&task_id).await, 1);
    assert_eq!(
        pump.active_role_process_count(&task_id, &RoleSlot::Supervisor)
            .await,
        0
    );
    let sup_sess = store
        .get_active_session(&task_id, RoleSlot::Supervisor)
        .await
        .expect("session query")
        .expect("supervisor session row");
    assert_eq!(sup_sess.status, "idle");
    assert_eq!(sup_sess.permission_level, PermissionLevel::ReadOnly);

    let redactor = cc_crypto::SecretRedactor::new();
    let sup_md = read_scoped_task_artifact(&worktree, "supervisor.md", &redactor)
        .expect("supervisor.md written");
    assert!(sup_md.contains("PATROL_NOTE"));

    // 3) Inject shared subscription Warning (86% >= 80%) -> Shared Quota Guard throttles to 45m & EffortLevel::Low!
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "host-quota",
            HostMutation::AppendEvent {
                project_id: None,
                task_id: None,
                session_id: None,
                ts_ms: clock.now_ms(),
                event: DomainEvent::QuotaUpdated {
                    harness: HarnessKind::Claude,
                    channel_id: "default".to_owned(),
                    usage_pct: 86.0,
                    health: QuotaHealth::Warning,
                    resets_at_ms: Some(clock.now_ms() + 3_600_000),
                },
            },
        )
        .await
        .expect("upsert warning quota");

    store
        .append_system_events(vec![NewHostEvent {
            project_id: Some(project_id.clone()),
            task_id: Some(task_id.clone()),
            session_id: Some("sess-imp".to_owned()),
            ts_ms: clock.now_ms() + 2_000,
            causality_cmd_id: None,
            event: DomainEvent::TurnCompleted {
                turn_seq: 2,
                token_in: 140,
                token_out: 60,
                context_usage_pct: 12.0,
                duration_ms: 420,
            },
        }])
        .await
        .expect("append progress #2");

    // Advance only 15m -> MUST NOT wake under 45m Shared Quota Guard throttle!
    clock.advance_ms(SUPERVISOR_DEFAULT_PERIODIC_MS);
    let woken_throttled = pump
        .tick_supervisor_schedulers()
        .await
        .expect("tick 15m under throttle");
    assert_eq!(
        woken_throttled, 0,
        "Shared Quota Guard must throttle 15m -> 45m"
    );
    let detail_throttled = store.get_task(&task_id).await.expect("get").expect("task");
    assert!(
        detail_throttled
            .team_topology
            .as_ref()
            .and_then(|t| t.supervisor.as_ref())
            .is_some_and(|s| s.shared_quota_throttled),
        "shared_quota_throttled flag must be projected"
    );

    // Advance remaining 30m (total 45m since last wakeup) -> wakes with EffortLevel::Low!
    clock.advance_ms(30 * 60 * 1_000);
    let woken_45m = pump
        .tick_supervisor_schedulers()
        .await
        .expect("tick at 45m");
    assert_eq!(woken_45m, 1, "must wake after 45m throttled interval");
    assert!(
        pump.wait_supervisor_idle(&task_id, Duration::from_secs(5))
            .await
    );
    assert_eq!(pump.supervisor_wakeup_count(&task_id).await, 2);
    assert_eq!(
        pump.supervisor_last_effective_effort(&task_id).await,
        Some(EffortLevel::Low),
        "Shared Quota Guard must downgrade Supervisor effort to EffortLevel::Low"
    );

    // 3b) Stall deadline advances on fresh progress while Running, and clears to None when PausedStandby;
    //     100% QuotaHealth::Exhausted pauses automated periodic wakeups with 0 subprocess spawns!
    let prev_stall_deadline = store
        .get_task(&task_id)
        .await
        .expect("get")
        .expect("task")
        .team_topology
        .and_then(|t| t.supervisor)
        .and_then(|s| s.stall_deadline_at_ms);
    let fresh_progress_ts = clock.now_ms() + 60_000;
    store
        .append_system_events(vec![NewHostEvent {
            project_id: Some(project_id.clone()),
            task_id: Some(task_id.clone()),
            session_id: Some("sess-imp".to_owned()),
            ts_ms: fresh_progress_ts,
            causality_cmd_id: None,
            event: DomainEvent::TurnCompleted {
                turn_seq: 3,
                token_in: 120,
                token_out: 45,
                context_usage_pct: 14.0,
                duration_ms: 350,
            },
        }])
        .await
        .expect("append progress #3");
    clock.advance_ms(60_000);
    let _ = pump.tick_supervisor_schedulers().await.expect("tick advance stall deadline");
    let advanced_stall_deadline = store
        .get_task(&task_id)
        .await
        .expect("get")
        .expect("task")
        .team_topology
        .and_then(|t| t.supervisor)
        .and_then(|s| s.stall_deadline_at_ms);
    assert!(
        advanced_stall_deadline.is_some_and(|d| prev_stall_deadline.is_none_or(|p| d > p)),
        "stall_deadline_at_ms must move forward when fresh progress arrives (prev={prev_stall_deadline:?}, next={advanced_stall_deadline:?})"
    );

    // Switch quota to 100% Exhausted -> even after 45m with fresh progress, automated periodic wakes = 0!
    let exhausted_reset_ms = clock.now_ms() + 4 * 3_600_000;
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "host-quota",
            HostMutation::AppendEvent {
                project_id: None,
                task_id: None,
                session_id: None,
                ts_ms: clock.now_ms(),
                event: DomainEvent::QuotaUpdated {
                    harness: HarnessKind::Claude,
                    channel_id: "default".to_owned(),
                    usage_pct: 100.0,
                    health: QuotaHealth::Exhausted,
                    resets_at_ms: Some(exhausted_reset_ms),
                },
            },
        )
        .await
        .expect("upsert exhausted quota");
    // Transition to PausedStandby -> stall_deadline_at_ms clears to None and exhausted periodic wakes = 0!
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "pk-host",
            HostMutation::UpdateTaskStatus {
                task_id: task_id.clone(),
                status: TaskStatus::PausedStandby,
                reason: Some("pause for exhausted quota check".to_owned()),
                updated_at_ms: clock.now_ms(),
            },
        )
        .await
        .expect("pause task");
    clock.advance_ms(SUPERVISOR_THROTTLED_PERIODIC_MS + 1_000);
    let woken_exhausted = pump
        .tick_supervisor_schedulers()
        .await
        .expect("tick under 100% exhausted");
    assert_eq!(
        woken_exhausted, 0,
        "100% Exhausted shared quota must pause automated periodic Supervisor wakeups"
    );
    let sup_paused_snap = store
        .get_task(&task_id)
        .await
        .expect("get")
        .expect("task")
        .team_topology
        .and_then(|t| t.supervisor)
        .expect("sup snap");
    assert_eq!(
        sup_paused_snap.stall_deadline_at_ms, None,
        "stall_deadline_at_ms must clear to None on non-active (PausedStandby) task"
    );
    assert_eq!(
        sup_paused_snap.next_periodic_check_at_ms,
        Some(exhausted_reset_ms),
        "PausedQuotaExhausted must hold next_periodic_check_at_ms until resets_at_ms"
    );
    // Restore Running status & Warning quota for remaining MCP assertions
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "pk-host",
            HostMutation::UpdateTaskStatus {
                task_id: task_id.clone(),
                status: TaskStatus::Running,
                reason: Some("resume for mcp tests".to_owned()),
                updated_at_ms: clock.now_ms(),
            },
        )
        .await
        .expect("resume task");
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "host-quota",
            HostMutation::AppendEvent {
                project_id: None,
                task_id: None,
                session_id: None,
                ts_ms: clock.now_ms(),
                event: DomainEvent::QuotaUpdated {
                    harness: HarnessKind::Claude,
                    channel_id: "default".to_owned(),
                    usage_pct: 86.0,
                    health: QuotaHealth::Warning,
                    resets_at_ms: Some(clock.now_ms() + 3_600_000),
                },
            },
        )
        .await
        .expect("restore warning quota");

    // 4) Scoped rmcp role whitelists + SecretRedactor + ReadOnlyEnforcingApprovalHandler in FullAuto task
    let sup_mcp = pump
        .spawn_scoped_mcp_server(&task_id, RoleSlot::Supervisor, None)
        .await
        .expect("sup mcp");
    let orch_mcp = pump
        .spawn_scoped_mcp_server(&task_id, RoleSlot::Orchestrator, None)
        .await
        .expect("orch mcp");
    let imp_mcp = pump
        .spawn_scoped_mcp_server(&task_id, RoleSlot::Implementer, None)
        .await
        .expect("imp mcp");

    let sup_client = connect_uds_mcp_client(sup_mcp.endpoint_path()).await;
    let orch_client = connect_uds_mcp_client(orch_mcp.endpoint_path()).await;
    let imp_client = connect_uds_mcp_client(imp_mcp.endpoint_path()).await;

    // Split secret token so zero intact secret prefixes ever exist in repo source (`CS-10`)
    let fake_token = concat!("gh", "p_S26TestSecretToken1234567890abcdef");
    let note_res = sup_client
        .call_tool(
            CallToolRequestParams::new("record_supervisor_note").with_arguments(mk_args(json!({
                "task_id": task_id,
                "trigger": "periodic_15m",
                "summary": format!("巡检发现配置泄露 {fake_token} 已拦截脱敏"),
            }))),
        )
        .await
        .expect("record_supervisor_note");
    assert_ne!(note_res.is_error, Some(true));

    // Verify secret was scrubbed from `.agents/task/supervisor.md` and `TaskDetail.team_topology`
    let sup_md_redacted =
        read_scoped_task_artifact(&worktree, "supervisor.md", &redactor).expect("read supervisor.md");
    assert!(!sup_md_redacted.contains(fake_token));
    assert!(sup_md_redacted.contains("[REDACTED]"));

    // Supervisor allowed to invoke `request_changes` (`S-26` §6.1)
    let rc_res = sup_client
        .call_tool(
            CallToolRequestParams::new("request_changes").with_arguments(mk_args(json!({
                "task_id": task_id,
                "summary": "监督者发现缺少只读边界回归测试，退回返工",
                "issues": ["补齐 Supervisor 只读边界测试"],
            }))),
        )
        .await
        .expect("supervisor request_changes");
    assert_ne!(rc_res.is_error, Some(true));

    // Orchestrator allowed to invoke `escalate_to_user` (`S-26` §6.1)
    let orch_esc_res = orch_client
        .call_tool(
            CallToolRequestParams::new("escalate_to_user").with_arguments(mk_args(json!({
                "task_id": task_id,
                "trigger": "event",
                "severity": "warning",
                "summary": "编排者检测到接口契约分歧，请人工确认方向",
                "suggested_action": "请确认保留向后兼容字段",
            }))),
        )
        .await
        .expect("orchestrator escalate_to_user");
    assert_ne!(orch_esc_res.is_error, Some(true));

    // Implementer DENIED both `record_supervisor_note` and `escalate_to_user`
    let imp_note_res = imp_client
        .call_tool(
            CallToolRequestParams::new("record_supervisor_note").with_arguments(mk_args(json!({
                "task_id": task_id,
                "summary": "越权记录",
            }))),
        )
        .await
        .expect("imp note");
    assert_eq!(imp_note_res.is_error, Some(true));

    let imp_esc_res = imp_client
        .call_tool(
            CallToolRequestParams::new("escalate_to_user").with_arguments(mk_args(json!({
                "task_id": task_id,
                "summary": "越权升级",
            }))),
        )
        .await
        .expect("imp escalate");
    assert_eq!(imp_esc_res.is_error, Some(true));

    // Hard ReadOnly lock on Supervisor even when parent task is FullAuto
    let ro_handler = ReadOnlyEnforcingApprovalHandler::new(RoleSlot::Supervisor, None);
    let write_attempt = ro_handler
        .request_approval(cc_adapters::PendingToolApprovalRequest {
            task_id: task_id.clone(),
            session_id: "sess-sup".to_owned(),
            tool_name: "write_file".to_owned(),
            input_json: r#"{"path":"src/lib.rs","content":"hack"}"#.to_owned(),
            risk: cc_protocol::RiskLevel::High,
            supports_updated_input: false,
            session_trust_prefix: None,
            external_thread_id: None,
        })
        .await;
    assert!(matches!(
        write_attempt,
        cc_adapters::ApprovalWaitOutcome::Rejected { ref reason }
            if reason.contains("ROLE_READONLY_LOCKED")
    ));

    // 5) Desktop SqliteClientReplicaStore projects `TaskDetail.team_topology.supervisor`
    let replica = SqliteClientReplicaStore::open_in_memory().expect("replica");
    let replayed = store.replay_since(0, 500).await.expect("replay");
    replica
        .apply_replica_batch(host_id, replayed)
        .await
        .expect("apply replica");
    let replica_tasks = replica.list_tasks(host_id, None).await.expect("list replica");
    let replica_task = replica_tasks
        .iter()
        .find(|t| t.task_id == task_id)
        .expect("replica task");
    let replica_sup = replica_task
        .team_topology
        .as_ref()
        .and_then(|t| t.supervisor.as_ref())
        .expect("replica supervisor hydrated");
    assert!(replica_sup.active_escalation.is_some());
    assert!(!replica_sup.recent_notes.is_empty());

    let _ = std::fs::remove_dir_all(&base);
}

#[cfg(unix)]
#[tokio::test]
async fn scenario_26_single_flight_coalesce_20m_stall_and_vapid_dnd() {
    let host_id = "host-s26-t2";
    let t0_ms: i64 = 1_760_011_200_000; // 12:00 UTC
    let clock = Arc::new(ManualSupervisorClock::new(t0_ms));
    let (base, repo) = init_temp_git_repo("s26-t2").await;
    let wt_root = base.join("worktrees");
    let (store, tm, project_id) = setup_store_and_project(host_id, &repo, &wt_root, t0_ms).await;

    let created = tm
        .handle_command(
            cmd_env(
                host_id,
                "pk-desktop",
                ClientCommand::CreateTask {
                    project_id: project_id.clone(),
                    title: "S26 Single-Flight 与 20m 卡死看门狗".to_owned(),
                    work_mode: WorkMode::Worktree,
                    base_branch: Some("main".to_owned()),
                    triple: ExecutorTriple {
                        harness: HarnessKind::Claude,
                        model_id: "claude-sonnet-4-6".to_owned(),
                        effort: EffortLevel::High,
                    },
                    channel_id: Some("default".to_owned()),
                    permission_level: Some(PermissionLevel::Supervised),
                    team_template_id: Some(BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID.to_owned()),
                },
                t0_ms,
            ),
            t0_ms,
        )
        .await
        .expect("create task");
    let TaskCommandOutcome::TaskCreated { task, .. } = created else {
        panic!("expected TaskCreated");
    };
    let task_id = task.task_id.clone();

    let gate = MockTurnGate::new();
    let adapter = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Claude,
        MockScenarioId::Scenario26SingleFlightCoalesceAnd20mStallEscalation,
    ));
    adapter.set_thinking_gate(Some(Arc::clone(&gate)));

    let vapid = Arc::new(CoalescingVapidEscalationNotifier::new());
    let pump = MinimalTaskStreamPump::new(host_id, Arc::clone(&store), Arc::clone(&adapter))
        .with_supervisor_clock(Arc::clone(&clock) as Arc<dyn cc_engine::SupervisorClock>)
        .with_vapid_notifier(Arc::clone(&vapid) as Arc<dyn cc_engine::VapidEscalationNotifier>);

    // 1) Fire initial Event trigger and pause inside the 1st in-flight Supervisor turn
    let coalesced0 = pump
        .enqueue_supervisor_wakeup(
            &task_id,
            SupervisorTrigger::Event,
            "子任务 #1 完成".to_owned(),
            t0_ms,
        )
        .await;
    assert!(!coalesced0, "first trigger starts flight");
    gate.wait_entered_thinking().await;
    assert_eq!(
        pump.active_role_process_count(&task_id, &RoleSlot::Supervisor)
            .await,
        1
    );

    // 2) While 1st patrol is in-flight, fire concurrent Event + Periodic15m -> MUST coalesce!
    let coalesced1 = pump
        .enqueue_supervisor_wakeup(
            &task_id,
            SupervisorTrigger::Event,
            "子任务 #2 失败".to_owned(),
            t0_ms + 1_000,
        )
        .await;
    let coalesced2 = pump
        .enqueue_supervisor_wakeup(
            &task_id,
            SupervisorTrigger::Periodic15m,
            "15m 定时增量检查到达".to_owned(),
            t0_ms + 2_000,
        )
        .await;
    assert!(coalesced1 && coalesced2);
    assert_eq!(
        pump.supervisor_peak_active_processes(&task_id).await,
        1,
        "Single-Flight lock must guarantee peak concurrent supervisor processes <= 1"
    );
    let mid_detail = store.get_task(&task_id).await.expect("get").expect("task");
    let mid_sup = mid_detail
        .team_topology
        .as_ref()
        .and_then(|t| t.supervisor.as_ref())
        .expect("mid sup");
    assert!(mid_sup.active_flight);
    assert!(!mid_sup.zero_resident_process);
    assert_eq!(mid_sup.coalesced_pending_triggers, 2);

    // Release gate -> 2nd coalesced batch runs as ONE resumed flight, then returns to 0 resident procs!
    adapter.set_thinking_gate(None);
    gate.release();
    assert!(
        pump.wait_supervisor_idle(&task_id, Duration::from_secs(5))
            .await
    );
    assert_eq!(
        pump.supervisor_wakeup_count(&task_id).await,
        2,
        "initial flight + 1 coalesced follow-up flight (not 3)"
    );
    assert_eq!(pump.supervisor_peak_active_processes(&task_id).await, 1);
    assert_eq!(
        pump.active_role_process_count(&task_id, &RoleSlot::Supervisor)
            .await,
        0
    );

    // 3) Put task in Running state and advance 20m with ZERO new events -> Stall20m fires!
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "pk-desktop",
            HostMutation::UpdateTaskStatus {
                task_id: task_id.clone(),
                status: TaskStatus::Running,
                reason: Some("执行长耗时构建".to_owned()),
                updated_at_ms: clock.now_ms(),
            },
        )
        .await
        .expect("mark running");

    clock.advance_ms(SUPERVISOR_STALL_WATCHDOG_MS + 1_000);
    let stall_woken = pump
        .tick_supervisor_schedulers()
        .await
        .expect("tick 20m stall");
    assert_eq!(stall_woken, 1, "20m zero-progress Running task must fire Stall20m");
    assert!(
        pump.wait_supervisor_idle(&task_id, Duration::from_secs(5))
            .await
    );
    assert_eq!(pump.supervisor_wakeup_count(&task_id).await, 3);

    // 4) Supervisor calls `escalate_to_user` -> verifies 15s VAPID burst coalescing & overnight DND
    let sup_mcp = pump
        .spawn_scoped_mcp_server(&task_id, RoleSlot::Supervisor, None)
        .await
        .expect("sup mcp");
    let sup_client = connect_uds_mcp_client(sup_mcp.endpoint_path()).await;

    let esc1 = sup_client
        .call_tool(
            CallToolRequestParams::new("escalate_to_user").with_arguments(mk_args(json!({
                "task_id": task_id,
                "trigger": "stall_20m",
                "severity": "critical",
                "summary": "检测到构建持续卡在依赖锁，建议暂停并切换执行器",
                "suggested_action": "暂停当前构建并改用备用执行器重跑",
            }))),
        )
        .await
        .expect("escalate #1");
    assert_ne!(esc1.is_error, Some(true));

    // Second escalation within 15s -> VAPID must coalesce!
    clock.advance_ms(5_000);
    let esc2 = sup_client
        .call_tool(
            CallToolRequestParams::new("escalate_to_user").with_arguments(mk_args(json!({
                "task_id": task_id,
                "trigger": "stall_20m",
                "severity": "critical",
                "summary": "依赖锁仍未释放，二次提醒",
            }))),
        )
        .await
        .expect("escalate #2");
    assert_ne!(esc2.is_error, Some(true));

    // Configure overnight DND (23:00-07:00 UTC) and jump to 23:30 UTC -> VAPID must suppress!
    let mut settings = store
        .get_effective_settings()
        .await
        .expect("settings");
    settings.dnd_start_hhmm = Some("23:00".to_owned());
    settings.dnd_end_hhmm = Some("07:00".to_owned());
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "pk-desktop",
            HostMutation::UpdateHostSettings {
                settings,
                updated_at_ms: clock.now_ms(),
            },
        )
        .await
        .expect("save dnd");
    let dnd_night_ms = (23 * 3600 + 30 * 60) * 1_000 + 1_759_968_000_000;
    clock.set_ms(dnd_night_ms);
    let esc3 = sup_client
        .call_tool(
            CallToolRequestParams::new("escalate_to_user").with_arguments(mk_args(json!({
                "task_id": task_id,
                "trigger": "stall_20m",
                "severity": "warning",
                "summary": "夜间静默告警，不打扰推送",
            }))),
        )
        .await
        .expect("escalate #3");
    assert_ne!(esc3.is_error, Some(true));

    let outcomes = vapid.recorded_outcomes();
    assert_eq!(outcomes.len(), 3);
    assert!(matches!(
        outcomes[0],
        VapidEscalationOutcome::Dispatched {
            subscriber_count: 1,
            ..
        }
    ));
    assert!(matches!(
        outcomes[1],
        VapidEscalationOutcome::Coalesced {
            coalesced_count: 2,
            ..
        }
    ));
    assert!(matches!(
        outcomes[2],
        VapidEscalationOutcome::SuppressedDnd { .. }
    ));

    let _ = std::fs::remove_dir_all(&base);
}

#[cfg(unix)]
#[tokio::test]
async fn scenario_26_escalation_resolve_steer_pause_dual_device_and_offline_guard() {
    let host_id = "host-s26-t3";
    let t0_ms: i64 = 1_760_011_200_000;
    let clock = Arc::new(ManualSupervisorClock::new(t0_ms));
    let (base, repo) = init_temp_git_repo("s26-t3").await;
    let wt_root = base.join("worktrees");
    let (store, tm, project_id) = setup_store_and_project(host_id, &repo, &wt_root, t0_ms).await;

    let created = tm
        .handle_command(
            cmd_env(
                host_id,
                "pk-desktop",
                ClientCommand::CreateTask {
                    project_id: project_id.clone(),
                    title: "S26 升级告警处置与离线因果守卫".to_owned(),
                    work_mode: WorkMode::Worktree,
                    base_branch: Some("main".to_owned()),
                    triple: ExecutorTriple {
                        harness: HarnessKind::Claude,
                        model_id: "claude-sonnet-4-6".to_owned(),
                        effort: EffortLevel::High,
                    },
                    channel_id: Some("default".to_owned()),
                    permission_level: Some(PermissionLevel::Supervised),
                    team_template_id: Some(BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID.to_owned()),
                },
                t0_ms,
            ),
            t0_ms,
        )
        .await
        .expect("create task");
    let TaskCommandOutcome::TaskCreated { task, .. } = created else {
        panic!("expected TaskCreated");
    };
    let task_id = task.task_id.clone();

    let adapter = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Claude,
        MockScenarioId::Scenario26EscalationBannerSteerAndDismiss,
    ));
    let pump = MinimalTaskStreamPump::new(host_id, Arc::clone(&store), adapter)
        .with_supervisor_clock(Arc::clone(&clock) as Arc<dyn cc_engine::SupervisorClock>);

    let sup_mcp = pump
        .spawn_scoped_mcp_server(&task_id, RoleSlot::Supervisor, None)
        .await
        .expect("sup mcp");
    let sup_client = connect_uds_mcp_client(sup_mcp.endpoint_path()).await;

    // Escalation #1: Resolve with `steer_prompt`
    let _ = sup_client
        .call_tool(
            CallToolRequestParams::new("escalate_to_user").with_arguments(mk_args(json!({
                "task_id": task_id,
                "trigger": "stall_20m",
                "severity": "critical",
                "summary": "检测到测试超时，建议切换单线程验证",
                "suggested_action": "请使用 --test-threads=1 重跑回归测试",
            }))),
        )
        .await
        .expect("escalate #1");

    let esc1_id = store
        .get_task(&task_id)
        .await
        .expect("get")
        .expect("task")
        .team_topology
        .and_then(|t| t.supervisor)
        .and_then(|s| s.active_escalation)
        .expect("active esc #1")
        .escalation_id;

    let res_steer = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-desktop",
                ClientCommand::ResolveSupervisorEscalation {
                    task_id: task_id.clone(),
                    escalation_id: esc1_id.clone(),
                    steer_prompt: Some("请使用 --test-threads=1 重跑回归测试".to_owned()),
                    pause_task: false,
                },
                t0_ms + 1_000,
            ),
            t0_ms + 1_000,
        )
        .await
        .expect("resolve with steer");
    assert!(matches!(
        res_steer,
        StreamCommandOutcome::SupervisorEscalationResolved {
            steered: true,
            paused_task: false,
            already_resolved: false,
            ..
        }
    ));

    // Dual-device race: iPhone clicks resolve on already-resolved esc1_id -> calm convergence, zero error!
    let res_race = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-ios",
                ClientCommand::ResolveSupervisorEscalation {
                    task_id: task_id.clone(),
                    escalation_id: esc1_id.clone(),
                    steer_prompt: None,
                    pause_task: false,
                },
                t0_ms + 2_000,
            ),
            t0_ms + 2_000,
        )
        .await
        .expect("dual-device calm convergence");
    assert!(matches!(
        res_race,
        StreamCommandOutcome::SupervisorEscalationResolved {
            already_resolved: true,
            ..
        }
    ));

    // Offline Causality Guard: stale offline ResolveSupervisorEscalation -> EscalationAlreadyResolved + restored_draft!
    let world_after_resolve = CausalityWorldSnapshot::from_host_store(store.as_ref())
        .await
        .expect("world");
    let verdict_resolved = evaluate_stale_causality(
        &ClientCommand::ResolveSupervisorEscalation {
            task_id: task_id.clone(),
            escalation_id: esc1_id.clone(),
            steer_prompt: Some("离线草稿建议引导".to_owned()),
            pause_task: false,
        },
        &world_after_resolve,
    );
    assert_eq!(
        verdict_resolved,
        CausalityVerdict::Stale {
            reason: OfflineSkipReason::EscalationAlreadyResolved,
            restored_draft: Some("离线草稿建议引导".to_owned()),
            task_id: Some(task_id.clone()),
        }
    );

    // Wait for steered turn to settle before raising Escalation #2 -> Pause task safely
    tokio::time::sleep(Duration::from_millis(80)).await;
    let _ = sup_client
        .call_tool(
            CallToolRequestParams::new("escalate_to_user").with_arguments(mk_args(json!({
                "task_id": task_id,
                "trigger": "event",
                "severity": "critical",
                "summary": "连续两轮失败，建议暂停任务人工介入",
            }))),
        )
        .await
        .expect("escalate #2");
    let esc2_id = store
        .get_task(&task_id)
        .await
        .expect("get")
        .expect("task")
        .team_topology
        .and_then(|t| t.supervisor)
        .and_then(|s| s.active_escalation)
        .expect("active esc #2")
        .escalation_id;

    let res_pause = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-ios",
                ClientCommand::ResolveSupervisorEscalation {
                    task_id: task_id.clone(),
                    escalation_id: esc2_id.clone(),
                    steer_prompt: None,
                    pause_task: true,
                },
                t0_ms + 5_000,
            ),
            t0_ms + 5_000,
        )
        .await
        .expect("resolve with pause_task");
    assert!(matches!(
        res_pause,
        StreamCommandOutcome::SupervisorEscalationResolved {
            paused_task: true,
            already_resolved: false,
            ..
        }
    ));
    let paused_task = store.get_task(&task_id).await.expect("get").expect("task");
    assert_eq!(paused_task.status, TaskStatus::PausedStandby);

    // Cancel task -> offline ResolveSupervisorEscalation must hit TaskTerminal with restored_draft!
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "pk-desktop",
            HostMutation::UpdateTaskStatus {
                task_id: task_id.clone(),
                status: TaskStatus::Cancelled,
                reason: Some("人工取消任务".to_owned()),
                updated_at_ms: t0_ms + 6_000,
            },
        )
        .await
        .expect("cancel task");
    let world_terminal = CausalityWorldSnapshot::from_host_store(store.as_ref())
        .await
        .expect("world terminal");
    let verdict_terminal = evaluate_stale_causality(
        &ClientCommand::ResolveSupervisorEscalation {
            task_id: task_id.clone(),
            escalation_id: esc2_id,
            steer_prompt: Some("终态退回引导草稿".to_owned()),
            pause_task: false,
        },
        &world_terminal,
    );
    assert_eq!(
        verdict_terminal,
        CausalityVerdict::Stale {
            reason: OfflineSkipReason::TaskTerminal,
            restored_draft: Some("终态退回引导草稿".to_owned()),
            task_id: Some(task_id),
        }
    );

    let _ = std::fs::remove_dir_all(&base);
}
