use cc_adapters::{
    AdapterCancelToken, AdapterError, EventSink, HarnessAdapter, HarnessCapabilities, QuotaSample,
    SteerReceiver, TurnOutcome, TurnSpec,
};
use cc_db::{
    ClientReplicaStore, HostMutation, HostStore, SqliteClientReplicaStore, SqliteHostStore,
};
use cc_engine::{
    MAX_CHECKPOINT_WINDOW, MinimalTaskStreamPump, ScriptedGhPrProvider, StreamCommandOutcome,
    WorktreeLeaseManager, build_compare_pr_url, build_merge_conflict_resolution_prompt,
    create_isolated_worktree, ensure_agents_task_layout,
};
use cc_protocol::{
    ClientCommand, ClientCommandEnvelope, ContextMention, DisposalPolicy, DomainEvent,
    EffortLevel, ErrorCode, ExecutorTriple, HarnessKind, OfflineSkipReason, PermissionLevel,
    ProjectSummary, RollbackStrategy, SteerMode, TaskDetail, TaskStatus, WorkMode,
};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;
use uuid::Uuid;

static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_dir(label: &str) -> PathBuf {
    let n = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "cc_agent_s16_{label}_{}_{}",
        std::process::id(),
        n
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn run_git_sync(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {:?} failed in {:?}: {}",
        args,
        dir,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn init_temp_git_repo_with_bare_remote(base: &Path) -> (PathBuf, PathBuf) {
    let bare = base.join("origin.git");
    std::fs::create_dir_all(&bare).expect("mkdir bare");
    run_git_sync(&bare, &["init", "--bare", "-b", "main"]);

    let repo = base.join("repo");
    std::fs::create_dir_all(&repo).expect("mkdir repo");
    run_git_sync(&repo, &["init", "-b", "main"]);
    run_git_sync(&repo, &["config", "user.name", "S16 Tester"]);
    run_git_sync(&repo, &["config", "user.email", "s16@local.invalid"]);
    std::fs::create_dir_all(repo.join("src")).expect("mkdir src");
    std::fs::write(repo.join("src/a.rs"), "pub fn alpha() -> i32 { 1 }\n").expect("write a.rs");
    std::fs::write(repo.join("src/c.rs"), "pub fn charlie() -> i32 { 1 }\n").expect("write c.rs");
    std::fs::write(repo.join("src/shared.rs"), "pub const VERSION: u32 = 1;\n")
        .expect("write shared.rs");
    std::fs::write(repo.join(".gitignore"), "ignored.log\n").expect("write .gitignore");
    run_git_sync(&repo, &["add", "."]);
    run_git_sync(&repo, &["commit", "-m", "initial commit"]);
    run_git_sync(
        &repo,
        &["remote", "add", "origin", bare.to_str().expect("bare path")],
    );
    run_git_sync(&repo, &["push", "-u", "origin", "main"]);
    (repo, bare)
}

type TurnFileAction = Box<dyn Fn(&Path, u32) + Send + Sync>;

#[derive(Clone)]
struct FileMutatingAdapter {
    actions: Arc<Mutex<Vec<TurnFileAction>>>,
}

impl FileMutatingAdapter {
    fn new() -> Self {
        Self {
            actions: Arc::new(Mutex::new(Vec::new())),
        }
    }

    async fn push_action<F>(&self, f: F)
    where
        F: Fn(&Path, u32) + Send + Sync + 'static,
    {
        self.actions.lock().await.push(Box::new(f));
    }
}

impl HarnessAdapter for FileMutatingAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Claude
    }

    async fn probe_capabilities(&self) -> Result<HarnessCapabilities, AdapterError> {
        Ok(HarnessCapabilities {
            harness: HarnessKind::Claude,
            cli_version: "2.0.0-s16-test".to_owned(),
            models: vec!["claude-sonnet-4-6".to_owned()],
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
        let next_action = {
            let mut guard = self.actions.lock().await;
            if guard.is_empty() {
                None
            } else {
                Some(guard.remove(0))
            }
        };
        if let Some(action) = next_action {
            action(&spec.worktree_path, spec.turn_seq);
        }
        let _ = sink
            .send(DomainEvent::MessageCompleted {
                full_text: format!("completed turn {}", spec.turn_seq),
                tps: 40.0,
            })
            .await;
        Ok(TurnOutcome::Completed {
            token_in: 120,
            token_out: 48,
            context_usage_pct: 12.0,
            duration_ms: 15,
            external_thread_id: Some(format!("ext-thread-{}", spec.turn_seq)),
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

async fn seed_project_and_task(
    store: &Arc<SqliteHostStore>,
    repo: &Path,
    worktree: &Path,
    task_id: &str,
    branch_name: &str,
    deploy_command: Option<&str>,
) {
    let now_ms = 1_760_000_000_000;
    let project = ProjectSummary {
        project_id: "proj-s16".to_owned(),
        name: "cc-agent-rs".to_owned(),
        repo_path: repo.to_string_lossy().into_owned(),
        github_repo: Some("acme/demo".to_owned()),
        default_branch: "main".to_owned(),
        safe_commands: vec!["cargo test".to_owned()],
        deploy_command: deploy_command.map(str::to_owned),
        max_concurrent: 3,
        fallback_chain: Vec::new(),
        created_at_ms: now_ms,
    };
    if store
        .get_project(&project.project_id)
        .await
        .expect("check project")
        .is_none()
    {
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
                    fallback_chain: Vec::new(),
                    created_at_ms: now_ms,
                    event: DomainEvent::ProjectRegistered {
                        project: project.clone(),
                    },
                },
            )
            .await
            .expect("register project");
    }

    if let Some(deploy) = deploy_command {
        store
            .commit_idempotent(
                Uuid::now_v7(),
                "pk-desktop",
                HostMutation::UpdateProjectSettings {
                    project_id: project.project_id.clone(),
                    default_branch: None,
                    safe_commands: None,
                    deploy_command: Some(Some(deploy.to_owned())),
                    max_concurrent: None,
                    fallback_chain: None,
                    updated_at_ms: now_ms + 1,
                },
            )
            .await
            .expect("set deploy_command");
    }

    let triple = ExecutorTriple {
        harness: HarnessKind::Claude,
        model_id: "claude-sonnet-4-6".to_owned(),
        effort: EffortLevel::High,
    };
    let task = TaskDetail {
        host_id: "host-s16".to_owned(),
        task_id: task_id.to_owned(),
        project_id: project.project_id.clone(),
        title: "实现 Turn 快照与 5 策略交付".to_owned(),
        work_mode: WorkMode::Worktree,
        status: TaskStatus::Queued,
        last_turn_seq: 0,
        permission_level: PermissionLevel::FullAuto,
        default_triple: triple.clone(),
        channel_id: None,
        disposal_policy: DisposalPolicy::CreatePr,
        branch_name: Some(branch_name.to_owned()),
        base_branch: Some("main".to_owned()),
        worktree_path: Some(worktree.to_string_lossy().into_owned()),
        pending_approval_count: 0,
        session_trust_rules: Vec::new(),
        checkpoints: None,
        safe_switchback: None,
        external_takeover: None,
        goal_state: None,
        active_plan: None,
        team_topology: None,
        muted_until_ms: None,
        archived_at_ms: None,
        created_at_ms: now_ms + 2,
        updated_at_ms: now_ms + 2,
    };
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "pk-desktop",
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
                default_triple: triple,
                channel_id: None,
                team_template_json: None,
                created_at_ms: now_ms + 2,
                event: DomainEvent::TaskCreated { task },
            },
        )
        .await
        .expect("create task");
}

async fn wait_for_task_idle<S: HostStore, A: HarnessAdapter>(
    pump: &MinimalTaskStreamPump<S, A>,
    task_id: &str,
) {
    for _ in 0..200 {
        if !pump.is_task_running(task_id).await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("task {task_id} did not become idle in time");
}

#[tokio::test]
async fn s16_private_git_tree_checkpoint_zero_history_pollution_10_turn_pruning_and_12mib_skip() {
    let base = unique_temp_dir("ckpt_window");
    let (repo, _bare) = init_temp_git_repo_with_bare_remote(&base);
    let wt = base.join("wt-s16-window");
    create_isolated_worktree(
        Path::new("git"),
        &repo,
        &wt,
        "cc/s16-window",
        "main",
        Some("host-s16"),
    )
    .await
    .expect("create isolated worktree");
    ensure_agents_task_layout(Path::new("git"), &wt)
        .await
        .expect("ensure agents layout");

    // Place a 12 MiB untracked file (> 10 MiB threshold) & an ignored file
    std::fs::write(wt.join("big-artifact.bin"), vec![0x5Au8; 12 * 1024 * 1024])
        .expect("write 12MiB file");
    std::fs::write(wt.join("ignored.log"), "secret debug log").expect("write ignored.log");

    let store = Arc::new(SqliteHostStore::open_in_memory("host-s16").expect("open host db"));
    seed_project_and_task(&store, &repo, &wt, "task-window", "cc/s16-window", None).await;

    let adapter = Arc::new(FileMutatingAdapter::new());
    for turn in 1..=12u32 {
        adapter
            .push_action(move |dir, seq| {
                std::fs::write(
                    dir.join("src/a.rs"),
                    format!("pub fn alpha() -> i32 {{ {seq} }}\n"),
                )
                .expect("mutate a.rs");
                std::fs::write(
                    dir.join(format!("src/turn_{turn}.rs")),
                    format!("pub const T: u32 = {turn};\n"),
                )
                .expect("create turn file");
            })
            .await;
    }

    let pump = MinimalTaskStreamPump::new("host-s16", Arc::clone(&store), Arc::clone(&adapter))
        .with_leases(Arc::new(WorktreeLeaseManager::new()));

    let log_before = run_git_sync(&wt, &["log", "--oneline"]);
    let mut turn_start_ms = Vec::new();

    for i in 1..=12i64 {
        let t0 = Instant::now();
        let res = pump
            .handle_command(
                ClientCommandEnvelope {
                    client_cmd_id: Uuid::now_v7(),
                    host_id: "host-s16".to_owned(),
                    client_pubkey_hex: "pk-desktop".to_owned(),
                    issued_at_ms: 1_760_000_010_000 + i * 100,
                    command: ClientCommand::SendTurn {
                        task_id: "task-window".to_owned(),
                        prompt: format!("第 {i} 轮改动"),
                        mentions: Vec::new(),
                        asset_hashes: Vec::new(),
                        expected_last_turn_seq: None,
                    },
                    ed25519_sig_hex: None,
                },
                1_760_000_010_000 + i * 100,
            )
            .await
            .expect("send turn");
        assert!(matches!(res, StreamCommandOutcome::TurnStarted { .. }));
        wait_for_task_idle(&pump, "task-window").await;
        turn_start_ms.push(t0.elapsed().as_millis());
    }

    // Verify 0 temporary commits & 0 git stash entries
    assert_eq!(run_git_sync(&wt, &["log", "--oneline"]), log_before);
    assert!(run_git_sync(&wt, &["stash", "list"]).trim().is_empty());

    // Measure standalone single private-tree capture latency (< 40 ms target after OS page cache warm)
    let snap_t0 = Instant::now();
    let probe = cc_engine::capture_pre_turn_tree(
        Path::new("git"),
        &wt,
        "task-window",
        99,
        Some("host-s16"),
    )
    .await
    .expect("probe capture");
    let snap_ms = snap_t0.elapsed().as_millis();
    assert!(
        snap_ms < 250,
        "GIT_INDEX_FILE write-tree snapshot unexpectedly slow: {snap_ms} ms"
    );
    cc_engine::prune_checkpoint_refs(Path::new("git"), &wt, "task-window", &[99]).await;
    assert!(
        probe
            .oversized_untracked
            .contains(&"big-artifact.bin".to_owned()),
        "12 MiB untracked file must be skipped into oversized_untracked: {:?}",
        probe.oversized_untracked
    );
    let tree_listing = run_git_sync(&wt, &["ls-tree", "-r", "--name-only", &probe.pre_tree_oid]);
    assert!(
        !tree_listing.contains("big-artifact.bin"),
        "12 MiB untracked file must NOT enter private tree"
    );
    assert!(
        !tree_listing.contains("ignored.log"),
        ".gitignore file must NOT enter private tree"
    );

    // Verify sliding window retains ONLY latest 10 turns (`3..=12`)
    let ckpts = store
        .list_turn_checkpoints("task-window")
        .await
        .expect("list checkpoints");
    assert_eq!(ckpts.len(), MAX_CHECKPOINT_WINDOW);
    let seqs: Vec<u32> = ckpts.iter().map(|c| c.turn_seq).collect();
    assert_eq!(seqs, (3..=12).collect::<Vec<u32>>());

    let refs = run_git_sync(
        &wt,
        &[
            "for-each-ref",
            "--format=%(refname)",
            "refs/cc-agent/checkpoints/task-window/",
        ],
    );
    assert!(!refs.contains("turn-1-pre"));
    assert!(!refs.contains("turn-2-pre"));
    assert!(refs.contains("turn-3-pre"));
    assert!(refs.contains("turn-12-post"));

    // Rolling back expired turn 1 must fail with ROLLBACK_CHECKPOINT_EXPIRED
    let expired_err = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-s16".to_owned(),
                client_pubkey_hex: "pk-desktop".to_owned(),
                issued_at_ms: 1_760_000_099_000,
                command: ClientCommand::RollbackTurn {
                    task_id: "task-window".to_owned(),
                    target_turn_seq: 1,
                    strategy: RollbackStrategy::Clean,
                },
                ed25519_sig_hex: None,
            },
            1_760_000_099_000,
        )
        .await
        .expect_err("turn 1 must be expired");
    assert_eq!(expired_err.code, ErrorCode::RollbackCheckpointExpired);

    // 12 MiB file remains untouched on disk even after rolling back turn 12
    pump.handle_command(
        ClientCommandEnvelope {
            client_cmd_id: Uuid::now_v7(),
            host_id: "host-s16".to_owned(),
            client_pubkey_hex: "pk-desktop".to_owned(),
            issued_at_ms: 1_760_000_100_000,
            command: ClientCommand::RollbackTurn {
                task_id: "task-window".to_owned(),
                target_turn_seq: 12,
                strategy: RollbackStrategy::Clean,
            },
            ed25519_sig_hex: None,
        },
        1_760_000_100_000,
    )
    .await
    .expect("rollback turn 12 cleanly");
    assert_eq!(
        std::fs::metadata(wt.join("big-artifact.bin"))
            .expect("12MiB file survives rollback")
            .len(),
        12 * 1024 * 1024
    );
    assert!(!wt.join("src/turn_12.rs").exists());

    let _ = std::fs::remove_dir_all(&base);
}

#[tokio::test]
async fn s16_external_drift_guard_keep_external_force_overwrite_append_only_event_log_and_stale_turn_race() {
    let base = unique_temp_dir("drift_guard");
    let (repo, _bare) = init_temp_git_repo_with_bare_remote(&base);
    let wt = base.join("wt-s16-drift");
    create_isolated_worktree(
        Path::new("git"),
        &repo,
        &wt,
        "cc/s16-drift",
        "main",
        Some("host-s16"),
    )
    .await
    .expect("create worktree");
    ensure_agents_task_layout(Path::new("git"), &wt)
        .await
        .expect("agents layout");

    let store = Arc::new(SqliteHostStore::open_in_memory("host-s16").expect("open db"));
    let replica = SqliteClientReplicaStore::open_in_memory().expect("open replica");
    seed_project_and_task(&store, &repo, &wt, "task-drift", "cc/s16-drift", None).await;

    let adapter = Arc::new(FileMutatingAdapter::new());
    // Turn 1: edits src/a.rs and creates src/b.rs
    adapter
        .push_action(|dir, _| {
            std::fs::write(dir.join("src/a.rs"), "pub fn alpha() -> i32 { 10 }\n").expect("t1 a");
            std::fs::write(dir.join("src/b.rs"), "pub fn beta() -> i32 { 1 }\n").expect("t1 b");
        })
        .await;
    // Turn 2: edits src/a.rs and src/c.rs
    adapter
        .push_action(|dir, _| {
            std::fs::write(dir.join("src/a.rs"), "pub fn alpha() -> i32 { 20 }\n").expect("t2 a");
            std::fs::write(dir.join("src/c.rs"), "pub fn charlie() -> i32 { 20 }\n")
                .expect("t2 c");
        })
        .await;

    let pump = MinimalTaskStreamPump::new("host-s16", Arc::clone(&store), Arc::clone(&adapter));
    let mention = ContextMention {
        rel_path: "src/a.rs".to_owned(),
        is_dir: false,
        start_line: Some(1),
        end_line: Some(1),
    };

    for (seq, prompt) in [(1, "第一轮：新增 beta 模块"), (2, "第二轮：改写 alpha 与 charlie")] {
        pump.handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-s16".to_owned(),
                client_pubkey_hex: "pk-desktop".to_owned(),
                issued_at_ms: 1_760_000_001_000 + seq * 100,
                command: ClientCommand::SendTurn {
                    task_id: "task-drift".to_owned(),
                    prompt: prompt.to_owned(),
                    mentions: vec![mention.clone()],
                    asset_hashes: Vec::new(),
                    expected_last_turn_seq: None,
                },
                ed25519_sig_hex: None,
            },
            1_760_000_001_000 + seq * 100,
        )
        .await
        .expect("send turn");
        wait_for_task_idle(&pump, "task-drift").await;
    }

    let events_before_rollback = store.replay_since(0, 500).await.expect("replay before");

    // Simulate user editing src/a.rs in external IDE (Zed/VS Code) after Turn 2
    let user_manual_code = "pub fn alpha() -> i32 { 999 /* manual IDE edit */ }\n";
    std::fs::write(wt.join("src/a.rs"), user_manual_code).expect("manual edit");

    // 1. Clean rollback MUST be blocked with ROLLBACK_EXTERNAL_DRIFT & list src/a.rs without clobbering disk
    let drift_err = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-s16".to_owned(),
                client_pubkey_hex: "pk-desktop".to_owned(),
                issued_at_ms: 1_760_000_002_000,
                command: ClientCommand::RollbackTurn {
                    task_id: "task-drift".to_owned(),
                    target_turn_seq: 2,
                    strategy: RollbackStrategy::Clean,
                },
                ed25519_sig_hex: None,
            },
            1_760_000_002_000,
        )
        .await
        .expect_err("clean rollback must detect external drift");
    assert_eq!(drift_err.code, ErrorCode::RollbackExternalDrift);
    let detail = drift_err
        .drift_conflict
        .expect("drift_conflict payload present");
    assert_eq!(detail.target_turn_seq, 2);
    assert_eq!(detail.drifted_files, vec!["src/a.rs".to_owned()]);
    assert_eq!(
        std::fs::read_to_string(wt.join("src/a.rs")).expect("read a"),
        user_manual_code
    );

    // 2. KeepExternalEdits preserves user's manual edit on src/a.rs and restores src/c.rs!
    let kept_outcome = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-s16".to_owned(),
                client_pubkey_hex: "pk-desktop".to_owned(),
                issued_at_ms: 1_760_000_002_500,
                command: ClientCommand::RollbackTurn {
                    task_id: "task-drift".to_owned(),
                    target_turn_seq: 2,
                    strategy: RollbackStrategy::KeepExternalEdits,
                },
                ed25519_sig_hex: None,
            },
            1_760_000_002_500,
        )
        .await
        .expect("keep external edits rollback");
    match kept_outcome {
        StreamCommandOutcome::TurnRolledBack {
            target_turn_seq,
            restored_files,
            kept_external_files,
            restored_prompt,
            restored_mentions,
            ..
        } => {
            assert_eq!(target_turn_seq, 2);
            assert_eq!(restored_files, 1);
            assert_eq!(kept_external_files, 1);
            assert_eq!(
                restored_prompt.as_deref(),
                Some("第二轮：改写 alpha 与 charlie")
            );
            assert_eq!(restored_mentions, vec![mention.clone()]);
        }
        other => panic!("unexpected outcome: {other:?}"),
    }
    assert_eq!(
        std::fs::read_to_string(wt.join("src/a.rs")).expect("read a"),
        user_manual_code
    );
    assert_eq!(
        std::fs::read_to_string(wt.join("src/c.rs")).expect("read c"),
        "pub fn charlie() -> i32 { 1 }\n"
    );

    // 3. Append-only event_log iron law (0 DELETE FROM event_log) + replica projection sync
    let events_after_rollback = store.replay_since(0, 500).await.expect("replay after");
    assert!(events_after_rollback.len() > events_before_rollback.len());
    for old_ev in &events_before_rollback {
        assert!(
            events_after_rollback
                .iter()
                .any(|e| e.event_seq == old_ev.event_seq),
            "event_seq {} must never be deleted from event_log",
            old_ev.event_seq
        );
    }
    replica
        .apply_replica_batch("host-s16", events_after_rollback)
        .await
        .expect("sync replica");
    let replica_task = replica
        .get_task("host-s16", "task-drift")
        .await
        .expect("read replica task")
        .expect("task exists in replica");
    assert_eq!(replica_task.last_turn_seq, 3);

    // 4. Concurrent stale SendTurn from mobile (`expected_last_turn_seq: Some(2)`) MUST skip & restore draft (`S-16` §4.2)
    let stale_res = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-s16".to_owned(),
                client_pubkey_hex: "pk-ios".to_owned(),
                issued_at_ms: 1_760_000_002_600,
                command: ClientCommand::SendTurn {
                    task_id: "task-drift".to_owned(),
                    prompt: "手机端并发发出的第 3 轮指令".to_owned(),
                    mentions: Vec::new(),
                    asset_hashes: Vec::new(),
                    expected_last_turn_seq: Some(2),
                },
                ed25519_sig_hex: None,
            },
            1_760_000_002_600,
        )
        .await
        .expect("stale send_turn handled smoothly");
    assert!(matches!(
        stale_res,
        StreamCommandOutcome::SkippedStale {
            reason: OfflineSkipReason::TurnSeqStale,
            ..
        }
    ));

    // 5. ForceOverwriteAll on Turn 1 overwrites external edit AND removes src/b.rs created in Turn 1!
    pump.handle_command(
        ClientCommandEnvelope {
            client_cmd_id: Uuid::now_v7(),
            host_id: "host-s16".to_owned(),
            client_pubkey_hex: "pk-desktop".to_owned(),
            issued_at_ms: 1_760_000_003_000,
            command: ClientCommand::RollbackTurn {
                task_id: "task-drift".to_owned(),
                target_turn_seq: 1,
                strategy: RollbackStrategy::ForceOverwriteAll,
            },
            ed25519_sig_hex: None,
        },
        1_760_000_003_000,
    )
    .await
    .expect("force overwrite rollback");
    assert_eq!(
        std::fs::read_to_string(wt.join("src/a.rs")).expect("read a restored"),
        "pub fn alpha() -> i32 { 1 }\n"
    );
    assert!(!wt.join("src/b.rs").exists(), "src/b.rs must be removed");

    let _ = std::fs::remove_dir_all(&base);
}

