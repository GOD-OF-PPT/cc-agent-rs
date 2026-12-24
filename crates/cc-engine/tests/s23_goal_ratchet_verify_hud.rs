//! Vertical TDD integration suite for `S-23`:
//! Goal Mode 2.0 Autonomous Loop Engine (`UC-12` / `GAS-01`), Monotonic Acceptance Ratchet,
//! Host-independent Verify Gate (`CommandSafetyGuard` + `ProcessTreeGuard` + `SecretRedactor`),
//! Safe-Point 75% Auto-`/handoff` Context Rotation, 3-Turn Stall & `max_iterations` Circuit Breakers,
//! All 6 Control Primitives, Offline Terminal Guard & `SqliteClientReplicaStore` Hydration Parity.

use cc_adapters::{
    ConstitutionalSafetyGuard, MockScenarioId, MockTurnGate, ScriptedMockHarness,
    encode_powershell_utf16le_base64,
};
use cc_crypto::SecretRedactor;
use cc_db::{ClientReplicaStore, HostStore, SqliteClientReplicaStore, SqliteHostStore};
use cc_engine::{
    CausalityVerdict, CausalityWorldSnapshot, MinimalTaskStreamPump, ProjectCommandOutcome,
    ProjectManager, ProjectManagerConfig, StreamCommandOutcome, TaskCommandOutcome, TaskManager,
    TaskManagerConfig, WorktreeLeaseManager, evaluate_stale_causality, list_scoped_slash_commands,
    run_host_verify_gate,
};
use cc_protocol::{
    ClientCommand, ClientCommandEnvelope, DomainEvent, EffortLevel, ErrorCode, EventEnvelope,
    ExecutorTriple, GoalAcceptanceCriterion, GoalContractDto, GoalControlAction, GoalRunStatus,
    HarnessKind, OfflineSkipReason, PermissionLevel, TaskDetail, TaskStatus, WorkMode,
    default_goal_completion_promise,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

fn unique_temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cc_s23_{label}_{}", Uuid::now_v7()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn init_temp_git_repo(dir: &Path) {
    let run = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .expect("git command");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run(&["init", "-b", "main"]);
    run(&["config", "user.email", "s23@local.test"]);
    run(&["config", "user.name", "S23 Test"]);
    std::fs::write(dir.join("README.md"), "# S-23 Goal Repo\n").expect("readme");
    run(&["add", "."]);
    run(&["commit", "-m", "init"]);
}

fn cmd_env(host_id: &str, client: &str, command: ClientCommand) -> ClientCommandEnvelope {
    ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: host_id.to_owned(),
        client_pubkey_hex: client.to_owned(),
        issued_at_ms: 1_760_000_000_000,
        command,
        ed25519_sig_hex: None,
    }
}

async fn seed_project_and_task(
    store: &Arc<SqliteHostStore>,
    host_id: &str,
    tmp: &Path,
    repo_dir: &Path,
    triple: ExecutorTriple,
) -> (TaskDetail, PathBuf) {
    let proj_mgr = ProjectManager::new(
        host_id,
        Arc::clone(store),
        ProjectManagerConfig::for_testing(tmp.to_path_buf(), tmp.join("repos")),
    );
    let task_mgr = TaskManager::new(
        host_id,
        Arc::clone(store),
        Arc::new(WorktreeLeaseManager::new()),
        TaskManagerConfig::for_testing(tmp.to_path_buf(), tmp.join("worktrees")),
    );

    let ProjectCommandOutcome::ProjectRegistered { project, .. } = proj_mgr
        .handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::RegisterProject {
                    repo_path: repo_dir.to_string_lossy().into_owned(),
                    name: Some("s23-goal-repo".to_owned()),
                    default_branch: Some("main".to_owned()),
                    init_if_missing: false,
                },
            ),
            1_000,
        )
        .await
        .expect("register project")
    else {
        panic!("expected ProjectRegistered");
    };

    let TaskCommandOutcome::TaskCreated { task, .. } = task_mgr
        .handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::CreateTask {
                    project_id: project.project_id,
                    title: "GAS-01 Offline Goal 2.0 Task".to_owned(),
                    triple,
                    channel_id: Some("default".to_owned()),
                    permission_level: Some(PermissionLevel::Supervised),
                    work_mode: WorkMode::Worktree,
                    base_branch: Some("main".to_owned()),
                    team_template_id: None,
                },
            ),
            2_000,
        )
        .await
        .expect("create task")
    else {
        panic!("expected TaskCreated");
    };

    let wt = PathBuf::from(task.worktree_path.as_deref().expect("worktree_path"));
    (*task, wt)
}

