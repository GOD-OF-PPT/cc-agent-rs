//! Vertical integration tests for `S-19` Multi-Subscription `Channel` Pool & Zero-Handoff
//! In-Pool Switch, Per-Channel Independent `quota_snapshots`, and `.droid/commands/*.md` Isolation.

use cc_adapters::{
    AdapterCancelToken, AdapterError, ChannelProfileConfig, DoctorProbeConfig, EventSink,
    HarnessAdapter, HarnessCapabilities, HostDoctorProber, QuotaSample, SteerReceiver, TurnOutcome,
    TurnSpec,
};
use cc_crypto::SecretRedactor;
use cc_db::{ClientReplicaStore, HostStore, SqliteClientReplicaStore, SqliteHostStore};
use cc_engine::{
    HostSettingsController, MinimalTaskStreamPump, ProjectCommandOutcome, ProjectManager,
    ProjectManagerConfig, SettingsCommandOutcome, StreamCommandOutcome, TaskCommandOutcome,
    TaskManager, TaskManagerConfig, WorktreeLeaseManager, list_scoped_slash_commands,
};
use cc_protocol::{
    ClientCommand, ClientCommandEnvelope, DomainEvent, EffortLevel, ErrorCode, ExecutorTriple,
    HarnessKind, PermissionLevel, QuotaHealth, RoleSlot, SteerMode, WorkMode,
};
use std::path::{Path, PathBuf};
use std::process::Command as StdCommand;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::Notify;
use uuid::Uuid;

fn make_temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "cc_s19_engine_{tag}_{}_{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn init_git_repo(repo_dir: &Path) {
    std::fs::create_dir_all(repo_dir).expect("mkdir repo");
    let run = |args: &[&str]| {
        let out = StdCommand::new("git")
            .args(args)
            .current_dir(repo_dir)
            .output()
            .expect("git");
        assert!(out.status.success(), "git {:?} failed", args);
    };
    run(&["init", "-b", "main"]);
    run(&["config", "user.email", "s19@example.com"]);
    run(&["config", "user.name", "S19 Tester"]);
    std::fs::write(repo_dir.join("README.md"), "# S-19 Dual Channel Test\n").expect("readme");
    run(&["add", "."]);
    run(&["commit", "-m", "init"]);
}

fn cmd_env(host_id: &str, client: &str, command: ClientCommand) -> ClientCommandEnvelope {
    ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: host_id.to_owned(),
        client_pubkey_hex: client.to_owned(),
        ed25519_sig_hex: None,
        issued_at_ms: 1_760_000_000_000,
        command,
    }
}

type ObservedTurns = Arc<Mutex<Vec<(String, Option<String>)>>>;
type TurnHoldGate = Arc<Mutex<Option<(Arc<Notify>, Arc<Notify>)>>>;

/// Deterministic recording adapter capturing `(channel_id, external_thread_id)` per turn and
/// emitting channel-scoped `DomainEvent::QuotaUpdated` frames.
#[derive(Clone)]
struct RecordingChannelAdapter {
    observed: ObservedTurns,
    hold_turn: TurnHoldGate,
}

impl RecordingChannelAdapter {
    fn new() -> Self {
        Self {
            observed: Arc::new(Mutex::new(Vec::new())),
            hold_turn: Arc::new(Mutex::new(None)),
        }
    }

    fn arm_hold(&self) -> (Arc<Notify>, Arc<Notify>) {
        let entered = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        *self.hold_turn.lock().expect("hold") = Some((Arc::clone(&entered), Arc::clone(&release)));
        (entered, release)
    }

    fn observed(&self) -> Vec<(String, Option<String>)> {
        self.observed.lock().expect("obs").clone()
    }
}

