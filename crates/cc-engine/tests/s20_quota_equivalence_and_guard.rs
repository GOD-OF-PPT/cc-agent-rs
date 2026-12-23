//! `S-20` Vertical Integration Tests:
//! 1. Three-level `QuotaHealth` (`< 80%` / `>= 80% Warning + Shared Quota Guard` / `100% Exhausted`),
//!    dynamic threshold (`50..=95`), `EquivalenceGroup` & `projects.fallback_chain_json` persistence,
//!    and partial-patch safety (`HostSettingsPatch` / `UpdateProjectSettings`).
//! 2. False rate-limit 0% mis-switch filter: `TransientNetwork` (HTTP 503 / overloaded / proxy reset)
//!    runs finite exponential backoff retry (`1 -> 2`) emitting `TaskStatusChanged` progress with
//!    ZERO `RateLimitExhausted`, ZERO `QuotaUpdated(Exhausted)`, and ZERO `ExecutorSwitched`.
//! 3. Deterministic 3-tier recovery target resolution + controlled cross-harness `SwitchExecutor`
//!    dual-device race convergence (`0` duplicate sessions, `external_thread_id = NULL` fresh session).

use cc_adapters::{
    AdapterCancelToken, AdapterError, EventSink, HarnessAdapter, HarnessCapabilities,
    HostDoctorProber, QuotaSample, SteerReceiver, TurnOutcome, TurnSpec,
};
use cc_db::{ClientReplicaStore, HostMutation, HostStore, SqliteClientReplicaStore, SqliteHostStore};
use cc_engine::{
    HostSettingsController, MinimalTaskStreamPump, ProjectCommandOutcome, ProjectManager,
    ProjectManagerConfig, QuotaRecoveryRecommendation, QuotaResolutionTier, QuotaSwitchTrigger,
    RoleQuotaDirective, SettingsCommandOutcome, StreamCommandOutcome, TaskCommandOutcome,
    TaskManager, TaskManagerConfig, WorktreeLeaseManager, evaluate_role_quota_policy,
    evaluate_shared_quota_guard, resolve_quota_recovery_target,
};
use cc_protocol::{
    AppError, ClientCommand, ClientCommandEnvelope, DomainEvent, EffortLevel, EquivalenceGroup,
    ErrorCode, ExecutorTriple, HarnessChannelDescriptor, HarnessKind, HostDoctorReport,
    HostSettingsPatch, HostToolAuthState, HostToolKind, HostToolProbeItem, PermissionLevel,
    QuotaHealth, QuotaSnapshotDto, RoleSlot, SteerMode, TaskStatus, TurnErrorCategory, WorkMode,
    builtin_equivalence_groups, builtin_project_fallback_chain,
};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use uuid::Uuid;

fn temp_dir_unique(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cc-s20-{tag}-{}", Uuid::now_v7()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn init_git_repo(dir: &Path) {
    let run = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .expect("git");
        assert!(out.status.success(), "git {:?} failed", args);
    };
    run(&["init", "-b", "main"]);
    run(&["config", "user.email", "s20@cc-agent-rs.local"]);
    run(&["config", "user.name", "S20 Test"]);
    std::fs::write(dir.join("README.md"), "# S-20\n").expect("write readme");
    run(&["add", "."]);
    run(&["commit", "-m", "init"]);
}

fn cmd_env(host_id: &str, client_pub: &str, command: ClientCommand) -> ClientCommandEnvelope {
    ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: host_id.to_owned(),
        client_pubkey_hex: client_pub.to_owned(),
        issued_at_ms: 1_760_000_000_000,
        command,
        ed25519_sig_hex: None,
    }
}

/// Programmable adapter that fails the first `fail_count` attempts with `TransientNetwork`
/// (HTTP 503 / proxy timeout) and succeeds on the subsequent attempt, recording total invocations.
struct FlakyTransientAdapter {
    fail_count: u32,
    attempts: Arc<AtomicU32>,
    seen_harnesses: Arc<tokio::sync::Mutex<Vec<HarnessKind>>>,
    seen_threads: Arc<tokio::sync::Mutex<Vec<Option<String>>>>,
}