#[tokio::test]
async fn s16_disposal_create_pr_gh_and_compare_url_fallback_github_gitlab() {
    // 1. Pure Compare PR URL construction across GitHub & GitLab HTTPS/SSH remotes
    let gh_url = build_compare_pr_url(
        "git@github.com:GOD-OF-PPT/cc-agent-rs.git",
        "main",
        "cc/s16-pr-flow",
        "实现交付闭环",
        "详细说明",
    )
    .expect("github compare url");
    assert!(gh_url.starts_with(
        "https://github.com/GOD-OF-PPT/cc-agent-rs/compare/main...cc/s16-pr-flow?expand=1&title="
    ));

    let gl_url = build_compare_pr_url(
        "https://gitlab.com/org/sub/cc-agent-rs.git",
        "main",
        "cc/s16-pr-flow",
        "Fix bug",
        "Body",
    )
    .expect("gitlab compare url");
    assert!(gl_url.starts_with(
        "https://gitlab.com/org/sub/cc-agent-rs/-/merge_requests/new?merge_request%5Bsource_branch%5D=cc%2Fs16-pr-flow&merge_request%5Btarget_branch%5D=main"
    ));

    // 2. Real git bare remote push + `gh` available -> pr_url; `gh` unavailable -> compare_url fallback
    let base = unique_temp_dir("disposal_pr");
    let (repo, bare) = init_temp_git_repo_with_bare_remote(&base);
    let wt1 = base.join("wt-pr-gh");
    create_isolated_worktree(Path::new("git"), &repo, &wt1, "cc/pr-with-gh", "main", None)
        .await
        .expect("wt1");
    std::fs::write(wt1.join("src/feature_gh.rs"), "pub fn ok() -> bool { true }\n")
        .expect("edit wt1");

    let store = Arc::new(SqliteHostStore::open_in_memory("host-s16").expect("db"));
    seed_project_and_task(&store, &repo, &wt1, "task-pr-gh", "cc/pr-with-gh", None).await;
    let adapter = Arc::new(FileMutatingAdapter::new());

    let pump_with_gh =
        MinimalTaskStreamPump::new("host-s16", Arc::clone(&store), Arc::clone(&adapter))
            .with_gh_provider(Arc::new(ScriptedGhPrProvider::created(
                "https://github.com/acme/demo/pull/42",
            )));
    let res_gh = pump_with_gh
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-s16".to_owned(),
                client_pubkey_hex: "pk-desktop".to_owned(),
                issued_at_ms: 1_760_000_010_000,
                command: ClientCommand::DisposeTask {
                    task_id: "task-pr-gh".to_owned(),
                    policy: DisposalPolicy::CreatePr,
                },
                ed25519_sig_hex: None,
            },
            1_760_000_010_000,
        )
        .await
        .expect("dispose create_pr with gh");
    match res_gh {
        StreamCommandOutcome::TaskDisposed {
            pr_url,
            compare_url,
            ..
        } => {
            assert_eq!(
                pr_url.as_deref(),
                Some("https://github.com/acme/demo/pull/42")
            );
            assert_eq!(compare_url, None);
        }
        other => panic!("unexpected outcome: {other:?}"),
    }
    let pushed_refs = run_git_sync(&bare, &["branch", "--list"]);
    assert!(pushed_refs.contains("cc/pr-with-gh"));
    assert_eq!(
        store
            .get_task("task-pr-gh")
            .await
            .expect("get task")
            .expect("exists")
            .status,
        TaskStatus::Completed
    );

    // Second task without `gh` -> deterministic Compare PR URL fallback
    let wt2 = base.join("wt-pr-fallback");
    create_isolated_worktree(
        Path::new("git"),
        &repo,
        &wt2,
        "cc/pr-fallback",
        "main",
        None,
    )
    .await
    .expect("wt2");
    std::fs::write(wt2.join("src/fallback.rs"), "pub const FALLBACK: u8 = 1;\n")
        .expect("edit wt2");
    seed_project_and_task(
        &store,
        &repo,
        &wt2,
        "task-pr-fallback",
        "cc/pr-fallback",
        None,
    )
    .await;

    let pump_no_gh =
        MinimalTaskStreamPump::new("host-s16", Arc::clone(&store), Arc::clone(&adapter))
            .with_gh_provider(Arc::new(ScriptedGhPrProvider::unavailable()))
            .with_remote_url_override("https://github.com/acme/demo.git");
    let res_fallback = pump_no_gh
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-s16".to_owned(),
                client_pubkey_hex: "pk-desktop".to_owned(),
                issued_at_ms: 1_760_000_020_000,
                command: ClientCommand::DisposeTask {
                    task_id: "task-pr-fallback".to_owned(),
                    policy: DisposalPolicy::CreatePr,
                },
                ed25519_sig_hex: None,
            },
            1_760_000_020_000,
        )
        .await
        .expect("dispose create_pr fallback");
    match res_fallback {
        StreamCommandOutcome::TaskDisposed {
            pr_url,
            compare_url,
            ..
        } => {
            assert_eq!(pr_url, None);
            let url = compare_url.expect("compare_url present");
            assert!(
                url.starts_with("https://github.com/acme/demo/compare/main...cc/pr-fallback?expand=1"),
                "unexpected compare_url: {url}"
            );
        }
        other => panic!("unexpected outcome: {other:?}"),
    }

    let _ = std::fs::remove_dir_all(&base);
}

