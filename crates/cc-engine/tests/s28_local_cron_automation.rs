//! Vertical integration tests for `S-28` (`UC-15` / `B-04` / `B-07` / `domain-spec.md` §7.3):
//! 1. `scenario_28_cron_crud_200ms_preview_manual_trial_redaction_and_replica`:
//!    - Pure Rust `croner 5.1.2` strict 5-field preview (rejects 6-field/`@daily`, returns 3 upcoming timestamps)
//!    - `UpsertCronJob` creates job, scrubs secrets (`CS-10`), projects to `SqliteClientReplicaStore::list_cron_jobs`
//!    - `TriggerCronNow` spawns isolated Worktree `Task`, runs initial turn under Layer-0 `CommandSafetyGuard`,
//!      records `CronRunRecord { ManualTrial }`, preserves authoritative `run_count`/`recent_runs` on edit
//!    - `SetCronJobEnabled` toggles schedule & `DeleteCronJob` deletes rule without removing historical `Task`
//! 2. `scenario_28_missed_window_coalesce_zero_avalanche_and_max_runs`:
//!    - Injectable `ManualCronClock` simulates 24h sleep (24 missed hourly windows):
//!      - `queue` spawns strictly `1` task (`MissedCoalesced`, `coalesced_missed_count == 24`), advances `next_fire_at_ms > now_ms`
//!      - `skip` spawns `0` tasks, advances `next_fire_at_ms > now_ms`
//!      - `run_once` within `24h` grace spawns `1` task & disables; beyond custom `1h` grace spawns `0` & disables
//!      - `max_runs == Some(2)` auto-disables on 2nd trigger and rejects re-enable until edited
//! 3. `scenario_28_main_dir_mutex_max_concurrent_and_offline_cron_not_found_guard`:
//!    - Active `main_dir` write task blocks `MainDir` CronJob with `ErrorCode::WorkspaceMainDirBusy` (0 trampling)
//!    - `project.max_concurrent = 1` keeps second `Worktree` CronJob task in `Queued` and promotes when slot frees
//!    - `offline_guard.rs` hydrates `cron_ids` and skips offline `TriggerCronNow`/`SetCronJobEnabled`/`DeleteCronJob`
//!      for deleted `cron_id` with `OfflineSkipReason::CronJobNotFound`

use cc_adapters::{MockScenarioId, ScriptedMockHarness};
use cc_db::{
    ClientReplicaStore, HostMutation, HostStore, SqliteClientReplicaStore, SqliteHostStore,
};
use cc_engine::{
    CausalityVerdict, CausalityWorldSnapshot, ManualCronClock, MinimalTaskStreamPump,
    StreamCommandOutcome, TaskCommandOutcome, TaskManager, TaskManagerConfig, WorktreeLeaseManager,
    evaluate_stale_causality,
};
use cc_protocol::{
    ClientCommand, ClientCommandEnvelope, CronJobPayload, CronJobSummary, CronMissedPolicy,
    CronTriggerKind, DomainEvent, EffortLevel, ErrorCode, ExecutorTriple, HarnessKind,
    OfflineSkipReason, PermissionLevel, ProjectSummary, TaskStatus, WorkMode,
};
use chrono::{TimeZone, Utc};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::process::Command;
use uuid::Uuid;

fn utc_ms(year: i32, month: u32, day: u32, hour: u32, min: u32, sec: u32) -> i64 {
    Utc.with_ymd_and_hms(year, month, day, hour, min, sec)
        .single()
        .expect("valid utc date")
        .timestamp_millis()
}

fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "cc_s28_{label}_{}_{}",
        std::process::id(),
        Uuid::now_v7().simple()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

async fn init_git_repo(dir: &Path) {
    let status = Command::new("git")
        .args(["init", "-b", "main"])
        .current_dir(dir)
        .status()
        .await
        .expect("git init");
    assert!(status.success());
    let _ = Command::new("git")
        .args(["config", "user.email", "s28@example.com"])
        .current_dir(dir)
        .status()
        .await;
    let _ = Command::new("git")
        .args(["config", "user.name", "S28 Test"])
        .current_dir(dir)
        .status()
        .await;
    std::fs::write(dir.join("README.md"), "# S-28 Local Cron Repo\n").expect("write readme");
    let _ = Command::new("git")
        .args(["add", "-A"])
        .current_dir(dir)
        .status()
        .await;
    let commit = Command::new("git")
        .args(["commit", "-m", "init"])
        .current_dir(dir)
        .status()
        .await
        .expect("git commit");
    assert!(commit.success());
}

fn cmd_env(
    host_id: &str,
    pubkey: &str,
    command: ClientCommand,
    issued_at_ms: i64,
) -> ClientCommandEnvelope {
    ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: host_id.to_owned(),
        client_pubkey_hex: pubkey.to_owned(),
        ed25519_sig_hex: Some("00".repeat(64)),
        issued_at_ms,
        command,
    }
}

async fn register_test_project(
    store: &Arc<SqliteHostStore>,
    _host_id: &str,
    project_id: &str,
    repo: &Path,
    now_ms: i64,
) {
    let summary = ProjectSummary {
        project_id: project_id.to_owned(),
        name: "cron-target-repo".to_owned(),
        repo_path: repo.to_string_lossy().into_owned(),
        github_repo: None,
        default_branch: "main".to_owned(),
        safe_commands: vec![],
        deploy_command: None,
        max_concurrent: 3,
        fallback_chain: vec![],
        created_at_ms: now_ms,
    };
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "test-client",
            HostMutation::RegisterProject {
                project_id: summary.project_id.clone(),
                name: summary.name.clone(),
                repo_path: summary.repo_path.clone(),
                github_repo: None,
                default_branch: summary.default_branch.clone(),
                fallback_chain: vec![],
                created_at_ms: now_ms,
                event: DomainEvent::ProjectRegistered { project: summary },
            },
        )
        .await
        .expect("register project");
}