async fn wait_for_task_condition<F>(
    store: &SqliteHostStore,
    task_id: &str,
    timeout: Duration,
    mut pred: F,
) -> TaskDetail
where
    F: FnMut(&TaskDetail) -> bool,
{
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if let Some(task) = store.get_task(task_id).await.expect("get_task")
            && pred(&task)
        {
            return task;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for task {task_id} condition"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[cfg(unix)]
#[tokio::test]
async fn gas01_offline_goal_loop_ratchet_verify_gate_and_75pct_auto_handoff_rotation() {
    let tmp = unique_temp_dir("gas01");
    let repo_dir = tmp.join("repo");
    std::fs::create_dir_all(&repo_dir).expect("repo");
    init_temp_git_repo(&repo_dir);

    let host_id = "host-local-gas01";
    let triple = ExecutorTriple {
        harness: HarnessKind::Claude,
        model_id: "claude-opus-4-6".to_owned(),
        effort: EffortLevel::High,
    };
    let store =
        Arc::new(SqliteHostStore::open_file(tmp.join("host.db"), host_id).expect("open store"));
    let (task, wt) = seed_project_and_task(&store, host_id, &tmp, &repo_dir, triple.clone()).await;

    // 1. `/goal` is unlocked in Group 1 builtins across harnesses
    let slash_cmds = list_scoped_slash_commands(&wt, HarnessKind::Claude, &SecretRedactor::new());
    assert!(
        slash_cmds
            .iter()
            .any(|c| c.name == "/goal" && c.scope == "builtin"),
        "S-23 must expose /goal in Group 1 builtins"
    );

    let adapter = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Claude,
        MockScenarioId::Scenario23Gas01GoalRatchetAndRotation,
    ));
    let pump = MinimalTaskStreamPump::new(host_id, Arc::clone(&store), Arc::clone(&adapter))
        .with_default_triple(triple);

    let contract = GoalContractDto {
        objective: "离线零外网环境下闭环完成 3 项 AC 并经宿主机 Verify Gate 验收通过".to_owned(),
        acceptance_criteria: vec![
            GoalAcceptanceCriterion {
                id: "ac-1".to_owned(),
                title: "实现核心棘轮状态机".to_owned(),
                passes: false,
                evidence: String::new(),
                locked: false,
            },
            GoalAcceptanceCriterion {
                id: "ac-2".to_owned(),
                title: "写入受控工作区 goal.json 资产".to_owned(),
                passes: false,
                evidence: String::new(),
                locked: false,
            },
            GoalAcceptanceCriterion {
                id: "ac-3".to_owned(),
                title: "生成 verify_ready.txt 并通过独立 Verify Gate".to_owned(),
                passes: false,
                evidence: String::new(),
                locked: false,
            },
        ],
        verify_command: Some(
            "test -f verify_ready.txt && echo GAS01_VERIFY_PASS || (echo MISSING_VERIFY_READY >&2; exit 1)"
                .to_owned(),
        ),
        max_iterations: 10,
        auto_rotate_context: true,
        context_rotate_percent: 75,
        completion_promise: default_goal_completion_promise(),
    };

    let contract_json = serde_json::to_string(&contract).expect("serialize contract");
    let arm_out = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-desktop-local",
                ClientCommand::ControlGoal {
                    task_id: task.task_id.clone(),
                    action: GoalControlAction::Arm { contract_json },
                },
            ),
            10_000,
        )
        .await
        .expect("arm goal");
    assert!(matches!(
        arm_out,
        StreamCommandOutcome::GoalControlled {
            status: GoalRunStatus::ArmedRunning,
            iteration: 0,
            ..
        }
    ));

    // Wait for autonomous 3-turn GAS-01 loop (0 relay, 0 internet) to reach UnderReview + Completed!
    let final_task = wait_for_task_condition(&store, &task.task_id, Duration::from_secs(10), |t| {
        t.status == TaskStatus::UnderReview
            && t.goal_state
                .as_deref()
                .is_some_and(|g| g.status == GoalRunStatus::Completed)
    })
    .await;

    let final_goal = final_task.goal_state.as_deref().expect("goal_state");
    assert_eq!(final_goal.current_iteration, 3);
    assert_eq!(final_goal.last_verify_exit_code, Some(0));
    assert!(
        final_goal
            .last_verify_output_excerpt
            .as_deref()
            .unwrap_or_default()
            .contains("GAS01_VERIFY_PASS")
    );
    assert!(
        final_goal
            .contract
            .acceptance_criteria
            .iter()
            .all(|ac| ac.passes && ac.locked),
        "all 3 ACs must be passed and monotonically locked"
    );

    // Verify full WAL event log invariants
    let events = store.replay_since(0, 500).await.expect("replay");
    let goal_events: Vec<&EventEnvelope> = events
        .iter()
        .filter(|e| matches!(e.event, DomainEvent::GoalIterated { .. }))
        .collect();
    assert!(
        goal_events.len() >= 4,
        "expected arm + 3 settlement GoalIterated events, got {}",
        goal_events.len()
    );

    // Confirm Turn 1 locked 2/3 ACs while Verify Gate failed (exit 1)
    assert!(goal_events.iter().any(|e| matches!(
        &e.event,
        DomainEvent::GoalIterated {
            iteration: 1,
            locked_ac_count: 2,
            total_ac_count: 3,
            verify_exit_code: Some(1),
            rotated: false,
            circuit_broken: false,
            ..
        }
    )));
    // Confirm Turn 2 triggered 78% >= 75% safe-point auto-`/handoff` rotation & DID NOT trust premature completion_promise!
    assert!(goal_events.iter().any(|e| matches!(
        &e.event,
        DomainEvent::GoalIterated {
            iteration: 2,
            locked_ac_count: 2,
            total_ac_count: 3,
            verify_exit_code: Some(1),
            rotated: true,
            circuit_broken: false,
            ..
        }
    )));
    assert!(
        events
            .iter()
            .any(|e| matches!(&e.event, DomainEvent::HandoffPrepared { .. })),
        "78% context must emit HandoffPrepared artifact"
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(&e.event, DomainEvent::ExecutorSwitched { .. })),
        "78% context must open fresh session via ExecutorSwitched"
    );
    assert!(wt.join(".agents/task/handoff-1.md").exists());
    assert!(wt.join(".agents/task/handoff.md").exists());
    assert!(wt.join(".agents/task/goal.json").exists());

    // Confirm Turn 3 ran on clean rotated window (`resume=false`)
    assert!(events.iter().any(|e| matches!(
        &e.event,
        DomainEvent::MessageCompleted { full_text, .. } if full_text.contains("resume=false")
    )));

    // Confirm Turn 3 settlement passed Verify Gate (exit 0) with 3/3 locked ACs -> UnderReview
    assert!(goal_events.iter().any(|e| matches!(
        &e.event,
        DomainEvent::GoalIterated {
            iteration: 3,
            locked_ac_count: 3,
            total_ac_count: 3,
            verify_exit_code: Some(0),
            rotated: false,
            circuit_broken: false,
            ..
        }
    )));

    // Verify Desktop SqliteClientReplicaStore zero-drift hydration parity!
    let replica =
        SqliteClientReplicaStore::open_file(tmp.join("replica.db")).expect("open replica");
    replica
        .apply_replica_batch(host_id, events)
        .await
        .expect("apply events to replica");
    let replica_tasks = replica.list_tasks(host_id, None).await.expect("list replica");
    let hydrated = replica_tasks
        .into_iter()
        .find(|t| t.task_id == task.task_id)
        .expect("replica task");
    let hydrated_goal = hydrated.goal_state.as_deref().expect("replica goal_state");
    assert_eq!(hydrated_goal.status, GoalRunStatus::Completed);
    assert_eq!(hydrated_goal.current_iteration, 3);
    assert_eq!(hydrated_goal.last_verify_exit_code, Some(0));
    assert_eq!(
        hydrated_goal
            .contract
            .acceptance_criteria
            .iter()
            .filter(|a| a.locked)
            .count(),
        3
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[cfg(unix)]
#[tokio::test]
async fn ratchet_tamper_interception_client_and_agent_stall_breaker_safety_guard_and_symlink_defense()
{
    use std::os::unix::fs::symlink;

    let tmp = unique_temp_dir("ratchet_breaker");
    let repo_dir = tmp.join("repo");
    std::fs::create_dir_all(&repo_dir).expect("repo");
    init_temp_git_repo(&repo_dir);

    let host_id = "host-ratchet";
    let triple = ExecutorTriple {
        harness: HarnessKind::Codex,
        model_id: "gpt-5.4".to_owned(),
        effort: EffortLevel::High,
    };
    let store =
        Arc::new(SqliteHostStore::open_file(tmp.join("host.db"), host_id).expect("open store"));
    let (task, wt) = seed_project_and_task(&store, host_id, &tmp, &repo_dir, triple.clone()).await;

    let adapter = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Codex,
        MockScenarioId::Scenario23RatchetTamperAndStallBreaker,
    ));
    let pump = MinimalTaskStreamPump::new(host_id, Arc::clone(&store), Arc::clone(&adapter))
        .with_default_triple(triple);

    // 1. Layer-0 CommandSafetyGuard rejects obfuscated PowerShell UTF-16LE Base64 shutdown verify_command
    let b64_shutdown = encode_powershell_utf16le_base64("shutdown /s /t 0");
    let dangerous_contract = GoalContractDto {
        objective: "安全拦截验证".to_owned(),
        acceptance_criteria: vec![GoalAcceptanceCriterion {
            id: "ac-1".to_owned(),
            title: "安全护栏不得绕过".to_owned(),
            passes: false,
            evidence: String::new(),
            locked: false,
        }],
        verify_command: Some(format!("powershell -EncodedCommand {b64_shutdown}")),
        max_iterations: 5,
        auto_rotate_context: true,
        context_rotate_percent: 75,
        completion_promise: default_goal_completion_promise(),
    };
    let err = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-client",
                ClientCommand::ControlGoal {
                    task_id: task.task_id.clone(),
                    action: GoalControlAction::Arm {
                        contract_json: serde_json::to_string(&dangerous_contract).expect("json"),
                    },
                },
            ),
            5_000,
        )
        .await
        .expect_err("dangerous verify_command must be rejected");
    assert_eq!(err.code, ErrorCode::InvalidGoalContract);

    // 2. Arm safe contract & let Turn 1 lock ac-1, Turn 2 attempt tamper, Turns 2-4 stall -> CircuitBroken!
    let contract = GoalContractDto {
        objective: "验证棘轮篡改拦截与连续 3 轮空转熔断".to_owned(),
        acceptance_criteria: vec![
            GoalAcceptanceCriterion {
                id: "ac-1".to_owned(),
                title: "必须锁定且不可被篡改的原标准".to_owned(),
                passes: false,
                evidence: String::new(),
                locked: false,
            },
            GoalAcceptanceCriterion {
                id: "ac-2".to_owned(),
                title: "永不通过以触发连续空转熔断".to_owned(),
                passes: false,
                evidence: String::new(),
                locked: false,
            },
        ],
        verify_command: Some("echo STALL_FAIL >&2; exit 7".to_owned()),
        max_iterations: 10,
        auto_rotate_context: false,
        context_rotate_percent: 75,
        completion_promise: default_goal_completion_promise(),
    };
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-client",
            ClientCommand::ControlGoal {
                task_id: task.task_id.clone(),
                action: GoalControlAction::Arm {
                    contract_json: serde_json::to_string(&contract).expect("json"),
                },
            },
        ),
        10_000,
    )
    .await
    .expect("arm safe contract");

    let broken_task =
        wait_for_task_condition(&store, &task.task_id, Duration::from_secs(10), |t| {
            t.status == TaskStatus::PausedStandby
                && t.goal_state
                    .as_deref()
                    .is_some_and(|g| g.status == GoalRunStatus::CircuitBroken)
        })
        .await;

    let broken_goal = broken_task.goal_state.as_deref().expect("goal");
    assert_eq!(broken_goal.current_iteration, 4);
    assert_eq!(broken_goal.consecutive_stalled_turns, 3);
    assert_eq!(broken_goal.last_verify_exit_code, Some(7));
    assert!(
        broken_goal
            .status_reason
            .as_deref()
            .unwrap_or_default()
            .contains("连续 3 轮无有效进展")
    );
    // Authoritative AC-1 MUST still have original title & locked == true despite Turn 2 Agent tamper!
    let ac1 = &broken_goal.contract.acceptance_criteria[0];
    assert_eq!(ac1.title, "必须锁定且不可被篡改的原标准");
    assert!(ac1.passes && ac1.locked);

    // Check WAL captured both the Turn 2 ratchet violation alert and Turn 4 circuit_broken = true
    let events = store.replay_since(0, 500).await.expect("replay");
    assert!(events.iter().any(|e| matches!(
        &e.event,
        DomainEvent::GoalIterated {
            iteration: 2,
            goal_state: Some(gs),
            ..
        } if gs.status_reason.as_deref().unwrap_or_default().contains("棘轮锁已拦截")
    )));
    assert!(events.iter().any(|e| matches!(
        &e.event,
        DomainEvent::GoalIterated {
            circuit_broken: true,
            ..
        }
    )));
    assert!(events.iter().any(|e| matches!(
        &e.event,
        DomainEvent::TurnStarted { prompt, .. } if prompt.contains("GOAL_RATCHET_VIOLATION")
    )));

    // 3. Client-side `Update` attempting to delete or modify locked `ac-1` -> GOAL_RATCHET_VIOLATION!
    let mut bad_update = broken_goal.contract.clone();
    bad_update.acceptance_criteria[0].title = "客户端试图改写锁定 AC".to_owned();
    let client_ratchet_err = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-client",
                ClientCommand::ControlGoal {
                    task_id: task.task_id.clone(),
                    action: GoalControlAction::Update {
                        contract_json: serde_json::to_string(&bad_update).expect("json"),
                    },
                },
            ),
            20_000,
        )
        .await
        .expect_err("client tamper of locked AC must fail with GOAL_RATCHET_VIOLATION");
    assert_eq!(client_ratchet_err.code, ErrorCode::GoalRatchetViolation);

    // 4. Symlink escape defense on `.agents/task/goal.json` fails closed without touching outside target
    let outside_secret = tmp.join("outside_secret.txt");
    std::fs::write(&outside_secret, "DO_NOT_TOUCH").expect("write outside");
    let goal_file = wt.join(".agents/task/goal.json");
    std::fs::remove_file(&goal_file).expect("remove real goal.json");
    symlink(&outside_secret, &goal_file).expect("symlink goal.json");

    let symlink_err = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-client",
                ClientCommand::ControlGoal {
                    task_id: task.task_id.clone(),
                    action: GoalControlAction::VerifyNow,
                },
            ),
            25_000,
        )
        .await
        .expect_err("symlink goal.json must fail closed");
    assert_eq!(symlink_err.code, ErrorCode::InvalidGoalContract);
    assert_eq!(
        std::fs::read_to_string(&outside_secret).expect("outside intact"),
        "DO_NOT_TOUCH"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[cfg(unix)]
#[tokio::test]
async fn six_control_primitives_secret_redaction_offline_terminal_skip_and_process_tree_reap() {
    let tmp = unique_temp_dir("six_controls");
    let repo_dir = tmp.join("repo");
    std::fs::create_dir_all(&repo_dir).expect("repo");
    init_temp_git_repo(&repo_dir);

    let host_id = "host-controls";
    let triple = ExecutorTriple {
        harness: HarnessKind::Claude,
        model_id: "claude-sonnet-4-6".to_owned(),
        effort: EffortLevel::Medium,
    };
    let store =
        Arc::new(SqliteHostStore::open_file(tmp.join("host.db"), host_id).expect("open store"));
    let (task, wt) = seed_project_and_task(&store, host_id, &tmp, &repo_dir, triple.clone()).await;

    let gate = MockTurnGate::new();
    let adapter = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Claude,
        MockScenarioId::Scenario23SixControlsAndOfflineQueue,
    ));
    adapter.set_thinking_gate(Some(Arc::clone(&gate)));
    let pump = MinimalTaskStreamPump::new(host_id, Arc::clone(&store), Arc::clone(&adapter))
        .with_default_triple(triple.clone());

    // Construct synthetic secret at runtime inside the verify subprocess so zero raw prefix literals
    // exist in source (`CS-10`) and Verify Gate stdout genuinely emits a secret for SecretRedactor to scrub.
    let fake_token = format!("{}{}{}", "sk-", "ant-", "api03-secretvalue1234567890abcdef");
    let contract = GoalContractDto {
        objective: "六大控制原语演练".to_owned(),
        acceptance_criteria: vec![GoalAcceptanceCriterion {
            id: "ac-1".to_owned(),
            title: "支持动态增补与脱敏验收集".to_owned(),
            passes: false,
            evidence: String::new(),
            locked: false,
        }],
        verify_command: Some(
            "printf 'LEAK_CHECK %s%s%s\\n' 'sk-' 'ant-' 'api03-secretvalue1234567890abcdef'; test -f manual_ok.txt"
                .to_owned(),
        ),
        max_iterations: 4,
        auto_rotate_context: true,
        context_rotate_percent: 75,
        completion_promise: default_goal_completion_promise(),
    };

    // 1. Arm -> Turn 1 pauses at MockTurnGate
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-desk",
            ClientCommand::ControlGoal {
                task_id: task.task_id.clone(),
                action: GoalControlAction::Arm {
                    contract_json: serde_json::to_string(&contract).expect("json"),
                },
            },
        ),
        10_000,
    )
    .await
    .expect("arm");
    gate.wait_entered_thinking().await;

    // 2. Concurrent `Update` & `Pause` from mobile device while Turn 1 is actively running!
    let mut updated = contract.clone();
    updated.max_iterations = 8;
    updated.acceptance_criteria.push(GoalAcceptanceCriterion {
        id: "ac-2".to_owned(),
        title: "移动端并发追加的第二项验收标准".to_owned(),
        passes: false,
        evidence: String::new(),
        locked: false,
    });
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-ios",
            ClientCommand::ControlGoal {
                task_id: task.task_id.clone(),
                action: GoalControlAction::Update {
                    contract_json: serde_json::to_string(&updated).expect("json"),
                },
            },
        ),
        10_100,
    )
    .await
    .expect("concurrent update");

    pump.handle_command(
        cmd_env(
            host_id,
            "pk-ios",
            ClientCommand::ControlGoal {
                task_id: task.task_id.clone(),
                action: GoalControlAction::Pause,
            },
        ),
        10_200,
    )
    .await
    .expect("concurrent pause");

    // Release Turn 1; it completes safely WITHOUT spawning Turn 2 because Goal is Paused!
    gate.release();
    for _ in 0..250 {
        if !pump.is_task_running(&task.task_id).await {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!pump.is_task_running(&task.task_id).await);
    let paused_task = store
        .get_task(&task.task_id)
        .await
        .expect("get")
        .expect("task");
    let paused_goal = paused_task.goal_state.as_deref().expect("goal");
    assert_eq!(paused_goal.status, GoalRunStatus::Paused);
    assert_eq!(paused_goal.contract.max_iterations, 8);
    assert_eq!(paused_goal.contract.acceptance_criteria.len(), 2);

    // 3. `VerifyNow` runs real shell command & scrubs secret from `last_verify_output_excerpt` (`CS-10`)
    let verify_res = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::ControlGoal {
                    task_id: task.task_id.clone(),
                    action: GoalControlAction::VerifyNow,
                },
            ),
            10_500,
        )
        .await
        .expect("verify_now");
    assert!(matches!(
        verify_res,
        StreamCommandOutcome::GoalControlled { .. }
    ));
    let after_verify = store
        .get_task(&task.task_id)
        .await
        .expect("get")
        .expect("task");
    let excerpt = after_verify
        .goal_state
        .as_deref()
        .and_then(|g| g.last_verify_output_excerpt.as_deref())
        .unwrap_or_default();
    assert!(
        !excerpt.contains(&fake_token),
        "Verify Gate output excerpt MUST be scrubbed by SecretRedactor: {excerpt}"
    );

    // 4. `Resume` restarts autonomous loop & `Stop` terminates cleanly preserving history
    let gate2 = MockTurnGate::new();
    adapter.set_thinking_gate(Some(Arc::clone(&gate2)));
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-desk",
            ClientCommand::ControlGoal {
                task_id: task.task_id.clone(),
                action: GoalControlAction::Resume,
            },
        ),
        11_000,
    )
    .await
    .expect("resume");
    gate2.wait_entered_thinking().await;

    pump.handle_command(
        cmd_env(
            host_id,
            "pk-desk",
            ClientCommand::ControlGoal {
                task_id: task.task_id.clone(),
                action: GoalControlAction::Stop,
            },
        ),
        11_100,
    )
    .await
    .expect("stop");
    gate2.release();
    for _ in 0..250 {
        if !pump.is_task_running(&task.task_id).await {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!pump.is_task_running(&task.task_id).await);

    let stopped_task = store
        .get_task(&task.task_id)
        .await
        .expect("get")
        .expect("task");
    assert_eq!(
        stopped_task.goal_state.as_deref().map(|g| g.status),
        Some(GoalRunStatus::Stopped)
    );

    // 5. Offline mailbox terminal-task causality guard (`offline_guard.rs`) returns TaskTerminal + restored_draft
    let mut world = CausalityWorldSnapshot::default();
    world
        .tasks
        .insert("t-done".to_owned(), (TaskStatus::Completed, 3));
    let draft_json = serde_json::to_string(&contract).expect("draft");
    let verdict = evaluate_stale_causality(
        &ClientCommand::ControlGoal {
            task_id: "t-done".to_owned(),
            action: GoalControlAction::Arm {
                contract_json: draft_json.clone(),
            },
        },
        &world,
    );
    assert_eq!(
        verdict,
        CausalityVerdict::Stale {
            reason: OfflineSkipReason::TaskTerminal,
            restored_draft: Some(draft_json),
            task_id: Some("t-done".to_owned()),
        }
    );

    // 6. Verify Gate timeout atomically reaps grandchild process tree via `ProcessTreeGuard`
    let pid_file = wt.join("grandchild.pid");
    let cmd_str = format!(
        "sleep 60 & echo $! > {} && wait",
        pid_file.to_string_lossy()
    );
    let timeout_res = run_host_verify_gate(
        &cmd_str,
        &wt,
        &ConstitutionalSafetyGuard::new(),
        &SecretRedactor::new(),
        Duration::from_millis(250),
        Some(host_id),
    )
    .await
    .expect("verify timeout handled cleanly");
    assert!(timeout_res.timed_out);
    assert_eq!(timeout_res.exit_code, 124);
    if let Ok(pid_raw) = std::fs::read_to_string(&pid_file)
        && let Ok(pid) = pid_raw.trim().parse::<i32>()
    {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let alive = std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        assert!(
            !alive,
            "grandchild pid {pid} MUST be reaped atomically by ProcessTreeGuard"
        );
    }

    let _ = std::fs::remove_dir_all(&tmp);
}