#[tokio::test]
async fn s16_disposal_merge_conflict_aborts_cleanly_deploy_and_keep_worktree() {
    let base = unique_temp_dir("disposal_merge");
    let (repo, _bare) = init_temp_git_repo_with_bare_remote(&base);
    let wt_conflict = base.join("wt-conflict");
    create_isolated_worktree(
        Path::new("git"),
        &repo,
        &wt_conflict,
        "cc/conflict-branch",
        "main",
        None,
    )
    .await
    .expect("create conflict wt");

    // Diverging conflicting edits on `src/shared.rs` in BOTH `main` and `cc/conflict-branch`
    std::fs::write(repo.join("src/shared.rs"), "pub const VERSION: u32 = 100;\n")
        .expect("edit main shared.rs");
    run_git_sync(&repo, &["add", "src/shared.rs"]);
    run_git_sync(&repo, &["commit", "-m", "main conflicting change"]);

    std::fs::write(
        wt_conflict.join("src/shared.rs"),
        "pub const VERSION: u32 = 200;\n",
    )
    .expect("edit wt shared.rs");

    let store = Arc::new(SqliteHostStore::open_in_memory("host-s16").expect("db"));
    seed_project_and_task(
        &store,
        &repo,
        &wt_conflict,
        "task-conflict",
        "cc/conflict-branch",
        Some("echo deploy-ok"),
    )
    .await;
    let adapter = Arc::new(FileMutatingAdapter::new());
    let pump = MinimalTaskStreamPump::new("host-s16", Arc::clone(&store), Arc::clone(&adapter));

    let conflict_err = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-s16".to_owned(),
                client_pubkey_hex: "pk-desktop".to_owned(),
                issued_at_ms: 1_760_000_030_000,
                command: ClientCommand::DisposeTask {
                    task_id: "task-conflict".to_owned(),
                    policy: DisposalPolicy::Merge,
                },
                ed25519_sig_hex: None,
            },
            1_760_000_030_000,
        )
        .await
        .expect_err("merge conflict must fail cleanly");
    assert_eq!(conflict_err.code, ErrorCode::DisposalMergeConflict);
    assert_eq!(
        conflict_err.conflict_files.as_deref().map(Vec::as_slice),
        Some(&["src/shared.rs".to_owned()][..])
    );

    // Primary repo MUST be 100% clean after automatic `git merge --abort` (`S-16` §6.2)
    assert!(
        run_git_sync(&repo, &["status", "--porcelain"])
            .trim()
            .is_empty(),
        "primary repo must be clean after git merge --abort"
    );

    let prompt = build_merge_conflict_resolution_prompt("main", &["src/shared.rs".to_owned()]);
    assert!(prompt.contains("git rebase main"));
    assert!(prompt.contains("src/shared.rs"));

    // Clean `merge_push_deploy` on non-conflicting branch succeeds and captures deploy output
    let wt_deploy = base.join("wt-deploy");
    create_isolated_worktree(
        Path::new("git"),
        &repo,
        &wt_deploy,
        "cc/clean-deploy",
        "main",
        None,
    )
    .await
    .expect("create deploy wt");
    std::fs::write(wt_deploy.join("src/deploy_ok.rs"), "pub const OK: u8 = 1;\n")
        .expect("write deploy_ok");
    seed_project_and_task(
        &store,
        &repo,
        &wt_deploy,
        "task-deploy",
        "cc/clean-deploy",
        Some("echo deploy-ok"),
    )
    .await;

    let deploy_res = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-s16".to_owned(),
                client_pubkey_hex: "pk-desktop".to_owned(),
                issued_at_ms: 1_760_000_040_000,
                command: ClientCommand::DisposeTask {
                    task_id: "task-deploy".to_owned(),
                    policy: DisposalPolicy::MergePushDeploy,
                },
                ed25519_sig_hex: None,
            },
            1_760_000_040_000,
        )
        .await
        .expect("merge_push_deploy succeeds");
    match deploy_res {
        StreamCommandOutcome::TaskDisposed {
            policy,
            deploy_output,
            ..
        } => {
            assert_eq!(policy, DisposalPolicy::MergePushDeploy);
            assert!(
                deploy_output.as_deref().unwrap_or("").contains("deploy-ok"),
                "expected deploy output, got {deploy_output:?}"
            );
        }
        other => panic!("unexpected outcome: {other:?}"),
    }

    // `keep_worktree` marks task completed and preserves worktree on disk
    let wt_keep = base.join("wt-keep");
    create_isolated_worktree(
        Path::new("git"),
        &repo,
        &wt_keep,
        "cc/keep-wt",
        "main",
        None,
    )
    .await
    .expect("create keep wt");
    seed_project_and_task(&store, &repo, &wt_keep, "task-keep", "cc/keep-wt", None).await;
    pump.handle_command(
        ClientCommandEnvelope {
            client_cmd_id: Uuid::now_v7(),
            host_id: "host-s16".to_owned(),
            client_pubkey_hex: "pk-desktop".to_owned(),
            issued_at_ms: 1_760_000_050_000,
            command: ClientCommand::DisposeTask {
                task_id: "task-keep".to_owned(),
                policy: DisposalPolicy::KeepWorktree,
            },
            ed25519_sig_hex: None,
        },
        1_760_000_050_000,
    )
    .await
    .expect("keep_worktree succeeds");
    assert!(wt_keep.is_dir());
    assert_eq!(
        store
            .get_task("task-keep")
            .await
            .expect("get keep task")
            .expect("exists")
            .status,
        TaskStatus::Completed
    );

    let _ = std::fs::remove_dir_all(&base);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn s16_review_regressions_concurrent_race_inter_turn_edit_staged_new_deploy_stream_and_redaction() {
    let base = unique_temp_dir("review_regressions");
    let (repo, _bare_remote) = init_temp_git_repo_with_bare_remote(&base);
    let worktree = base.join("wt-review");

    create_isolated_worktree(
        Path::new("git"),
        &repo,
        &worktree,
        "cc/review-regressions",
        "main",
        Some("host-s16"),
    )
    .await
    .expect("create worktree");
    ensure_agents_task_layout(Path::new("git"), &worktree)
        .await
        .expect("agents layout");

    let db_path = base.join("host.db");
    let store = Arc::new(SqliteHostStore::open_file(&db_path, "host-s16").expect("open store"));
    let leases = Arc::new(WorktreeLeaseManager::new());
    let adapter = FileMutatingAdapter::new();
    let pump = Arc::new(
        MinimalTaskStreamPump::new(
            "host-s16",
            Arc::clone(&store),
            Arc::new(adapter.clone()),
        )
        .with_leases(Arc::clone(&leases))
        .with_gh_provider(Arc::new(ScriptedGhPrProvider::unavailable())),
    );

    // Deploy script fails on first run (marker absent), prints a secret-like token that MUST be redacted,
    // and succeeds on retry once marker is created.
    let marker = base.join("deploy-allow.flag");
    let fake_secret = format!("{}AbCdEfGhIjKlMnOpQrStUvWx", concat!("sk-", "proj-"));
    let deploy_cmd = format!(
        "echo \"deploy-chunk-1 token={fake_secret}\"; if [ -f \"{}\" ]; then echo \"deploy-retry-ok\"; else echo \"deploy-boom\" >&2; exit 1; fi",
        marker.display()
    );
    seed_project_and_task(
        &store,
        &repo,
        &worktree,
        "task-reg",
        "cc/review-regressions",
        Some(&deploy_cmd),
    )
    .await;

    // 1. Pre-stage a brand new file (`A `) before Turn 1 (`Spec #3b`) + Turn 1 creates a secret-bearing prompt
    std::fs::write(worktree.join("src/staged_new.rs"), "pub const STAGED_V0: u8 = 1;\n")
        .expect("write staged_new");
    run_git_sync(&worktree, &["add", "src/staged_new.rs"]);

    adapter
        .push_action(|wt, _| {
            std::fs::write(wt.join("src/staged_new.rs"), "pub const STAGED_V1: u8 = 2;\n")
                .expect("mutate staged_new");
            std::fs::write(wt.join("src/turn1.rs"), "pub const T1: u8 = 1;\n").expect("write t1");
        })
        .await;
    let prompt_with_secret = format!("修复导出并核对凭证 {}", fake_secret);
    pump.handle_command(
        ClientCommandEnvelope {
            client_cmd_id: Uuid::now_v7(),
            host_id: "host-s16".to_owned(),
            client_pubkey_hex: "pk-desktop".to_owned(),
            issued_at_ms: 1_760_001_000_000,
            command: ClientCommand::SendTurn {
                task_id: "task-reg".to_owned(),
                prompt: prompt_with_secret,
                mentions: Vec::new(),
                asset_hashes: Vec::new(),
                expected_last_turn_seq: Some(0),
            },
            ed25519_sig_hex: None,
        },
        1_760_001_000_000,
    )
    .await
    .expect("turn 1");
    wait_for_task_idle(&pump, "task-reg").await;

    // 2. User edits an UNRELATED tracked file (`src/c.rs`) between Turn 1 and Turn 2 (`Spec #3a`)
    std::fs::write(worktree.join("src/c.rs"), "pub fn charlie() -> i32 { 999 }\n")
        .expect("inter-turn user edit");

    adapter
        .push_action(|wt, _| {
            std::fs::write(wt.join("src/turn2.rs"), "pub const T2: u8 = 2;\n").expect("write t2");
        })
        .await;
    pump.handle_command(
        ClientCommandEnvelope {
            client_cmd_id: Uuid::now_v7(),
            host_id: "host-s16".to_owned(),
            client_pubkey_hex: "pk-desktop".to_owned(),
            issued_at_ms: 1_760_001_001_000,
            command: ClientCommand::SendTurn {
                task_id: "task-reg".to_owned(),
                prompt: "新增 turn2 模块".to_owned(),
                mentions: Vec::new(),
                asset_hashes: Vec::new(),
                expected_last_turn_seq: Some(1),
            },
            ed25519_sig_hex: None,
        },
        1_760_001_001_000,
    )
    .await
    .expect("turn 2");
    wait_for_task_idle(&pump, "task-reg").await;

    // 3. True concurrent race (`Spec #2`): hold write_lease while spawning RollbackTurn(1) + SendTurn(expected=2)
    //    RollbackTurn acquires lease first after release -> advances last_turn_seq to 3 ->
    //    SendTurn(expected=2) MUST return SkippedStale(TurnSeqStale) after waiting on write_lease.
    let barrier_lease = leases.acquire_exclusive_writer("task-reg").await;
    let pump_rb = Arc::clone(&pump);
    let rb_handle = tokio::spawn(async move {
        pump_rb
            .handle_command(
                ClientCommandEnvelope {
                    client_cmd_id: Uuid::now_v7(),
                    host_id: "host-s16".to_owned(),
                    client_pubkey_hex: "pk-desktop".to_owned(),
                    issued_at_ms: 1_760_001_002_000,
                    command: ClientCommand::RollbackTurn {
                        task_id: "task-reg".to_owned(),
                        target_turn_seq: 1,
                        strategy: RollbackStrategy::Clean,
                    },
                    ed25519_sig_hex: None,
                },
                1_760_001_002_000,
            )
            .await
    });
    tokio::time::sleep(Duration::from_millis(25)).await;
    let pump_st = Arc::clone(&pump);
    let st_handle = tokio::spawn(async move {
        pump_st
            .handle_command(
                ClientCommandEnvelope {
                    client_cmd_id: Uuid::now_v7(),
                    host_id: "host-s16".to_owned(),
                    client_pubkey_hex: "pk-mobile".to_owned(),
                    issued_at_ms: 1_760_001_002_005,
                    command: ClientCommand::SendTurn {
                        task_id: "task-reg".to_owned(),
                        prompt: "并发抢跑指令".to_owned(),
                        mentions: Vec::new(),
                        asset_hashes: Vec::new(),
                        expected_last_turn_seq: Some(2),
                    },
                    ed25519_sig_hex: None,
                },
                1_760_001_002_005,
            )
            .await
    });
    tokio::time::sleep(Duration::from_millis(25)).await;
    drop(barrier_lease);

    let rb_res = rb_handle.await.expect("join rb").expect("rollback succeeds");
    match rb_res {
        StreamCommandOutcome::TurnRolledBack {
            restored_prompt, ..
        } => {
            let safe_prompt = restored_prompt.unwrap_or_default();
            assert!(
                !safe_prompt.contains(&fake_secret),
                "restored_prompt must redact secret tokens: {safe_prompt}"
            );
        }
        other => panic!("expected TurnRolledBack, got {other:?}"),
    }
    let st_res = st_handle.await.expect("join st").expect("stale skip ok");
    assert!(
        matches!(
            st_res,
            StreamCommandOutcome::SkippedStale {
                reason: OfflineSkipReason::TurnSeqStale,
                ..
            }
        ),
        "concurrent SendTurn after RollbackTurn MUST hit TurnSeqStale, got {st_res:?}"
    );

    // Verify `Spec #3a`: inter-turn manual edit to unrelated `src/c.rs` was NOT clobbered!
    assert_eq!(
        std::fs::read_to_string(worktree.join("src/c.rs")).expect("read c.rs"),
        "pub fn charlie() -> i32 { 999 }\n"
    );
    // Verify `Spec #3b`: pre-staged new file `src/staged_new.rs` was restored to `STAGED_V0`!
    assert_eq!(
        std::fs::read_to_string(worktree.join("src/staged_new.rs")).expect("read staged_new"),
        "pub const STAGED_V0: u8 = 1;\n"
    );

    // 4. Add a new Turn (seq 4) with a real file edit, then run `MergePushDeploy`:
    //    Attempt #1 merges + pushes, streams deploy logs (`ToolCallStarted`/`ToolCallOutputDelta`/`ToolCallCompleted`)
    //    with secret token scrubbed, and fails with `DISPOSAL_DEPLOY_FAILED`.
    //    Attempt #2 (`[重试部署命令]`, now `ahead == 0`!) succeeds (`Spec #1`, `Spec #4a`, `Standards V-3`)!
    adapter
        .push_action(|wt, _| {
            std::fs::write(wt.join("src/deploy_retry.rs"), "pub const READY: bool = true;\n")
                .expect("write deploy_retry");
        })
        .await;
    pump.handle_command(
        ClientCommandEnvelope {
            client_cmd_id: Uuid::now_v7(),
            host_id: "host-s16".to_owned(),
            client_pubkey_hex: "pk-desktop".to_owned(),
            issued_at_ms: 1_760_001_003_000,
            command: ClientCommand::SendTurn {
                task_id: "task-reg".to_owned(),
                prompt: "准备合并推送部署".to_owned(),
                mentions: Vec::new(),
                asset_hashes: Vec::new(),
                expected_last_turn_seq: Some(3),
            },
            ed25519_sig_hex: None,
        },
        1_760_001_003_000,
    )
    .await
    .expect("turn 4");
    wait_for_task_idle(&pump, "task-reg").await;

    let fail_deploy = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-s16".to_owned(),
                client_pubkey_hex: "pk-desktop".to_owned(),
                issued_at_ms: 1_760_001_004_000,
                command: ClientCommand::DisposeTask {
                    task_id: "task-reg".to_owned(),
                    policy: DisposalPolicy::MergePushDeploy,
                },
                ed25519_sig_hex: None,
            },
            1_760_001_004_000,
        )
        .await
        .expect_err("first deploy must fail with DISPOSAL_DEPLOY_FAILED");
    assert_eq!(fail_deploy.code, ErrorCode::DisposalDeployFailed);

    // Verify live streaming deploy events were persisted & redacted (`Spec #4a` & `Standards V-3`)
    let persisted = store
        .fetch_events_before("task-reg", u64::MAX, 200)
        .await
        .expect("fetch events");
    let mut saw_deploy_started = false;
    let mut saw_deploy_delta = false;
    let mut saw_deploy_completed = false;
    for env in &persisted {
        match &env.event {
            DomainEvent::ToolCallStarted { call_id, summary, .. } if call_id.starts_with("deploy-") => {
                saw_deploy_started = true;
                assert!(!summary.contains(&fake_secret), "secret leaked in deploy started");
            }
            DomainEvent::ToolCallOutputDelta { call_id, chunk } if call_id.starts_with("deploy-") => {
                saw_deploy_delta = true;
                assert!(!chunk.contains(&fake_secret), "secret leaked in deploy delta");
            }
            DomainEvent::ToolCallCompleted { call_id, .. } if call_id.starts_with("deploy-") => {
                saw_deploy_completed = true;
            }
            DomainEvent::TaskDisposed {
                deploy_output: Some(out),
                ..
            } => {
                assert!(!out.contains(&fake_secret), "secret leaked in TaskDisposed deploy_output");
            }
            _ => {}
        }
    }
    assert!(saw_deploy_started && saw_deploy_delta && saw_deploy_completed);

    // Enable marker and retry `[重试部署命令]` (now `ahead == 0` because merge+push already landed!)
    std::fs::write(&marker, "ok").expect("create marker");
    let retry_ok = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-s16".to_owned(),
                client_pubkey_hex: "pk-desktop".to_owned(),
                issued_at_ms: 1_760_001_005_000,
                command: ClientCommand::DisposeTask {
                    task_id: "task-reg".to_owned(),
                    policy: DisposalPolicy::MergePushDeploy,
                },
                ed25519_sig_hex: None,
            },
            1_760_001_005_000,
        )
        .await
        .expect("retry deploy succeeds even when commits ahead == 0");
    match retry_ok {
        StreamCommandOutcome::TaskDisposed { deploy_output, .. } => {
            let out = deploy_output.unwrap_or_default();
            assert!(out.contains("deploy-retry-ok"));
            assert!(!out.contains(&fake_secret));
        }
        other => panic!("expected TaskDisposed on retry, got {other:?}"),
    }

    // 4. Verify `TurnFailed` transitions `tasks.status` to `Failed` (not stuck `Running`) so rollback succeeds,
    //    and `Cancelled` tasks reject both `RollbackTurn` and `DisposeTask` (`Spec R2 #1 & #5`).
    seed_project_and_task(
        &store,
        &repo,
        &worktree,
        "task-failed-rb",
        "cc/s16-failed-rb",
        Some(&deploy_cmd),
    )
    .await;
    // Simulate a TurnStarted + TurnFailed sequence directly in HostStore WAL
    let pre_oid = cc_engine::capture_pre_turn_tree(
        Path::new("git"),
        &worktree,
        "task-failed-rb",
        1,
        Some("host-s16"),
    )
    .await
    .expect("capture pre");
    store
        .upsert_turn_checkpoint(cc_db::StoredTurnCheckpointRecord {
            task_id: "task-failed-rb".to_owned(),
            turn_seq: 1,
            pre_tree_oid: pre_oid.pre_tree_oid.clone(),
            post_tree_oid: Some(pre_oid.pre_tree_oid.clone()),
            post_files_blake3: std::collections::BTreeMap::new(),
            oversized_untracked: Vec::new(),
            user_prompt: "prompt before failure".to_owned(),
            mentions: Vec::new(),
            asset_hashes: Vec::new(),
            created_at_ms: 1_760_001_006_000,
        })
        .await
        .expect("store ckpt");
    store
        .append_system_events(vec![
            cc_db::NewHostEvent {
                project_id: Some("proj-s16".to_owned()),
                task_id: Some("task-failed-rb".to_owned()),
                session_id: Some("sess-failed".to_owned()),
                ts_ms: 1_760_001_006_001,
                causality_cmd_id: None,
                event: DomainEvent::TurnStarted {
                    turn_seq: 1,
                    role: cc_protocol::RoleSlot::Implementer,
                    triple: ExecutorTriple {
                        harness: HarnessKind::Claude,
                        model_id: "claude-sonnet-4-6".to_owned(),
                        effort: EffortLevel::High,
                    },
                    prompt: "prompt before failure".to_owned(),
                    mentions: Vec::new(),
                    asset_hashes: Vec::new(),
                    missing_mentions: Vec::new(),
                },
            },
            cc_db::NewHostEvent {
                project_id: Some("proj-s16".to_owned()),
                task_id: Some("task-failed-rb".to_owned()),
                session_id: Some("sess-failed".to_owned()),
                ts_ms: 1_760_001_006_002,
                causality_cmd_id: None,
                event: DomainEvent::TurnFailed {
                    turn_seq: 1,
                    category: cc_protocol::TurnErrorCategory::ProcessCrashed,
                    error: cc_protocol::AppError::from_code(
                        ErrorCode::TurnExecutionFailed,
                        Some("host-s16".to_owned()),
                        Some(HarnessKind::Claude),
                    ),
                    retryable: true,
                },
            },
        ])
        .await
        .expect("append failed turn");
    let failed_task = store.get_task("task-failed-rb").await.unwrap().unwrap();
    assert_eq!(failed_task.status, cc_protocol::TaskStatus::Failed);
    let rb_after_fail = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-s16".to_owned(),
                client_pubkey_hex: "pk-desktop".to_owned(),
                issued_at_ms: 1_760_001_006_100,
                command: ClientCommand::RollbackTurn {
                    task_id: "task-failed-rb".to_owned(),
                    target_turn_seq: 1,
                    strategy: RollbackStrategy::Clean,
                },
                ed25519_sig_hex: None,
            },
            1_760_001_006_100,
        )
        .await
        .expect("rollback after TurnFailed must not stay stuck in Running");
    assert!(matches!(rb_after_fail, StreamCommandOutcome::TurnRolledBack { target_turn_seq: 1, .. }));
    let recovered_task = store.get_task("task-failed-rb").await.unwrap().unwrap();
    assert_eq!(recovered_task.status, cc_protocol::TaskStatus::PausedStandby);

    // Transition to Cancelled and confirm both RollbackTurn and DisposeTask are rejected cleanly
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "pk-desktop",
            HostMutation::UpdateTaskStatus {
                task_id: "task-failed-rb".to_owned(),
                status: cc_protocol::TaskStatus::Cancelled,
                reason: Some("cancel guard test".to_owned()),
                updated_at_ms: 1_760_001_006_200,
            },
        )
        .await
        .expect("cancel task");
    let rb_cancelled = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-s16".to_owned(),
                client_pubkey_hex: "pk-desktop".to_owned(),
                issued_at_ms: 1_760_001_006_300,
                command: ClientCommand::RollbackTurn {
                    task_id: "task-failed-rb".to_owned(),
                    target_turn_seq: 1,
                    strategy: RollbackStrategy::Clean,
                },
                ed25519_sig_hex: None,
            },
            1_760_001_006_300,
        )
        .await
        .expect_err("cancelled task must reject rollback");
    assert_eq!(rb_cancelled.code, ErrorCode::InvalidProjectConfig);
    let dispose_cancelled = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-s16".to_owned(),
                client_pubkey_hex: "pk-desktop".to_owned(),
                issued_at_ms: 1_760_001_006_400,
                command: ClientCommand::DisposeTask {
                    task_id: "task-failed-rb".to_owned(),
                    policy: DisposalPolicy::KeepWorktree,
                },
                ed25519_sig_hex: None,
            },
            1_760_001_006_400,
        )
        .await
        .expect_err("cancelled task must reject disposal");
    assert_eq!(dispose_cancelled.code, ErrorCode::InvalidProjectConfig);

    let _ = std::fs::remove_dir_all(&base);
}