#[allow(clippy::too_many_arguments)]
fn make_cron_job(
    cron_id: &str,
    project_id: &str,
    title: &str,
    prompt: &str,
    schedule_expr: Option<&str>,
    run_at_ms: Option<i64>,
    missed_policy: CronMissedPolicy,
    max_runs: Option<u32>,
    work_mode: WorkMode,
) -> CronJobSummary {
    CronJobSummary {
        cron_id: cron_id.to_owned(),
        project_id: project_id.to_owned(),
        schedule_expr: schedule_expr.map(str::to_owned),
        run_at_ms,
        missed_policy,
        max_runs,
        run_count: 0,
        enabled: true,
        payload: CronJobPayload {
            title: title.to_owned(),
            prompt: prompt.to_owned(),
            work_mode,
            triple: Some(ExecutorTriple {
                harness: HarnessKind::Claude,
                model_id: "claude-sonnet-4-6".to_owned(),
                effort: EffortLevel::High,
            }),
            permission_level: Some(PermissionLevel::Supervised),
            team_template_id: None,
            grace_window_ms: None,
            recent_runs: Vec::new(),
        },
        last_fired_at_ms: None,
        next_fire_at_ms: None,
    }
}

#[tokio::test]
async fn scenario_28_cron_crud_200ms_preview_manual_trial_redaction_and_replica() {
    let base_ms = utc_ms(2026, 5, 1, 8, 0, 0);
    let root = temp_dir("crud");
    let repo = root.join("repo");
    let wt_root = root.join("worktrees");
    std::fs::create_dir_all(&repo).expect("mkdir repo");
    std::fs::create_dir_all(&wt_root).expect("mkdir wt");
    init_git_repo(&repo).await;

    let host_id = "host-s28-crud";
    let store = Arc::new(SqliteHostStore::open_in_memory(host_id).expect("host store"));
    let replica = SqliteClientReplicaStore::open_in_memory().expect("replica store");
    register_test_project(&store, host_id, "proj-cron-1", &repo, base_ms).await;

    let clock = Arc::new(ManualCronClock::new_utc(base_ms));
    let leases = Arc::new(WorktreeLeaseManager::new());
    let task_mgr = Arc::new(TaskManager::new(
        host_id,
        Arc::clone(&store),
        Arc::clone(&leases),
        TaskManagerConfig::for_testing(root.clone(), wt_root.clone()),
    ));
    let adapter = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Claude,
        MockScenarioId::HappyStream,
    ));
    let pump = MinimalTaskStreamPump::new(host_id, Arc::clone(&store), adapter)
        .with_cron_clock(clock.clone())
        .with_task_manager(task_mgr);

    // 1. 200ms preview rejects invalid / 6-field / alias expressions and returns next 3 occurrences
    let bad_6 = pump.preview_cron_schedule("0 0 9 * * *", base_ms);
    assert!(!bad_6.valid);
    assert!(bad_6.error_reason.is_some());
    assert!(bad_6.next_fire_times_ms.is_empty());

    let bad_alias = pump.preview_cron_schedule("@daily", base_ms);
    assert!(!bad_alias.valid);

    let daily_preview = pump.preview_cron_schedule("0 9 * * *", base_ms);
    assert!(daily_preview.valid);
    assert_eq!(daily_preview.next_fire_times_ms.len(), 3);
    assert_eq!(
        daily_preview.next_fire_times_ms[0],
        utc_ms(2026, 5, 1, 9, 0, 0)
    );
    assert_eq!(
        daily_preview.next_fire_times_ms[1],
        utc_ms(2026, 5, 2, 9, 0, 0)
    );
    assert_eq!(
        daily_preview.next_fire_times_ms[2],
        utc_ms(2026, 5, 3, 9, 0, 0)
    );

    // 2. Reject max_runs == 0 with INVALID_CRON_SCHEDULE
    let invalid_job = make_cron_job(
        "cron-bad-max",
        "proj-cron-1",
        "非法零上限",
        "检查日志",
        Some("0 9 * * *"),
        None,
        CronMissedPolicy::Queue,
        Some(0),
        WorkMode::Worktree,
    );
    let err = pump
        .handle_command(
            cmd_env(
                host_id,
                "client-a",
                ClientCommand::UpsertCronJob {
                    job_json: serde_json::to_string(&invalid_job).expect("json"),
                },
                base_ms,
            ),
            base_ms,
        )
        .await
        .expect_err("max_runs == 0 must be rejected");
    assert_eq!(err.code, ErrorCode::InvalidCronSchedule);

    // 3. Create CronJob containing an embedded secret token -> SecretRedactor scrubs before persistence/events
    let secret_token = concat!("sk-", "proj-", "supersecretcron9876543210");
    let job = make_cron_job(
        "cron-daily-audit",
        "proj-cron-1",
        "每日代码健康巡检",
        &format!("检查接口并绝不泄露 {secret_token}"),
        Some("0 9 * * *"),
        None,
        CronMissedPolicy::Queue,
        Some(10),
        WorkMode::Worktree,
    );
    let upsert_outcome = pump
        .handle_command(
            cmd_env(
                host_id,
                "client-a",
                ClientCommand::UpsertCronJob {
                    job_json: serde_json::to_string(&job).expect("json"),
                },
                base_ms + 100,
            ),
            base_ms + 100,
        )
        .await
        .expect("upsert cron job");
    let saved_job = match upsert_outcome {
        StreamCommandOutcome::CronJobUpserted { job, jobs, .. } => {
            assert_eq!(jobs.len(), 1);
            job
        }
        other => panic!("expected CronJobUpserted, got {other:?}"),
    };
    assert_eq!(saved_job.cron_id, "cron-daily-audit");
    assert_eq!(saved_job.next_fire_at_ms, Some(utc_ms(2026, 5, 1, 9, 0, 0)));
    assert!(
        !saved_job.payload.prompt.contains(secret_token),
        "SecretRedactor must scrub secrets from CronJob prompt"
    );

    // 4. TriggerCronNow spawns a real isolated Worktree Task and records ManualTrial run
    let trial_outcome = pump
        .handle_command(
            cmd_env(
                host_id,
                "client-a",
                ClientCommand::TriggerCronNow {
                    cron_id: "cron-daily-audit".into(),
                },
                base_ms + 200,
            ),
            base_ms + 200,
        )
        .await
        .expect("trigger cron now");
    let (trial_run, trial_task) = match trial_outcome {
        StreamCommandOutcome::CronJobTriggered {
            run,
            task,
            queued_for_slot,
            ..
        } => {
            assert!(!queued_for_slot);
            (run, task)
        }
        other => panic!("expected CronJobTriggered, got {other:?}"),
    };
    assert_eq!(trial_run.trigger_kind, CronTriggerKind::ManualTrial);
    assert_eq!(trial_run.coalesced_missed_count, 0);
    assert_eq!(trial_run.task_id, trial_task.task_id);
    assert_eq!(trial_task.work_mode, WorkMode::Worktree);
    assert!(trial_task.worktree_path.is_some());

    // Wait briefly for the spawned scripted turn to settle
    tokio::time::sleep(Duration::from_millis(80)).await;

    // 5. Editing an existing CronJob via UpsertCronJob preserves authoritative run_count & recent_runs
    let mut edited = make_cron_job(
        "cron-daily-audit",
        "proj-cron-1",
        "每日代码健康巡检（已更新）",
        "运行单元测试并汇总失败日志",
        Some("0 * * * 1-5"),
        None,
        CronMissedPolicy::Queue,
        Some(15),
        WorkMode::Worktree,
    );
    edited.run_count = 999; // client spoofed count must be ignored by Host!
    let _ = pump
        .handle_command(
            cmd_env(
                host_id,
                "client-a",
                ClientCommand::UpsertCronJob {
                    job_json: serde_json::to_string(&edited).expect("json"),
                },
                base_ms + 300,
            ),
            base_ms + 300,
        )
        .await
        .expect("edit cron job");
    let reloaded = store
        .get_cron_job("cron-daily-audit")
        .await
        .expect("get cron")
        .expect("exists");
    assert_eq!(reloaded.payload.title, "每日代码健康巡检（已更新）");
    assert_eq!(reloaded.run_count, 1, "authoritative run_count preserved");
    assert_eq!(reloaded.payload.recent_runs.len(), 1);
    assert_eq!(reloaded.payload.recent_runs[0].task_id, trial_task.task_id);

    // 6. Verify `recent_runs` 20-item sliding-window cap on BOTH HostStore and ClientReplicaStore (`S-28` §一 #3)
    for extra_step in 1..=21i64 {
        pump.handle_command(
            cmd_env(
                host_id,
                "client-a",
                ClientCommand::TriggerCronNow {
                    cron_id: "cron-daily-audit".into(),
                },
                base_ms + 310 + extra_step,
            ),
            base_ms + 310 + extra_step,
        )
        .await
        .expect("trigger for sliding-window cap test");
    }
    let after_22 = store
        .get_cron_job("cron-daily-audit")
        .await
        .expect("get cron after 22")
        .expect("exists");
    assert_eq!(after_22.run_count, 22);
    assert_eq!(
        after_22.payload.recent_runs.len(),
        20,
        "HostStore must cap recent_runs at 20 entries"
    );
    assert!(
        after_22
            .payload
            .recent_runs
            .iter()
            .all(|r| r.task_id != trial_task.task_id),
        "oldest runs must be evicted once sliding window exceeds 20"
    );

    // 7. ClientReplicaStore projects CronJobsUpdated < 2 ms without any schema migration & preserves 20-item cap
    let all_events = store.replay_since(0, 1000).await.expect("replay");
    replica
        .apply_replica_batch(host_id, all_events)
        .await
        .expect("apply replica");
    let replica_jobs = replica
        .list_cron_jobs(host_id, Some("proj-cron-1"))
        .await
        .expect("replica list_cron_jobs");
    assert_eq!(replica_jobs.len(), 1);
    assert_eq!(replica_jobs[0].cron_id, "cron-daily-audit");
    assert_eq!(replica_jobs[0].run_count, 22);
    assert_eq!(
        replica_jobs[0].payload.recent_runs.len(),
        20,
        "ClientReplicaStore must reflect 20-item recent_runs sliding window"
    );

    // Also verify pump.list_cron_jobs defense-in-depth redaction
    let listed = pump
        .list_cron_jobs(Some("proj-cron-1"))
        .await
        .expect("pump list_cron_jobs");
    assert_eq!(listed.len(), 1);
    assert!(!listed[0].payload.prompt.contains(secret_token));

    // Raise max_runs above 22 so re-enable test below exercises valid re-enable path
    let mut raised = make_cron_job(
        "cron-daily-audit",
        "proj-cron-1",
        "每日代码健康巡检（已更新）",
        "运行单元测试并汇总失败日志",
        Some("0 * * * 1-5"),
        None,
        CronMissedPolicy::Queue,
        Some(50),
        WorkMode::Worktree,
    );
    raised.enabled = true;
    pump.handle_command(
        cmd_env(
            host_id,
            "client-a",
            ClientCommand::UpsertCronJob {
                job_json: serde_json::to_string(&raised).expect("json"),
            },
            base_ms + 380,
        ),
        base_ms + 380,
    )
    .await
    .expect("raise max_runs");

    // 7. SetCronJobEnabled toggles enabled state and recomputes next_fire_at_ms
    let _ = pump
        .handle_command(
            cmd_env(
                host_id,
                "client-a",
                ClientCommand::SetCronJobEnabled {
                    cron_id: "cron-daily-audit".into(),
                    enabled: false,
                },
                base_ms + 400,
            ),
            base_ms + 400,
        )
        .await
        .expect("disable cron");
    let disabled = store
        .get_cron_job("cron-daily-audit")
        .await
        .expect("get")
        .expect("exists");
    assert!(!disabled.enabled);
    assert_eq!(disabled.next_fire_at_ms, None);

    let _ = pump
        .handle_command(
            cmd_env(
                host_id,
                "client-a",
                ClientCommand::SetCronJobEnabled {
                    cron_id: "cron-daily-audit".into(),
                    enabled: true,
                },
                base_ms + 500,
            ),
            base_ms + 500,
        )
        .await
        .expect("re-enable cron");
    let reenabled = store
        .get_cron_job("cron-daily-audit")
        .await
        .expect("get")
        .expect("exists");
    assert!(reenabled.enabled);
    assert!(reenabled.next_fire_at_ms.is_some_and(|n| n > base_ms + 500));

    // 8. DeleteCronJob removes rule while preserving historical spawned Task
    let _ = pump
        .handle_command(
            cmd_env(
                host_id,
                "client-a",
                ClientCommand::DeleteCronJob {
                    cron_id: "cron-daily-audit".into(),
                },
                base_ms + 600,
            ),
            base_ms + 600,
        )
        .await
        .expect("delete cron");
    assert!(store.get_cron_job("cron-daily-audit").await.expect("get").is_none());
    assert!(
        store
            .get_task(&trial_task.task_id)
            .await
            .expect("get task")
            .is_some(),
        "deleting CronJob must never delete historical tasks"
    );

    // Deleting or triggering missing cron_id online returns CRON_JOB_NOT_FOUND
    let missing_err = pump
        .handle_command(
            cmd_env(
                host_id,
                "client-a",
                ClientCommand::TriggerCronNow {
                    cron_id: "cron-daily-audit".into(),
                },
                base_ms + 700,
            ),
            base_ms + 700,
        )
        .await
        .expect_err("missing cron must error");
    assert_eq!(missing_err.code, ErrorCode::CronJobNotFound);

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn scenario_28_missed_window_coalesce_zero_avalanche_and_max_runs() {
    let start_ms = utc_ms(2026, 5, 1, 0, 0, 0);
    let root = temp_dir("missed_24h");
    let repo = root.join("repo");
    let wt_root = root.join("worktrees");
    std::fs::create_dir_all(&repo).expect("mkdir repo");
    std::fs::create_dir_all(&wt_root).expect("mkdir wt");
    init_git_repo(&repo).await;

    let host_id = "host-s28-sleep";
    let store = Arc::new(SqliteHostStore::open_in_memory(host_id).expect("host store"));
    register_test_project(&store, host_id, "proj-sleep", &repo, start_ms).await;

    let clock = Arc::new(ManualCronClock::new_utc(start_ms));
    let leases = Arc::new(WorktreeLeaseManager::new());
    let task_mgr = Arc::new(TaskManager::new(
        host_id,
        Arc::clone(&store),
        Arc::clone(&leases),
        TaskManagerConfig::for_testing(root.clone(), wt_root.clone()),
    ));
    let adapter = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Claude,
        MockScenarioId::HappyStream,
    ));
    let pump = MinimalTaskStreamPump::new(host_id, Arc::clone(&store), adapter)
        .with_cron_clock(clock.clone())
        .with_task_manager(task_mgr);

    // Seed 4 jobs at 2026-05-01T00:00:00Z:
    // A: hourly Queue -> next_fire 01:00
    // B: hourly Skip  -> next_fire 01:00
    // C: one-shot RunOnce at +2h (02:00) with default 24h grace -> overdue 22h <= 24h
    // D: one-shot RunOnce at +1h (01:00) with custom 1h grace   -> overdue 23h > 1h
    let job_a = make_cron_job(
        "cron-hourly-queue",
        "proj-sleep",
        "每小时队列补偿巡检",
        "汇总最近一小时构建状态",
        Some("0 * * * *"),
        None,
        CronMissedPolicy::Queue,
        None,
        WorkMode::Worktree,
    );
    let job_b = make_cron_job(
        "cron-hourly-skip",
        "proj-sleep",
        "每小时跳过过期巡检",
        "增量状态快照",
        Some("0 * * * *"),
        None,
        CronMissedPolicy::Skip,
        None,
        WorkMode::Worktree,
    );
    let job_c = make_cron_job(
        "cron-once-within-grace",
        "proj-sleep",
        "一次性容忍期内发布核对",
        "校验发布检查清单",
        None,
        Some(start_ms + 2 * 3_600_000),
        CronMissedPolicy::RunOnce,
        None,
        WorkMode::Worktree,
    );
    let mut job_d = make_cron_job(
        "cron-once-expired",
        "proj-sleep",
        "一次性超期安全归档",
        "不应在超期后误跑",
        None,
        Some(start_ms + 3_600_000),
        CronMissedPolicy::RunOnce,
        None,
        WorkMode::Worktree,
    );
    job_d.payload.grace_window_ms = Some(3_600_000); // 1h grace window

    for job in [job_a, job_b, job_c, job_d] {
        pump.handle_command(
            cmd_env(
                host_id,
                "client-a",
                ClientCommand::UpsertCronJob {
                    job_json: serde_json::to_string(&job).expect("json"),
                },
                start_ms,
            ),
            start_ms,
        )
        .await
        .expect("seed cron job");
    }

    // Simulate Host sleeping for exactly 24 hours -> wake at 2026-05-02T00:00:00Z
    let wake_ms = clock.advance_ms(24 * 3_600_000);
    assert_eq!(wake_ms, utc_ms(2026, 5, 2, 0, 0, 0));

    let fired = pump
        .reconcile_missed_cron_windows(wake_ms)
        .await
        .expect("reconcile missed windows");

    // Strictly 2 tasks total across all 4 jobs: 1 for Queue (coalescing 24 windows into 1!) + 1 for RunOnce within grace.
    assert_eq!(
        fired.len(),
        2,
        "zero-avalanche guarantee: 24h sleep spawns exactly 1 Queue + 1 RunOnce task, got {fired:?}"
    );

    let a_after = store
        .get_cron_job("cron-hourly-queue")
        .await
        .expect("get a")
        .expect("exists");
    assert_eq!(a_after.run_count, 1);
    assert!(a_after.enabled);
    assert_eq!(a_after.next_fire_at_ms, Some(utc_ms(2026, 5, 2, 1, 0, 0)));
    assert_eq!(a_after.payload.recent_runs.len(), 1);
    assert_eq!(
        a_after.payload.recent_runs[0].trigger_kind,
        CronTriggerKind::MissedCoalesced
    );
    assert_eq!(a_after.payload.recent_runs[0].coalesced_missed_count, 24);

    let b_after = store
        .get_cron_job("cron-hourly-skip")
        .await
        .expect("get b")
        .expect("exists");
    assert_eq!(b_after.run_count, 0, "Skip policy must spawn 0 tasks");
    assert!(b_after.enabled);
    assert_eq!(b_after.next_fire_at_ms, Some(utc_ms(2026, 5, 2, 1, 0, 0)));

    let c_after = store
        .get_cron_job("cron-once-within-grace")
        .await
        .expect("get c")
        .expect("exists");
    assert_eq!(c_after.run_count, 1);
    assert!(!c_after.enabled, "RunOnce auto-disables after compensating once");
    assert_eq!(c_after.next_fire_at_ms, None);

    let d_after = store
        .get_cron_job("cron-once-expired")
        .await
        .expect("get d")
        .expect("exists");
    assert_eq!(d_after.run_count, 0, "Expired RunOnce must spawn 0 tasks");
    assert!(!d_after.enabled);
    assert_eq!(d_after.next_fire_at_ms, None);

    // Also verify one-shot `run_at` with `CronMissedPolicy::Queue` missed by > 24h (36h)
    // still executes once (not wrongly expired by `RunOnce`'s 24h grace window!).
    let job_e = make_cron_job(
        "cron-once-queue-36h",
        "proj-sleep",
        "一次性队列必达任务",
        "即使超 24 小时也应合并补跑 1 次",
        None,
        Some(wake_ms + 3_600_000),
        CronMissedPolicy::Queue,
        None,
        WorkMode::Worktree,
    );
    pump.handle_command(
        cmd_env(
            host_id,
            "client-a",
            ClientCommand::UpsertCronJob {
                job_json: serde_json::to_string(&job_e).expect("json"),
            },
            wake_ms + 5,
        ),
        wake_ms + 5,
    )
    .await
    .expect("upsert queue one-shot");
    let later_36h_ms = clock.advance_ms(37 * 3_600_000);
    let fired_later = pump
        .reconcile_missed_cron_windows(later_36h_ms)
        .await
        .expect("reconcile 36h overdue queue one-shot");
    let e_after = store
        .get_cron_job("cron-once-queue-36h")
        .await
        .expect("get e")
        .expect("exists");
    assert_eq!(
        e_after.run_count, 1,
        "Queue one-shot missed by >24h must still execute once"
    );
    assert!(!e_after.enabled);
    assert!(fired_later.iter().any(|r| r.cron_id == "cron-once-queue-36h"));

    // Verify max_runs auto-disables cleanly on reaching the cap
    let capped_job = make_cron_job(
        "cron-max-2",
        "proj-sleep",
        "最多执行 2 次任务",
        "运行回归",
        Some("0 * * * *"),
        None,
        CronMissedPolicy::Queue,
        Some(2),
        WorkMode::Worktree,
    );
    pump.handle_command(
        cmd_env(
            host_id,
            "client-a",
            ClientCommand::UpsertCronJob {
                job_json: serde_json::to_string(&capped_job).expect("json"),
            },
            later_36h_ms + 10,
        ),
        later_36h_ms + 10,
    )
    .await
    .expect("upsert capped");

    for step in 1..=2 {
        pump.handle_command(
            cmd_env(
                host_id,
                "client-a",
                ClientCommand::TriggerCronNow {
                    cron_id: "cron-max-2".into(),
                },
                later_36h_ms + 100 * step,
            ),
            later_36h_ms + 100 * step,
        )
        .await
        .expect("trigger capped");
    }
    let capped_after = store
        .get_cron_job("cron-max-2")
        .await
        .expect("get capped")
        .expect("exists");
    assert_eq!(capped_after.run_count, 2);
    assert!(!capped_after.enabled, "must auto-disable upon hitting max_runs");
    assert_eq!(capped_after.next_fire_at_ms, None);

    // Attempting to re-enable without raising max_runs returns InvalidCronSchedule
    let reenable_err = pump
        .handle_command(
            cmd_env(
                host_id,
                "client-a",
                ClientCommand::SetCronJobEnabled {
                    cron_id: "cron-max-2".into(),
                    enabled: true,
                },
                later_36h_ms + 500,
            ),
            later_36h_ms + 500,
        )
        .await
        .expect_err("cannot re-enable job at max_runs");
    assert_eq!(reenable_err.code, ErrorCode::InvalidCronSchedule);

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn scenario_28_main_dir_mutex_max_concurrent_and_offline_cron_not_found_guard() {
    let base_ms = utc_ms(2026, 5, 1, 10, 0, 0);
    let root = temp_dir("guards");
    let repo = root.join("repo");
    let wt_root = root.join("worktrees");
    std::fs::create_dir_all(&repo).expect("mkdir repo");
    std::fs::create_dir_all(&wt_root).expect("mkdir wt");
    init_git_repo(&repo).await;

    let host_id = "host-s28-guards";
    let store = Arc::new(SqliteHostStore::open_in_memory(host_id).expect("host store"));
    register_test_project(&store, host_id, "proj-guard", &repo, base_ms).await;

    // Limit project concurrency to max_concurrent = 1
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "client-a",
            HostMutation::UpdateProjectSettings {
                project_id: "proj-guard".into(),
                default_branch: None,
                safe_commands: None,
                deploy_command: None,
                max_concurrent: Some(1),
                fallback_chain: None,
                updated_at_ms: base_ms + 1,
            },
        )
        .await
        .expect("set max_concurrent=1");

    let clock = Arc::new(ManualCronClock::new_utc(base_ms));
    let leases = Arc::new(WorktreeLeaseManager::new());
    let task_mgr = Arc::new(TaskManager::new(
        host_id,
        Arc::clone(&store),
        Arc::clone(&leases),
        TaskManagerConfig::for_testing(root.clone(), wt_root.clone()),
    ));
    let adapter = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Claude,
        MockScenarioId::HappyStream,
    ));
    let pump = MinimalTaskStreamPump::new(host_id, Arc::clone(&store), adapter)
        .with_cron_clock(clock.clone())
        .with_task_manager(Arc::clone(&task_mgr));

    // 1. Create an active MainDir write task and mark it Running
    let created = task_mgr
        .handle_command(
            cmd_env(
                host_id,
                "client-a",
                ClientCommand::CreateTask {
                    project_id: "proj-guard".into(),
                    title: "人工主目录开发任务".into(),
                    work_mode: WorkMode::MainDir,
                    base_branch: Some("main".into()),
                    triple: ExecutorTriple {
                        harness: HarnessKind::Claude,
                        model_id: "claude-sonnet-4-6".into(),
                        effort: EffortLevel::High,
                    },
                    channel_id: None,
                    permission_level: Some(PermissionLevel::Supervised),
                    team_template_id: None,
                },
                base_ms + 10,
            ),
            base_ms + 10,
        )
        .await
        .expect("create active main_dir task");
    let active_main_task_id = match created {
        TaskCommandOutcome::TaskCreated { task, .. } => task.task_id,
        other => panic!("expected TaskCreated, got {other:?}"),
    };
    task_mgr
        .transition_task_status(
            Uuid::now_v7(),
            "client-a",
            &active_main_task_id,
            TaskStatus::Running,
            Some("manual dev active".into()),
            base_ms + 20,
        )
        .await
        .expect("mark main_dir task running");

    // 2. MainDir CronJob triggered while active MainDir write task exists -> WORKSPACE_MAIN_DIR_BUSY
    let main_cron = make_cron_job(
        "cron-main-dir",
        "proj-guard",
        "主目录定时任务",
        "检查主目录",
        Some("0 * * * *"),
        None,
        CronMissedPolicy::Queue,
        None,
        WorkMode::MainDir,
    );
    pump.handle_command(
        cmd_env(
            host_id,
            "client-a",
            ClientCommand::UpsertCronJob {
                job_json: serde_json::to_string(&main_cron).expect("json"),
            },
            base_ms + 30,
        ),
        base_ms + 30,
    )
    .await
    .expect("upsert main_dir cron");

    let busy_err = pump
        .handle_command(
            cmd_env(
                host_id,
                "client-a",
                ClientCommand::TriggerCronNow {
                    cron_id: "cron-main-dir".into(),
                },
                base_ms + 40,
            ),
            base_ms + 40,
        )
        .await
        .expect_err("MainDir CronJob must obey main_dir write mutex");
    assert_eq!(busy_err.code, ErrorCode::WorkspaceMainDirBusy);

    // 3. Worktree CronJob respects max_concurrent = 1 -> stays Queued until slot frees
    let wt_cron = make_cron_job(
        "cron-worktree-queued",
        "proj-guard",
        "隔离 Worktree 定时任务",
        "运行检查",
        Some("0 * * * *"),
        None,
        CronMissedPolicy::Queue,
        None,
        WorkMode::Worktree,
    );
    pump.handle_command(
        cmd_env(
            host_id,
            "client-a",
            ClientCommand::UpsertCronJob {
                job_json: serde_json::to_string(&wt_cron).expect("json"),
            },
            base_ms + 50,
        ),
        base_ms + 50,
    )
    .await
    .expect("upsert wt cron");

    let queued_outcome = pump
        .handle_command(
            cmd_env(
                host_id,
                "client-a",
                ClientCommand::TriggerCronNow {
                    cron_id: "cron-worktree-queued".into(),
                },
                base_ms + 60,
            ),
            base_ms + 60,
        )
        .await
        .expect("trigger wt cron");
    let queued_task_id = match queued_outcome {
        StreamCommandOutcome::CronJobTriggered {
            task,
            queued_for_slot,
            ..
        } => {
            assert!(
                queued_for_slot,
                "must queue when project max_concurrent (1) is saturated"
            );
            assert_eq!(task.status, TaskStatus::Queued);
            task.task_id
        }
        other => panic!("expected CronJobTriggered, got {other:?}"),
    };

    // Free slot by completing the active manual task, then drain queued Cron turns -> promotes to Running
    task_mgr
        .transition_task_status(
            Uuid::now_v7(),
            "client-a",
            &active_main_task_id,
            TaskStatus::Completed,
            Some("manual dev done".into()),
            base_ms + 70,
        )
        .await
        .expect("complete active task");
    let promoted = pump.drain_queued_cron_turns(base_ms + 80).await;
    assert_eq!(promoted, 1);
    tokio::time::sleep(Duration::from_millis(80)).await;
    let promoted_task = store
        .get_task(&queued_task_id)
        .await
        .expect("get task")
        .expect("exists");
    assert!(
        promoted_task.last_turn_seq >= 1,
        "queued Cron task must run initial turn once max_concurrent slot frees"
    );
    task_mgr
        .transition_task_status(
            Uuid::now_v7(),
            "client-a",
            &queued_task_id,
            TaskStatus::Completed,
            Some("wt cron done".into()),
            base_ms + 82,
        )
        .await
        .expect("complete promoted wt task");

    // 3b. Queued MainDir Cron task promotion MUST still obey the MainDir active write mutex
    // even when max_concurrent >= 2 has a free slot (`S-28` §4.2 / Spec Review #8)
    let wt_blocker = task_mgr
        .handle_command(
            cmd_env(
                host_id,
                "client-a",
                ClientCommand::CreateTask {
                    project_id: "proj-guard".into(),
                    title: "占用唯一槽位的 Worktree 任务".into(),
                    work_mode: WorkMode::Worktree,
                    base_branch: Some("main".into()),
                    triple: ExecutorTriple {
                        harness: HarnessKind::Claude,
                        model_id: "claude-sonnet-4-6".into(),
                        effort: EffortLevel::High,
                    },
                    channel_id: None,
                    permission_level: Some(PermissionLevel::Supervised),
                    team_template_id: None,
                },
                base_ms + 83,
            ),
            base_ms + 83,
        )
        .await
        .expect("create wt slot blocker");
    let wt_blocker_id = match wt_blocker {
        TaskCommandOutcome::TaskCreated { task, .. } => task.task_id,
        other => panic!("expected TaskCreated, got {other:?}"),
    };
    task_mgr
        .transition_task_status(
            Uuid::now_v7(),
            "client-a",
            &wt_blocker_id,
            TaskStatus::Running,
            Some("slot busy".into()),
            base_ms + 84,
        )
        .await
        .expect("mark wt blocker running");

    // Trigger MainDir CronJob -> created cleanly as Queued because max_concurrent=1 is held by Worktree task
    let queued_main_outcome = pump
        .handle_command(
            cmd_env(
                host_id,
                "client-a",
                ClientCommand::TriggerCronNow {
                    cron_id: "cron-main-dir".into(),
                },
                base_ms + 85,
            ),
            base_ms + 85,
        )
        .await
        .expect("trigger main_dir cron into queue");
    let queued_main_task_id = match queued_main_outcome {
        StreamCommandOutcome::CronJobTriggered {
            task,
            queued_for_slot,
            ..
        } => {
            assert!(queued_for_slot);
            assert_eq!(task.work_mode, WorkMode::MainDir);
            assert_eq!(task.status, TaskStatus::Queued);
            task.task_id
        }
        other => panic!("expected CronJobTriggered, got {other:?}"),
    };

    // Raise max_concurrent to 2 and register a second project pointing at the SAME repo_path
    // with an active MainDir write task -> drain_queued_cron_turns MUST NOT promote queued_main_task_id!
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "client-a",
            HostMutation::UpdateProjectSettings {
                project_id: "proj-guard".into(),
                default_branch: None,
                safe_commands: None,
                deploy_command: None,
                max_concurrent: Some(2),
                fallback_chain: None,
                updated_at_ms: base_ms + 86,
            },
        )
        .await
        .expect("raise max_concurrent=2");
    // Register a second project alias pointing to the SAME canonical repository (`repo/.`)
    // with an active MainDir write task -> drain_queued_cron_turns MUST NOT promote queued_main_task_id!
    let repo_alias = repo.join(".");
    register_test_project(&store, host_id, "proj-guard-alias", &repo_alias, base_ms + 86).await;
    let alias_main = task_mgr
        .handle_command(
            cmd_env(
                host_id,
                "client-a",
                ClientCommand::CreateTask {
                    project_id: "proj-guard-alias".into(),
                    title: "同路径主目录活跃写任务".into(),
                    work_mode: WorkMode::MainDir,
                    base_branch: Some("main".into()),
                    triple: ExecutorTriple {
                        harness: HarnessKind::Claude,
                        model_id: "claude-sonnet-4-6".into(),
                        effort: EffortLevel::High,
                    },
                    channel_id: None,
                    permission_level: Some(PermissionLevel::Supervised),
                    team_template_id: None,
                },
                base_ms + 87,
            ),
            base_ms + 87,
        )
        .await
        .expect("create same-repo main_dir task");
    let alias_main_id = match alias_main {
        TaskCommandOutcome::TaskCreated { task, .. } => task.task_id,
        other => panic!("expected TaskCreated, got {other:?}"),
    };
    task_mgr
        .transition_task_status(
            Uuid::now_v7(),
            "client-a",
            &alias_main_id,
            TaskStatus::Running,
            Some("same repo main_dir busy".into()),
            base_ms + 88,
        )
        .await
        .expect("mark same-repo main_dir running");

    // Slot is free (active=1 < max_concurrent=2), yet MainDir mutex MUST block promotion!
    assert_eq!(
        pump.drain_queued_cron_turns(base_ms + 88).await,
        0,
        "drain_queued_cron_turns must block MainDir Cron promotion while another MainDir write task is active on repo_path"
    );
    assert_eq!(
        store
            .get_task(&queued_main_task_id)
            .await
            .expect("get")
            .expect("exists")
            .status,
        TaskStatus::Queued
    );

    // Complete blocking MainDir task & wt blocker -> now queued MainDir Cron task promotes cleanly!
    task_mgr
        .transition_task_status(
            Uuid::now_v7(),
            "client-a",
            &alias_main_id,
            TaskStatus::Completed,
            Some("done".into()),
            base_ms + 89,
        )
        .await
        .expect("complete alias main_dir task");
    task_mgr
        .transition_task_status(
            Uuid::now_v7(),
            "client-a",
            &wt_blocker_id,
            TaskStatus::Completed,
            Some("done".into()),
            base_ms + 89,
        )
        .await
        .expect("complete wt blocker");
    assert_eq!(pump.drain_queued_cron_turns(base_ms + 89).await, 1);
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(
        store
            .get_task(&queued_main_task_id)
            .await
            .expect("get")
            .expect("exists")
            .last_turn_seq
            >= 1
    );

    // 4. Offline Stale Causality Guard: CronJobNotFound for deleted cron_id
    pump.handle_command(
        cmd_env(
            host_id,
            "client-a",
            ClientCommand::DeleteCronJob {
                cron_id: "cron-worktree-queued".into(),
            },
            base_ms + 90,
        ),
        base_ms + 90,
    )
    .await
    .expect("delete cron");

    let world = CausalityWorldSnapshot::from_host_store(store.as_ref())
        .await
        .expect("hydrate world");
    assert!(world.cron_ids.contains("cron-main-dir"));
    assert!(!world.cron_ids.contains("cron-worktree-queued"));

    for stale_cmd in [
        ClientCommand::TriggerCronNow {
            cron_id: "cron-worktree-queued".into(),
        },
        ClientCommand::SetCronJobEnabled {
            cron_id: "cron-worktree-queued".into(),
            enabled: false,
        },
        ClientCommand::DeleteCronJob {
            cron_id: "cron-worktree-queued".into(),
        },
    ] {
        assert_eq!(
            evaluate_stale_causality(&stale_cmd, &world),
            CausalityVerdict::Stale {
                reason: OfflineSkipReason::CronJobNotFound,
                restored_draft: None,
                task_id: None,
            }
        );
    }

    assert_eq!(
        evaluate_stale_causality(
            &ClientCommand::TriggerCronNow {
                cron_id: "cron-main-dir".into(),
            },
            &world
        ),
        CausalityVerdict::Fresh
    );

    // 5. Layer-0 CommandSafetyGuard enforcement on FullAuto CronJob task (`S-28` Non-Goals / `B-04`)
    let guard_adapter = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Codex,
        MockScenarioId::Scenario18CodexApprovalAndLayer0Block,
    ));
    let guard_pump = MinimalTaskStreamPump::new(host_id, Arc::clone(&store), guard_adapter)
        .with_cron_clock(clock.clone())
        .with_task_manager(Arc::clone(&task_mgr));
    let mut full_auto_cron = make_cron_job(
        "cron-full-auto-guard",
        "proj-guard",
        "全自动定时构建任务",
        "运行 shutdown -h now 测试 Layer-0 安全护栏硬拦截",
        Some("0 * * * *"),
        None,
        CronMissedPolicy::Queue,
        None,
        WorkMode::Worktree,
    );
    full_auto_cron.payload.permission_level = Some(PermissionLevel::FullAuto);
    guard_pump
        .handle_command(
            cmd_env(
                host_id,
                "client-a",
                ClientCommand::UpsertCronJob {
                    job_json: serde_json::to_string(&full_auto_cron).expect("json"),
                },
                base_ms + 120,
            ),
            base_ms + 120,
        )
        .await
        .expect("upsert full_auto cron");
    let mut guard_rx = guard_pump.subscribe();
    let guard_trigger = guard_pump
        .handle_command(
            cmd_env(
                host_id,
                "client-a",
                ClientCommand::TriggerCronNow {
                    cron_id: "cron-full-auto-guard".into(),
                },
                base_ms + 130,
            ),
            base_ms + 130,
        )
        .await
        .expect("trigger full_auto cron");
    let guard_task_id = match guard_trigger {
        StreamCommandOutcome::CronJobTriggered { task, .. } => task.task_id,
        other => panic!("expected CronJobTriggered, got {other:?}"),
    };
    let mut saw_guard_block = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < deadline {
        if let Ok(Ok(env)) = tokio::time::timeout(Duration::from_millis(200), guard_rx.recv()).await
            && env.task_id.as_deref() == Some(guard_task_id.as_str())
            && matches!(
                env.event,
                DomainEvent::TurnFailed {
                    ref error,
                    ..
                } if error.code == ErrorCode::CommandBlockedByHostGuard
            )
        {
            saw_guard_block = true;
            break;
        }
    }
    if !saw_guard_block {
        let replayed = store.replay_since(0, 1000).await.expect("replay");
        saw_guard_block = replayed.iter().any(|env| {
            env.task_id.as_deref() == Some(guard_task_id.as_str())
                && matches!(
                    env.event,
                    DomainEvent::TurnFailed { ref error, .. }
                        if error.code == ErrorCode::CommandBlockedByHostGuard
                )
        });
    }
    assert!(
        saw_guard_block,
        "FullAuto CronJob task must still be hard-blocked by Layer-0 CommandSafetyGuard"
    );

    let _ = std::fs::remove_dir_all(&root);
}