impl HarnessAdapter for RecordingChannelAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Droid
    }

    async fn probe_capabilities(&self) -> Result<HarnessCapabilities, AdapterError> {
        Ok(HarnessCapabilities {
            harness: HarnessKind::Droid,
            cli_version: "0.228.0".to_owned(),
            models: vec!["claude-opus-5-5".to_owned()],
            steer_mode: SteerMode::SoftPreempt,
            supports_updated_input: false,
        })
    }

    async fn run_turn(
        &self,
        spec: TurnSpec,
        sink: EventSink,
        _steer_rx: SteerReceiver,
        cancel: AdapterCancelToken,
    ) -> Result<TurnOutcome, AdapterError> {
        self.observed
            .lock()
            .expect("obs")
            .push((spec.channel_id.clone(), spec.external_thread_id.clone()));

        let held = self.hold_turn.lock().expect("hold").take();
        if let Some((entered, release)) = held {
            entered.notify_waiters();
            tokio::select! {
                _ = cancel.cancelled() => {
                    return Ok(TurnOutcome::Interrupted { duration_ms: 50 });
                }
                _ = release.notified() => {}
            }
        }

        let (usage_pct, health) = if spec.channel_id == "sub-b" {
            (18.5, QuotaHealth::Healthy)
        } else {
            (84.0, QuotaHealth::Warning)
        };
        let _ = sink
            .send(DomainEvent::QuotaUpdated {
                harness: HarnessKind::Droid,
                channel_id: spec.channel_id.clone(),
                usage_pct,
                health,
                resets_at_ms: Some(1_760_050_000_000),
            })
            .await;

        let anchor = spec
            .external_thread_id
            .clone()
            .unwrap_or_else(|| "droid-thread-anchor-s19".to_owned());
        let _ = sink
            .send(DomainEvent::MessageCompleted {
                full_text: format!("channel={} anchor={anchor}", spec.channel_id),
                tps: 80.0,
            })
            .await;

        Ok(TurnOutcome::Completed {
            token_in: 120,
            token_out: 48,
            context_usage_pct: 6.4,
            duration_ms: 140,
            external_thread_id: Some(anchor),
        })
    }

    async fn extract_authoritative_handoff(
        &self,
        _session_anchor: &str,
        _worktree: &Path,
    ) -> Result<Option<String>, AdapterError> {
        Ok(None)
    }

    async fn probe_quota(&self) -> Result<Vec<QuotaSample>, AdapterError> {
        Ok(Vec::new())
    }
}