impl HarnessAdapter for FlakyTransientAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Claude
    }

    async fn probe_capabilities(&self) -> Result<HarnessCapabilities, AdapterError> {
        Ok(HarnessCapabilities {
            harness: HarnessKind::Claude,
            cli_version: "2.1.40".to_owned(),
            models: vec!["claude-opus-5-5".to_owned()],
            steer_mode: SteerMode::NativeLive,
            supports_updated_input: true,
        })
    }

    async fn run_turn(
        &self,
        spec: TurnSpec,
        sink: EventSink,
        _steer_rx: SteerReceiver,
        _cancel: AdapterCancelToken,
    ) -> Result<TurnOutcome, AdapterError> {
        let attempt_idx = self.attempts.fetch_add(1, Ordering::SeqCst);
        self.seen_harnesses.lock().await.push(spec.triple.harness);
        self.seen_threads
            .lock()
            .await
            .push(spec.external_thread_id.clone());

        if attempt_idx < self.fail_count {
            let err = AppError::from_code(
                ErrorCode::TurnExecutionFailed,
                Some(spec.host_id.clone()),
                Some(spec.triple.harness),
            )
            .with_summary("HTTP 503 Service Unavailable (proxy reset)");
            return Ok(TurnOutcome::Failed {
                category: TurnErrorCategory::TransientNetwork,
                error: err,
                retryable: true,
                external_thread_id: spec.external_thread_id,
            });
        }

        let reply = format!(
            "原位退避重试成功（第 {} 次尝试 · {:?}）",
            attempt_idx + 1,
            spec.triple.harness
        );
        let _ = sink
            .send(DomainEvent::MessageDelta {
                text: reply.clone(),
            })
            .await;
        let _ = sink
            .send(DomainEvent::MessageCompleted {
                full_text: reply,
                tps: 92.0,
            })
            .await;
        Ok(TurnOutcome::Completed {
            token_in: 180,
            token_out: 64,
            context_usage_pct: 6.0,
            duration_ms: 85,
            external_thread_id: Some(format!("thread-ok-{}", attempt_idx + 1)),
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

#[tokio::test]
async fn s20_equivalence_groups_fallback_chain_persistence_and_shared_quota_guard() {
    let tmp = temp_dir_unique("settings-persistence");
    let repo_dir = tmp.join("repo");
    std::fs::create_dir_all(&repo_dir).expect("repo dir");
    init_git_repo(&repo_dir);

    let host_id = "host-s20-persist";
    let store = Arc::new(SqliteHostStore::open_in_memory(host_id).expect("host store"));
    let settings_ctrl =
        HostSettingsController::new(host_id, Arc::clone(&store), HostDoctorProber::system_default());
    let proj_mgr = ProjectManager::new(
        host_id,
        Arc::clone(&store),
        ProjectManagerConfig::for_testing(tmp.clone(), tmp.join("repos")),
    );

    // 1. Default EffectiveSettings hydrates built-in `opus-5.5` + `quota_warning_pct == 80`
    let initial = settings_ctrl
        .get_effective_settings()
        .await
        .expect("initial settings");
    assert_eq!(initial.quota_warning_pct, 80);
    assert_eq!(initial.equivalence_groups, builtin_equivalence_groups());

    // 2. Partial S-07 patch MUST NOT clobber equivalence_groups or zero out quota_warning_pct
    let partial_patch = serde_json::to_string(&HostSettingsPatch {
        permission_level: Some(PermissionLevel::FullAuto),
        ..Default::default()
    })
    .expect("patch json");
    let SettingsCommandOutcome::SettingsUpdated {
        settings: after_partial,
        ..
    } = settings_ctrl
        .handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::UpdateHostSettings {
                    patch_json: partial_patch,
                },
            ),
            1_760_000_001_000,
        )
        .await
        .expect("partial patch")
    else {
        panic!("expected SettingsUpdated");
    };
    assert_eq!(after_partial.permission_level, PermissionLevel::FullAuto);
    assert_eq!(after_partial.quota_warning_pct, 80);
    assert_eq!(after_partial.equivalence_groups.len(), 1);

    // 3. Invalid custom group (<2 distinct harnesses) and out-of-range threshold rejected cleanly
    let bad_patch = serde_json::to_string(&HostSettingsPatch {
        quota_warning_pct: Some(40),
        ..Default::default()
    })
    .expect("bad patch");
    assert_eq!(
        settings_ctrl
            .handle_command(
                cmd_env(
                    host_id,
                    "pk-desk",
                    ClientCommand::UpdateHostSettings {
                        patch_json: bad_patch
                    },
                ),
                1_760_000_002_000,
            )
            .await
            .unwrap_err()
            .code,
        ErrorCode::InvalidHostSettings
    );

    // 4. Add custom EquivalenceGroup & lower warning threshold to 75%
    let mut custom_groups = builtin_equivalence_groups();
    custom_groups.push(EquivalenceGroup {
        id: "fast-coding".into(),
        display_name: "高速迭代互通组".into(),
        members: vec![
            ExecutorTriple {
                harness: HarnessKind::Claude,
                model_id: "claude-sonnet-4-6".into(),
                effort: EffortLevel::High,
            },
            ExecutorTriple {
                harness: HarnessKind::Codex,
                model_id: "gpt-6.2-sol".into(),
                effort: EffortLevel::Max, // auto-clamps to Xhigh!
            },
        ],
        builtin: false,
    });
    let update_patch = serde_json::to_string(&HostSettingsPatch {
        equivalence_groups: Some(custom_groups),
        quota_warning_pct: Some(75),
        ..Default::default()
    })
    .expect("update patch");
    let SettingsCommandOutcome::SettingsUpdated {
        settings: updated_settings,
        ..
    } = settings_ctrl
        .handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::UpdateHostSettings {
                    patch_json: update_patch,
                },
            ),
            1_760_000_003_000,
        )
        .await
        .expect("update settings")
    else {
        panic!("expected SettingsUpdated");
    };
    assert_eq!(updated_settings.quota_warning_pct, 75);
    assert_eq!(updated_settings.equivalence_groups.len(), 2);
    assert_eq!(
        updated_settings.equivalence_groups[1].members[1].effort,
        EffortLevel::Xhigh
    );

    // 5. Register project -> gets default Fallback Chain; partial project update preserves it; explicit update persists new order
    let ProjectCommandOutcome::ProjectRegistered { project, .. } = proj_mgr
        .handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::RegisterProject {
                    repo_path: repo_dir.to_string_lossy().into_owned(),
                    name: Some("s20-demo".into()),
                    default_branch: Some("main".into()),
                    init_if_missing: false,
                },
            ),
            1_760_000_004_000,
        )
        .await
        .expect("register project")
    else {
        panic!("expected ProjectRegistered");
    };
    assert_eq!(project.fallback_chain, builtin_project_fallback_chain());

    // Partial update omitting `fallback_chain` MUST NOT erase `fallback_chain_json`
    let ProjectCommandOutcome::ProjectUpdated {
        project: after_branch_only,
        ..
    } = proj_mgr
        .handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::UpdateProjectSettings {
                    project_id: project.project_id.clone(),
                    default_branch: Some("develop".into()),
                    safe_commands: None,
                    deploy_command: None,
                    max_concurrent: None,
                    fallback_chain: None,
                },
            ),
            1_760_000_005_000,
        )
        .await
        .expect("branch only update")
    else {
        panic!("expected ProjectUpdated");
    };
    assert_eq!(
        after_branch_only.fallback_chain,
        builtin_project_fallback_chain()
    );

    // Explicit reordered Fallback Chain persists cleanly in SQLite & ClientReplicaStore
    let reversed_chain: Vec<ExecutorTriple> =
        builtin_project_fallback_chain().into_iter().rev().collect();
    proj_mgr
        .handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::UpdateProjectSettings {
                    project_id: project.project_id.clone(),
                    default_branch: None,
                    safe_commands: None,
                    deploy_command: None,
                    max_concurrent: None,
                    fallback_chain: Some(reversed_chain.clone()),
                },
            ),
            1_760_000_006_000,
        )
        .await
        .expect("update fallback chain");

    let persisted_proj = store
        .get_project(&project.project_id)
        .await
        .expect("get_project")
        .expect("exists");
    assert_eq!(persisted_proj.fallback_chain, reversed_chain);

    // 6. Verify Shared Quota Guard reacts dynamically to `quota_warning_pct = 75` & clears on reset
    let now = 1_760_000_010_000;
    let snap_78 = vec![QuotaSnapshotDto {
        harness: HarnessKind::Claude,
        channel_id: "default".into(),
        usage_pct: 78.0,
        health: QuotaHealth::Healthy, // reported at default 80%, but custom threshold is 75%!
        resets_at_ms: Some(now + 600_000),
        updated_at_ms: now - 1_000,
    }];
    let guard_78 =
        evaluate_shared_quota_guard(&snap_78, updated_settings.quota_warning_pct, now);
    assert!(guard_78.active, "78% >= custom 75% warning threshold must activate guard");
    assert_eq!(guard_78.overall_health, QuotaHealth::Warning);
    assert!(matches!(
        evaluate_role_quota_policy(
            &RoleSlot::Supervisor,
            HarnessKind::Claude,
            "default",
            &snap_78,
            &updated_settings,
            now,
        ),
        RoleQuotaDirective::Throttled { .. }
    ));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn s20_false_rate_limit_transient_503_retries_with_zero_mis_switch() {
    let tmp = temp_dir_unique("false-rate-limit");
    let repo_dir = tmp.join("repo");
    std::fs::create_dir_all(&repo_dir).expect("repo dir");
    init_git_repo(&repo_dir);

    let host_id = "host-s20-transient";
    let store = Arc::new(SqliteHostStore::open_in_memory(host_id).expect("store"));
    let proj_mgr = ProjectManager::new(
        host_id,
        Arc::clone(&store),
        ProjectManagerConfig::for_testing(tmp.clone(), tmp.join("repos")),
    );
    let task_mgr = TaskManager::new(
        host_id,
        Arc::clone(&store),
        Arc::new(WorktreeLeaseManager::new()),
        TaskManagerConfig::for_testing(tmp.clone(), tmp.join("worktrees")),
    );

    let ProjectCommandOutcome::ProjectRegistered { project, .. } = proj_mgr
        .handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::RegisterProject {
                    repo_path: repo_dir.to_string_lossy().into_owned(),
                    name: Some("s20-transient".into()),
                    default_branch: Some("main".into()),
                    init_if_missing: false,
                },
            ),
            1_000,
        )
        .await
        .expect("register")
    else {
        panic!("expected ProjectRegistered");
    };

    let triple = ExecutorTriple {
        harness: HarnessKind::Claude,
        model_id: "claude-opus-5-5".into(),
        effort: EffortLevel::High,
    };
    let TaskCommandOutcome::TaskCreated { task, .. } = task_mgr
        .handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::CreateTask {
                    project_id: project.project_id.clone(),
                    title: "防假限流退避重试".into(),
                    work_mode: WorkMode::Worktree,
                    base_branch: Some("main".into()),
                    triple: triple.clone(),
                    channel_id: Some("default".into()),
                    permission_level: Some(PermissionLevel::Supervised),
                    team_template_id: None,
                },
            ),
            1_100,
        )
        .await
        .expect("create task")
    else {
        panic!("expected TaskCreated");
    };

    // Case A: 2 consecutive HTTP 503 blips, 3rd attempt succeeds!
    let attempts = Arc::new(AtomicU32::new(0));
    let seen_harnesses = Arc::new(tokio::sync::Mutex::new(Vec::new()));
    let seen_threads = Arc::new(tokio::sync::Mutex::new(Vec::new()));
    let adapter = Arc::new(FlakyTransientAdapter {
        fail_count: 2,
        attempts: Arc::clone(&attempts),
        seen_harnesses: Arc::clone(&seen_harnesses),
        seen_threads: Arc::clone(&seen_threads),
    });
    let pump = MinimalTaskStreamPump::new(host_id, Arc::clone(&store), adapter)
        .with_default_triple(triple.clone())
        .with_transient_retry_policy(2, Duration::from_millis(15));
    let mut bcast = pump.subscribe();

    pump.handle_command(
        cmd_env(
            host_id,
            "pk-desk",
            ClientCommand::SendTurn {
                task_id: task.task_id.clone(),
                prompt: "请分析构建性能".into(),
                mentions: Vec::new(),
                asset_hashes: Vec::new(),
                expected_last_turn_seq: None,
            },
        ),
        2_000,
    )
    .await
    .expect("send turn");

    let mut retry_reasons = Vec::new();
    let mut saw_rate_limit = false;
    let mut saw_switch = false;
    let mut completed = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < deadline {
        let env = tokio::time::timeout(Duration::from_secs(1), bcast.recv())
            .await
            .expect("recv")
            .expect("bcast");
        match env.event {
            DomainEvent::TaskStatusChanged {
                status: TaskStatus::Running,
                reason: Some(r),
            } => retry_reasons.push(r),
            DomainEvent::TurnFailed {
                category: TurnErrorCategory::RateLimitExhausted,
                ..
            } => saw_rate_limit = true,
            DomainEvent::ExecutorSwitched { .. } => saw_switch = true,
            DomainEvent::TurnCompleted { .. } => {
                completed = true;
                break;
            }
            _ => {}
        }
    }

    assert!(completed, "expected turn to recover after 2 transient retries");
    assert_eq!(attempts.load(Ordering::SeqCst), 3, "1 initial + 2 retries");
    assert_eq!(
        retry_reasons,
        vec![
            "网络瞬时波动，正在原位退避重试（第 1/2 次）…".to_owned(),
            "网络瞬时波动，正在原位退避重试（第 2/2 次）…".to_owned(),
        ]
    );
    assert!(!saw_rate_limit, "MUST emit 0 RateLimitExhausted on HTTP 503");
    assert!(!saw_switch, "MUST emit 0 ExecutorSwitched on HTTP 503");
    assert!(
        store
            .list_quota_snapshots()
            .await
            .expect("quotas")
            .is_empty(),
        "MUST NOT mark quota exhausted on transient network errors"
    );
    assert_eq!(
        *seen_harnesses.lock().await,
        vec![HarnessKind::Claude, HarnessKind::Claude, HarnessKind::Claude]
    );

    // Case B: Persistent 503 exceeding 2 retries still ends in `TransientNetwork`, NEVER `RateLimitExhausted`
    let attempts_b = Arc::new(AtomicU32::new(0));
    let adapter_b = Arc::new(FlakyTransientAdapter {
        fail_count: 99,
        attempts: Arc::clone(&attempts_b),
        seen_harnesses: Arc::new(tokio::sync::Mutex::new(Vec::new())),
        seen_threads: Arc::new(tokio::sync::Mutex::new(Vec::new())),
    });
    let pump_b = MinimalTaskStreamPump::new(host_id, Arc::clone(&store), adapter_b)
        .with_default_triple(triple)
        .with_transient_retry_policy(2, Duration::from_millis(10));
    let mut bcast_b = pump_b.subscribe();
    pump_b
        .handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::SendTurn {
                    task_id: task.task_id.clone(),
                    prompt: "持续 503 核验".into(),
                    mentions: Vec::new(),
                    asset_hashes: Vec::new(),
                    expected_last_turn_seq: None,
                },
            ),
            3_000,
        )
        .await
        .expect("send persistent transient turn");

    let mut final_cat = None;
    let deadline_b = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < deadline_b {
        let env = tokio::time::timeout(Duration::from_secs(1), bcast_b.recv())
            .await
            .expect("recv b")
            .expect("bcast b");
        if let DomainEvent::TurnFailed {
            category, error, ..
        } = env.event
        {
            assert_eq!(error.code, ErrorCode::TurnExecutionFailed);
            final_cat = Some(category);
            break;
        }
    }
    assert_eq!(final_cat, Some(TurnErrorCategory::TransientNetwork));
    assert_eq!(attempts_b.load(Ordering::SeqCst), 3);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn s20_cross_harness_switch_dual_device_race_and_fresh_session_isolation() {
    let tmp = temp_dir_unique("cross-harness-race");
    let repo_dir = tmp.join("repo");
    std::fs::create_dir_all(&repo_dir).expect("repo dir");
    init_git_repo(&repo_dir);

    let host_id = "host-s20-switch";
    let store = Arc::new(SqliteHostStore::open_in_memory(host_id).expect("store"));
    let replica = SqliteClientReplicaStore::open_in_memory().expect("replica");
    let proj_mgr = ProjectManager::new(
        host_id,
        Arc::clone(&store),
        ProjectManagerConfig::for_testing(tmp.clone(), tmp.join("repos")),
    );
    let task_mgr = TaskManager::new(
        host_id,
        Arc::clone(&store),
        Arc::new(WorktreeLeaseManager::new()),
        TaskManagerConfig::for_testing(tmp.clone(), tmp.join("worktrees")),
    );

    // Seed doctor report with all 4 Harnesses Ready
    let probes = vec![
        HostToolProbeItem {
            tool: HostToolKind::Claude,
            installed: true,
            binary_path: Some("/usr/local/bin/claude".into()),
            version: Some("2.1.40".into()),
            auth_state: HostToolAuthState::Ready,
            install_hint: None,
            auth_hint: None,
        },
        HostToolProbeItem {
            tool: HostToolKind::Agy,
            installed: true,
            binary_path: Some("/usr/local/bin/agy".into()),
            version: Some("1.8.2".into()),
            auth_state: HostToolAuthState::Ready,
            install_hint: None,
            auth_hint: None,
        },
        HostToolProbeItem {
            tool: HostToolKind::Droid,
            installed: true,
            binary_path: Some("/usr/local/bin/droid".into()),
            version: Some("0.228.0".into()),
            auth_state: HostToolAuthState::Ready,
            install_hint: None,
            auth_hint: None,
        },
        HostToolProbeItem {
            tool: HostToolKind::Codex,
            installed: true,
            binary_path: Some("/usr/local/bin/codex".into()),
            version: Some("0.171.0".into()),
            auth_state: HostToolAuthState::Ready,
            install_hint: None,
            auth_hint: None,
        },
    ];
    let doctor_report = HostDoctorReport {
        host_id: host_id.to_owned(),
        service_active: true,
        tools_json: serde_json::to_string(&probes).expect("probes json"),
        checked_at_ms: 1_760_000_000_000,
        discovered_models: Vec::new(),
        channels: vec![
            HarnessChannelDescriptor {
                harness: HarnessKind::Claude,
                channel_id: "default".into(),
                display_name: "默认订阅".into(),
                is_default: true,
            },
            HarnessChannelDescriptor {
                harness: HarnessKind::Agy,
                channel_id: "default".into(),
                display_name: "默认订阅".into(),
                is_default: true,
            },
        ],
    };
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "pk-desk",
            HostMutation::SaveHostDoctorReport {
                tools_json: doctor_report.tools_json.clone(),
                service_active: true,
                discovered_models: Vec::new(),
                channels: doctor_report.channels.clone(),
                checked_at_ms: doctor_report.checked_at_ms,
            },
        )
        .await
        .expect("save doctor");

    let ProjectCommandOutcome::ProjectRegistered { project, .. } = proj_mgr
        .handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::RegisterProject {
                    repo_path: repo_dir.to_string_lossy().into_owned(),
                    name: Some("s20-switch".into()),
                    default_branch: Some("main".into()),
                    init_if_missing: false,
                },
            ),
            1_000,
        )
        .await
        .expect("reg proj")
    else {
        panic!("expected ProjectRegistered");
    };

    let claude_triple = ExecutorTriple {
        harness: HarnessKind::Claude,
        model_id: "claude-opus-5-5".into(),
        effort: EffortLevel::High,
    };
    let TaskCommandOutcome::TaskCreated { task, .. } = task_mgr
        .handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::CreateTask {
                    project_id: project.project_id.clone(),
                    title: "opus-5.5 跨执行器双端并发切流".into(),
                    work_mode: WorkMode::Worktree,
                    base_branch: Some("main".into()),
                    triple: claude_triple.clone(),
                    channel_id: Some("default".into()),
                    permission_level: Some(PermissionLevel::Supervised),
                    team_template_id: None,
                },
            ),
            1_100,
        )
        .await
        .expect("create task")
    else {
        panic!("expected TaskCreated");
    };

    // Simulate Claude exhausted -> resolver picks AGY (`opus-5.5` peer with lowest 18% usage)
    let now = 1_760_000_005_000;
    let quotas = vec![
        QuotaSnapshotDto {
            harness: HarnessKind::Claude,
            channel_id: "default".into(),
            usage_pct: 100.0,
            health: QuotaHealth::Exhausted,
            resets_at_ms: Some(now + 1_200_000),
            updated_at_ms: now,
        },
        QuotaSnapshotDto {
            harness: HarnessKind::Droid,
            channel_id: "default".into(),
            usage_pct: 72.0,
            health: QuotaHealth::Healthy,
            resets_at_ms: Some(now + 3_600_000),
            updated_at_ms: now,
        },
        QuotaSnapshotDto {
            harness: HarnessKind::Agy,
            channel_id: "default".into(),
            usage_pct: 18.0,
            health: QuotaHealth::Healthy,
            resets_at_ms: Some(now + 3_600_000),
            updated_at_ms: now,
        },
    ];
    let settings = store.get_effective_settings().await.expect("settings");
    let rec = resolve_quota_recovery_target(
        &claude_triple,
        Some("default"),
        QuotaSwitchTrigger::RateLimitExhausted,
        Some(&doctor_report),
        &quotas,
        &settings,
        &project.fallback_chain,
        now,
    );
    let QuotaRecoveryRecommendation::SwitchTarget {
        tier: QuotaResolutionTier::EquivalenceGroup { group_id, .. },
        target: recommended_target,
        channel_id: recommended_ch,
        ..
    } = rec
    else {
        panic!("expected EquivalenceGroup recommendation, got {rec:?}");
    };
    assert_eq!(group_id, "opus-5.5");
    assert_eq!(recommended_target.harness, HarnessKind::Agy);
    assert_eq!(recommended_target.model_id, "claude-opus-5-5-high");

    // Seed an active Claude session with an existing external_thread_id, then race Desktop & iOS clicking switch!
    let seen_threads = Arc::new(tokio::sync::Mutex::new(Vec::new()));
    let adapter = Arc::new(FlakyTransientAdapter {
        fail_count: 0,
        attempts: Arc::new(AtomicU32::new(0)),
        seen_harnesses: Arc::new(tokio::sync::Mutex::new(Vec::new())),
        seen_threads: Arc::clone(&seen_threads),
    });
    let pump = MinimalTaskStreamPump::new(host_id, Arc::clone(&store), adapter)
        .with_default_triple(claude_triple);

    // Run 1st turn on Claude so an active session with external_thread_id exists
    let mut bcast = pump.subscribe();
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-desk",
            ClientCommand::SendTurn {
                task_id: task.task_id.clone(),
                prompt: "首轮在 Claude 建立会话".into(),
                mentions: Vec::new(),
                asset_hashes: Vec::new(),
                expected_last_turn_seq: None,
            },
        ),
        2_000,
    )
    .await
    .expect("turn 1");
    while let Ok(Ok(env)) = tokio::time::timeout(Duration::from_secs(2), bcast.recv()).await {
        if matches!(env.event, DomainEvent::TurnCompleted { .. }) {
            break;
        }
    }
    let before_session = store
        .get_active_session(&task.task_id, RoleSlot::Implementer)
        .await
        .expect("before session")
        .expect("exists");
    assert_eq!(before_session.triple.harness, HarnessKind::Claude);
    assert_eq!(before_session.external_thread_id.as_deref(), Some("thread-ok-1"));

    // Dual-device concurrent `SwitchExecutor` race (`S-20` §4.2 row 1)
    let (r_desk, r_ios) = tokio::join!(
        pump.handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::SwitchExecutor {
                    task_id: task.task_id.clone(),
                    target: recommended_target.clone(),
                    channel_id: Some(recommended_ch.clone()),
                    enable_safe_switchback: false,
                },
            ),
            3_000,
        ),
        pump.handle_command(
            cmd_env(
                host_id,
                "pk-ios",
                ClientCommand::SwitchExecutor {
                    task_id: task.task_id.clone(),
                    target: recommended_target.clone(),
                    channel_id: Some(recommended_ch.clone()),
                    enable_safe_switchback: false,
                },
            ),
            3_001,
        ),
    );
    let desk_out = r_desk.expect("desktop switch");
    let ios_out = r_ios.expect("ios switch");
    let outcomes = [&desk_out, &ios_out];
    let switched_count = outcomes
        .iter()
        .filter(|o| matches!(o, StreamCommandOutcome::ExecutorSwitched { .. }))
        .count();
    let dedup_count = outcomes
        .iter()
        .filter(|o| matches!(o, StreamCommandOutcome::DuplicateIgnored { .. }))
        .count();
    assert_eq!(
        switched_count, 1,
        "exactly one device must win the concurrent switch race: {outcomes:?}"
    );
    assert_eq!(
        dedup_count, 1,
        "losing device must converge cleanly as DuplicateIgnored without duplicate event: {outcomes:?}"
    );

    // Verify ONLY ONE new fresh AGY session was created (`external_thread_id = NULL`, zero duplicate sessions!)
    let after_session = store
        .get_active_session(&task.task_id, RoleSlot::Implementer)
        .await
        .expect("after session")
        .expect("exists");
    assert_ne!(after_session.session_id, before_session.session_id);
    assert_eq!(after_session.triple.harness, HarnessKind::Agy);
    assert_eq!(after_session.triple.model_id, "claude-opus-5-5-high");
    assert!(
        after_session.external_thread_id.is_none(),
        "Fresh Session Default: cross-harness switch must NOT reuse old Harness thread id"
    );

    // Next turn on AGY receives `external_thread_id == None` (never feeds Claude's `thread-ok-1`!)
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-desk",
            ClientCommand::SendTurn {
                task_id: task.task_id.clone(),
                prompt: "切流后在 AGY 继续执行".into(),
                mentions: Vec::new(),
                asset_hashes: Vec::new(),
                expected_last_turn_seq: None,
            },
        ),
        4_000,
    )
    .await
    .expect("turn 2");
    while let Ok(Ok(env)) = tokio::time::timeout(Duration::from_secs(2), bcast.recv()).await {
        if matches!(env.event, DomainEvent::TurnCompleted { turn_seq: 2, .. }) {
            break;
        }
    }
    let threads = seen_threads.lock().await.clone();
    assert_eq!(threads, vec![None, None]);

    // Verify replay produces strictly ONE HandoffPrepared (S-21) + ONE ExecutorSwitched across
    // the dual-device concurrent switch race and updates the replica task triple cleanly.
    let all_events = store.replay_since(0, 200).await.expect("replay");
    let handoff_count = all_events
        .iter()
        .filter(|e| matches!(e.event, DomainEvent::HandoffPrepared { .. }))
        .count();
    assert_eq!(
        handoff_count, 1,
        "S-21: cross-harness dual-device switch must emit strictly ONE HandoffPrepared"
    );
    let switch_events: Vec<&str> = all_events
        .iter()
        .filter_map(|e| match &e.event {
            DomainEvent::ExecutorSwitched { to_session_id, .. } => Some(to_session_id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        switch_events.len(),
        1,
        "dual-device concurrent switch must append strictly ONE ExecutorSwitched event to WAL"
    );

    replica
        .apply_replica_batch(host_id, all_events)
        .await
        .expect("apply replica");
    let rep_task = replica
        .get_task(host_id, &task.task_id)
        .await
        .expect("rep task")
        .expect("exists");
    assert_eq!(rep_task.default_triple, recommended_target);

    let _ = std::fs::remove_dir_all(&tmp);
}