#[cfg(unix)]
#[tokio::test]
async fn stall_breaker_fires_without_verify_command_and_resume_executes_deferred_rotation() {
    let tmp = unique_temp_dir("stall_no_cmd_and_resume_rot");
    let repo_dir = tmp.join("repo");
    std::fs::create_dir_all(&repo_dir).expect("repo");
    init_temp_git_repo(&repo_dir);

    let host_id = "host-s23-r2";
    let triple = ExecutorTriple {
        harness: HarnessKind::Claude,
        model_id: "claude-opus-4-6".to_owned(),
        effort: EffortLevel::High,
    };
    let store =
        Arc::new(SqliteHostStore::open_file(tmp.join("host.db"), host_id).expect("open store"));
    let (task, _wt) = seed_project_and_task(&store, host_id, &tmp, &repo_dir, triple.clone()).await;

    // 1. Verify 3-turn stall circuit breaker fires cleanly when `verify_command: None` and ACs stay incomplete
    let adapter = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Claude,
        MockScenarioId::Scenario23SixControlsAndOfflineQueue,
    ));
    let pump = MinimalTaskStreamPump::new(host_id, Arc::clone(&store), Arc::clone(&adapter))
        .with_default_triple(triple.clone());

    let no_cmd_contract = GoalContractDto {
        objective: "验证无外部 verify_command 时连续 3 轮无进展也能正常熔断".to_owned(),
        acceptance_criteria: vec![GoalAcceptanceCriterion {
            id: "ac-1".to_owned(),
            title: "未完成的验收项".to_owned(),
            passes: false,
            evidence: String::new(),
            locked: false,
        }],
        verify_command: None,
        max_iterations: 10,
        auto_rotate_context: false,
        context_rotate_percent: 75,
        completion_promise: default_goal_completion_promise(),
    };
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-desk",
            ClientCommand::ControlGoal {
                task_id: task.task_id.clone(),
                action: GoalControlAction::Arm {
                    contract_json: serde_json::to_string(&no_cmd_contract).expect("json"),
                },
            },
        ),
        1_000,
    )
    .await
    .expect("arm no_cmd");

    let stalled = wait_for_task_condition(&store, &task.task_id, Duration::from_secs(10), |t| {
        t.status == TaskStatus::PausedStandby
            && t.goal_state
                .as_deref()
                .is_some_and(|g| g.status == GoalRunStatus::CircuitBroken)
    })
    .await;
    let stalled_goal = stalled.goal_state.as_deref().expect("stalled goal");
    assert_eq!(stalled_goal.consecutive_stalled_turns, 3);
    assert_eq!(stalled_goal.current_iteration, 3);

    // 2. Verify deferred `>= 75%` safe-point rotation executes upon `Resume` after `Pause` (`S-23` §4.2 Row 2)
    let repo_dir2 = tmp.join("repo2");
    std::fs::create_dir_all(&repo_dir2).expect("repo2");
    init_temp_git_repo(&repo_dir2);
    let (task2, _wt2) = seed_project_and_task(&store, host_id, &tmp, &repo_dir2, triple.clone()).await;
    let gate = MockTurnGate::new();
    adapter.set_thinking_gate(Some(Arc::clone(&gate)));
    let mut rot_contract = no_cmd_contract.clone();
    rot_contract.auto_rotate_context = true;
    rot_contract.context_rotate_percent = 50;
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-desk",
            ClientCommand::ControlGoal {
                task_id: task2.task_id.clone(),
                action: GoalControlAction::Arm {
                    contract_json: serde_json::to_string(&rot_contract).expect("json"),
                },
            },
        ),
        20_000,
    )
    .await
    .expect("arm task2");
    gate.wait_entered_thinking().await;
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-desk",
            ClientCommand::ControlGoal {
                task_id: task2.task_id.clone(),
                action: GoalControlAction::Pause,
            },
        ),
        20_100,
    )
    .await
    .expect("pause task2");
    gate.release();
    for _ in 0..250 {
        if !pump.is_task_running(&task2.task_id).await {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // Persist a high context_usage_pct (82% >= 50%) on the paused goal & session to simulate deferred rotation
    let mut paused_goal = store
        .get_task(&task2.task_id)
        .await
        .expect("get task2")
        .expect("task2")
        .goal_state
        .expect("goal_state");
    paused_goal.context_usage_pct = 82.0;
    store
        .commit_goal_settlement(cc_db::GoalControlCommit {
            task_id: task2.task_id.clone(),
            session_id: None,
            goal_state: *paused_goal,
            next_task_status: None,
            status_change_reason: None,
            rotated: false,
            circuit_broken: false,
            updated_at_ms: 20_200,
        })
        .await
        .expect("seed high context");

    let gate2 = MockTurnGate::new();
    adapter.set_thinking_gate(Some(Arc::clone(&gate2)));
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-desk",
            ClientCommand::ControlGoal {
                task_id: task2.task_id.clone(),
                action: GoalControlAction::Resume,
            },
        ),
        20_300,
    )
    .await
    .expect("resume triggers deferred rotation");
    gate2.wait_entered_thinking().await;
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-desk",
            ClientCommand::ControlGoal {
                task_id: task2.task_id.clone(),
                action: GoalControlAction::Stop,
            },
        ),
        20_400,
    )
    .await
    .expect("stop task2");
    gate2.release();
    for _ in 0..250 {
        if !pump.is_task_running(&task2.task_id).await {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let events = store.replay_since(0, 500).await.expect("replay");
    assert!(
        events.iter().any(|e| e.task_id.as_deref() == Some(task2.task_id.as_str())
            && matches!(e.event, DomainEvent::GoalIterated { rotated: true, .. })),
        "Resume after Pause at >= rotate threshold MUST execute deferred safe-point /handoff rotation"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}