async fn wait_for_idle<S: HostStore, A: HarnessAdapter>(
    pump: &MinimalTaskStreamPump<S, A>,
    task_id: &str,
) {
    for _ in 0..200 {
        if !pump.is_task_running(task_id).await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("task {task_id} did not become idle");
}

#[tokio::test]
async fn s19_create_task_with_channel_dual_device_in_pool_switch_and_independent_quotas() {
    let tmp = make_temp_dir("dual_switch");
    let repo_dir = tmp.join("repo");
    init_git_repo(&repo_dir);

    let host_id = "host-s19-pool";
    let store = Arc::new(SqliteHostStore::open_in_memory(host_id).expect("host store"));
    let replica = SqliteClientReplicaStore::open_in_memory().expect("replica store");

    // 1. Persist HostDoctorReport with multi-subscription channels (`default` + `sub-b`)
    let prober = HostDoctorProber::new(
        DoctorProbeConfig::isolated(Vec::new(), tmp.join("home"))
            .with_service_probe(|| true)
            .with_channels(vec![
                ChannelProfileConfig {
                    harness: HarnessKind::Droid,
                    channel_id: "default".to_owned(),
                    display_name: "默认订阅 (default)".to_owned(),
                    is_default: true,
                    config_dir: None,
                },
                ChannelProfileConfig {
                    harness: HarnessKind::Droid,
                    channel_id: "sub-b".to_owned(),
                    display_name: "备用订阅 (sub-b)".to_owned(),
                    is_default: false,
                    config_dir: None,
                },
            ]),
    );
    let settings_ctrl = HostSettingsController::new(host_id, Arc::clone(&store), prober);
    let doc_out = settings_ctrl
        .handle_command(cmd_env(host_id, "pk-desk", ClientCommand::RunHostDoctor), 100)
        .await
        .expect("run doctor");
    match doc_out {
        SettingsCommandOutcome::DoctorUpdated { report, .. } => {
            assert!(
                report
                    .channels
                    .iter()
                    .any(|c| c.harness == HarnessKind::Droid && c.channel_id == "sub-b")
            );
        }
        other => panic!("unexpected doctor outcome: {other:?}"),
    }

    // 2. Register project & create two Droid tasks (one explicit `sub-b`, one default `default`)
    let proj_mgr = ProjectManager::new(
        host_id,
        Arc::clone(&store),
        ProjectManagerConfig::for_testing(tmp.join("home"), tmp.join("clones")),
    );
    let project_id = match proj_mgr
        .handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::RegisterProject {
                    repo_path: repo_dir.to_string_lossy().into_owned(),
                    name: Some("s19-repo".to_owned()),
                    default_branch: Some("main".to_owned()),
                    init_if_missing: false,
                },
            ),
            110,
        )
        .await
        .expect("register project")
    {
        ProjectCommandOutcome::ProjectRegistered { project, .. } => project.project_id,
        other => panic!("unexpected: {other:?}"),
    };

    let leases = Arc::new(WorktreeLeaseManager::new());
    let task_mgr = TaskManager::new(
        host_id,
        Arc::clone(&store),
        Arc::clone(&leases),
        TaskManagerConfig::for_testing(tmp.join("home"), tmp.join("worktrees")),
    );

    let droid_triple = ExecutorTriple {
        harness: HarnessKind::Droid,
        model_id: "claude-opus-5-5".to_owned(),
        effort: EffortLevel::High,
    };

    // Task A created explicitly with `channel_id: Some("sub-b")`
    let task_a = match task_mgr
        .handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::CreateTask {
                    project_id: project_id.clone(),
                    title: "Droid Explicit Sub-B".to_owned(),
                    work_mode: WorkMode::Worktree,
                    base_branch: None,
                    triple: droid_triple.clone(),
                    channel_id: Some("sub-b".to_owned()),
                    permission_level: Some(PermissionLevel::FullAuto),
                    team_template_id: None,
                },
            ),
            120,
        )
        .await
        .expect("create task A")
    {
        TaskCommandOutcome::TaskCreated { task, .. } => task,
        other => panic!("unexpected: {other:?}"),
    };
    assert_eq!(task_a.channel_id.as_deref(), Some("sub-b"));
    let loaded_a = store
        .get_task(&task_a.task_id)
        .await
        .expect("get task A")
        .expect("exists");
    assert_eq!(loaded_a.channel_id.as_deref(), Some("sub-b"));

    // Task B created on `default`, runs Turn 1 to establish `external_thread_id`, then switches in-pool!
    let task_b = match task_mgr
        .handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::CreateTask {
                    project_id: project_id.clone(),
                    title: "Droid In-Pool Switch".to_owned(),
                    work_mode: WorkMode::Worktree,
                    base_branch: None,
                    triple: droid_triple.clone(),
                    channel_id: None,
                    permission_level: Some(PermissionLevel::FullAuto),
                    team_template_id: None,
                },
            ),
            130,
        )
        .await
        .expect("create task B")
    {
        TaskCommandOutcome::TaskCreated { task, .. } => task,
        other => panic!("unexpected: {other:?}"),
    };
    assert_eq!(task_b.channel_id.as_deref(), Some("default"));

    let adapter = Arc::new(RecordingChannelAdapter::new());
    let pump = MinimalTaskStreamPump::new(host_id, Arc::clone(&store), Arc::clone(&adapter))
        .with_leases(Arc::clone(&leases));

    // Turn 1 on Task B (`default`) establishes `session_id`, `external_thread_id`, and `(Droid, default)` quota
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-desk",
            ClientCommand::SendTurn {
                task_id: task_b.task_id.clone(),
                prompt: "第一轮在 default 通道".to_owned(),
                mentions: Vec::new(),
                asset_hashes: Vec::new(),
                expected_last_turn_seq: None,
            },
        ),
        200,
    )
    .await
    .expect("turn 1");
    wait_for_idle(&pump, &task_b.task_id).await;

    let sess_before = store
        .get_active_session(&task_b.task_id, RoleSlot::Implementer)
        .await
        .expect("sess before")
        .expect("session exists");
    assert_eq!(sess_before.channel_id, "default");
    assert_eq!(
        sess_before.external_thread_id.as_deref(),
        Some("droid-thread-anchor-s19")
    );

    // 3. Reject switching while a turn is actively running
    let (entered, release) = adapter.arm_hold();
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-desk",
            ClientCommand::SendTurn {
                task_id: task_a.task_id.clone(),
                prompt: "running turn on task A".to_owned(),
                mentions: Vec::new(),
                asset_hashes: Vec::new(),
                expected_last_turn_seq: None,
            },
        ),
        250,
    )
    .await
    .expect("start held turn");
    entered.notified().await;

    let busy_err = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-ios",
                ClientCommand::SwitchExecutor {
                    task_id: task_a.task_id.clone(),
                    target: droid_triple.clone(),
                    channel_id: Some("default".to_owned()),
                    enable_safe_switchback: false,
                },
            ),
            260,
        )
        .await
        .unwrap_err();
    assert_eq!(busy_err.code, ErrorCode::TurnExecutionFailed);
    release.notify_waiters();
    wait_for_idle(&pump, &task_a.task_id).await;

    // 4. Cross-harness switch with empty model_id is rejected cleanly (S-20 unlocks valid cross-harness target switch)
    let cross_err = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::SwitchExecutor {
                    task_id: task_b.task_id.clone(),
                    target: ExecutorTriple {
                        harness: HarnessKind::Codex,
                        model_id: "   ".to_owned(),
                        effort: EffortLevel::Xhigh,
                    },
                    channel_id: Some("default".to_owned()),
                    enable_safe_switchback: false,
                },
            ),
            280,
        )
        .await
        .unwrap_err();
    assert_eq!(cross_err.code, ErrorCode::InvalidProjectConfig);

    // 5. Dual-device concurrent in-pool `SwitchExecutor` (`default -> sub-b`) serializes cleanly!
    let (sw1, sw2) = tokio::join!(
        pump.handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::SwitchExecutor {
                    task_id: task_b.task_id.clone(),
                    target: droid_triple.clone(),
                    channel_id: Some("sub-b".to_owned()),
                    enable_safe_switchback: false,
                },
            ),
            300,
        ),
        pump.handle_command(
            cmd_env(
                host_id,
                "pk-ios",
                ClientCommand::SwitchExecutor {
                    task_id: task_b.task_id.clone(),
                    target: droid_triple.clone(),
                    channel_id: Some("sub-b".to_owned()),
                    enable_safe_switchback: false,
                },
            ),
            301,
        ),
    );
    let o1 = sw1.expect("sw1");
    let o2 = sw2.expect("sw2");
    let outcomes = [&o1, &o2];
    let switched_count = outcomes
        .iter()
        .filter(|o| {
            matches!(
                o,
                StreamCommandOutcome::ExecutorSwitched { channel_id, .. } if channel_id == "sub-b"
            )
        })
        .count();
    let dedup_count = outcomes
        .iter()
        .filter(|o| matches!(o, StreamCommandOutcome::DuplicateIgnored { .. }))
        .count();
    assert_eq!(switched_count, 1, "expected 1 winner: {outcomes:?}");
    assert_eq!(dedup_count, 1, "expected 1 converged loser: {outcomes:?}");

    // Verify zero-handoff preservation of `session_id`, `external_thread_id`, and `worktree_path`
    let sess_after = store
        .get_active_session(&task_b.task_id, RoleSlot::Implementer)
        .await
        .expect("sess after")
        .expect("exists");
    assert_eq!(sess_after.session_id, sess_before.session_id);
    assert_eq!(
        sess_after.external_thread_id,
        sess_before.external_thread_id
    );
    assert_eq!(sess_after.channel_id, "sub-b");

    let wt_path = PathBuf::from(task_b.worktree_path.as_deref().expect("wt"));
    let handoff_dir = wt_path.join(".agents").join("task").join("handoffs");
    assert!(
        !handoff_dir.exists()
            || std::fs::read_dir(&handoff_dir)
                .map(|mut d| d.next().is_none())
                .unwrap_or(true),
        "in-pool channel switch must produce ZERO /handoff artifacts"
    );

    // Turn 2 on Task B now runs on `sub-b` reusing the EXACT same `external_thread_id` anchor!
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-ios",
            ClientCommand::SendTurn {
                task_id: task_b.task_id.clone(),
                prompt: "第二轮在 sub-b 通道池内直切".to_owned(),
                mentions: Vec::new(),
                asset_hashes: Vec::new(),
                expected_last_turn_seq: Some(1),
            },
        ),
        400,
    )
    .await
    .expect("turn 2");
    wait_for_idle(&pump, &task_b.task_id).await;

    let observed = adapter.observed();
    // observed[0] = task_b turn 1 (default, None); observed[1] = task_a (sub-b, None); observed[2] = task_b turn 2 (sub-b, Some(anchor))
    let last_obs = observed.last().expect("last obs");
    assert_eq!(last_obs.0, "sub-b");
    assert_eq!(last_obs.1.as_deref(), Some("droid-thread-anchor-s19"));

    // 6. Verify BOTH `(Droid, default)` and `(Droid, sub-b)` persisted independently in Host & Replica!
    let host_quotas = store.list_quota_snapshots().await.expect("host quotas");
    assert_eq!(host_quotas.len(), 2, "expected 2 independent channel quotas: {host_quotas:?}");
    assert!(host_quotas.iter().any(|q| q.harness == HarnessKind::Droid
        && q.channel_id == "default"
        && (q.usage_pct - 84.0).abs() < 0.1
        && q.health == QuotaHealth::Warning));
    assert!(host_quotas.iter().any(|q| q.harness == HarnessKind::Droid
        && q.channel_id == "sub-b"
        && (q.usage_pct - 18.5).abs() < 0.1
        && q.health == QuotaHealth::Healthy));

    // Replay all WAL events into ClientReplicaStore and verify zero-migration projection!
    let all_events = store.replay_since(0, 500).await.expect("replay");
    replica
        .apply_replica_batch(host_id, all_events)
        .await
        .expect("apply_replica_batch");

    let rep_quotas = replica.list_quotas(host_id).await.expect("rep quotas");
    assert_eq!(rep_quotas.len(), 2);
    assert!(rep_quotas.iter().any(|q| q.channel_id == "default"));
    assert!(rep_quotas.iter().any(|q| q.channel_id == "sub-b"));

    let rep_tasks = replica.list_tasks(host_id, None).await.expect("rep tasks");
    let rep_b = rep_tasks
        .iter()
        .find(|t| t.task_id == task_b.task_id)
        .expect("task b in replica");
    assert_eq!(rep_b.channel_id.as_deref(), Some("sub-b"));

    // 7. Regression guard: `/new` (`ResetTaskSession`) followed by `SwitchExecutor` before next turn
    //    must generate a fresh unique session ID without SQLITE_CONSTRAINT_PRIMARYKEY collision!
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-desk",
            ClientCommand::ResetTaskSession {
                task_id: task_b.task_id.clone(),
            },
        ),
        450,
    )
    .await
    .expect("reset session");
    let post_reset_switch = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::SwitchExecutor {
                    task_id: task_b.task_id.clone(),
                    target: droid_triple,
                    channel_id: Some("default".to_owned()),
                    enable_safe_switchback: false,
                },
            ),
            460,
        )
        .await
        .expect("switch channel cleanly after /new reset");
    assert!(matches!(
        post_reset_switch,
        StreamCommandOutcome::ExecutorSwitched { ref channel_id, .. } if channel_id == "default"
    ));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn s19_droid_and_factory_slash_commands_are_strictly_isolated_to_droid() {
    let tmp = make_temp_dir("slash_iso");
    std::fs::create_dir_all(tmp.join(".droid/commands")).expect("droid cmds");
    std::fs::create_dir_all(tmp.join(".factory/commands")).expect("factory cmds");
    std::fs::create_dir_all(tmp.join(".codex/commands")).expect("codex cmds");
    std::fs::create_dir_all(tmp.join(".claude/commands")).expect("claude cmds");
    std::fs::create_dir_all(tmp.join(".agy/commands")).expect("agy cmds");

    std::fs::write(
        tmp.join(".droid/commands/droid-fast-fix.md"),
        "---\ndescription: Droid quick fix\n---\nRun fast fix\n",
    )
    .expect("write droid");
    std::fs::write(
        tmp.join(".factory/commands/factory-audit.md"),
        "---\ndescription: Factory audit\n---\nAudit\n",
    )
    .expect("write factory");
    std::fs::write(
        tmp.join(".codex/commands/codex-only.md"),
        "---\ndescription: Codex only\n---\n",
    )
    .expect("write codex");
    std::fs::write(
        tmp.join(".claude/commands/claude-only.md"),
        "---\ndescription: Claude only\n---\n",
    )
    .expect("write claude");
    std::fs::write(
        tmp.join(".agy/commands/agy-only.md"),
        "---\ndescription: AGY only\n---\n",
    )
    .expect("write agy");

    let redactor = SecretRedactor::new();
    let droid_cmds = list_scoped_slash_commands(&tmp, HarnessKind::Droid, &redactor);
    let droid_names: Vec<&str> = droid_cmds.iter().map(|c| c.name.as_str()).collect();
    assert!(droid_names.contains(&"/droid-fast-fix"));
    assert!(droid_names.contains(&"/factory-audit"));
    assert!(!droid_names.contains(&"/codex-only"));
    assert!(!droid_names.contains(&"/claude-only"));
    assert!(!droid_names.contains(&"/agy-only"));
    assert!(droid_names.contains(&"/handoff"), "S-21 unlocks /handoff in Group 1 builtins");
    assert!(droid_names.contains(&"/goal"), "S-23 unlocks /goal in Group 1 builtins");

    for other in [HarnessKind::Claude, HarnessKind::Codex, HarnessKind::Agy] {
        let cmds = list_scoped_slash_commands(&tmp, other, &redactor);
        let names: Vec<&str> = cmds.iter().map(|c| c.name.as_str()).collect();
        assert!(
            !names.contains(&"/droid-fast-fix") && !names.contains(&"/factory-audit"),
            "Droid commands leaked into {other:?}: {names:?}"
        );
    }

    let _ = std::fs::remove_dir_all(&tmp);
}
