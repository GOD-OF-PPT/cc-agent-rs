use cc_db::{ClientReplicaStore, HostStore, SqliteClientReplicaStore, SqliteHostStore};
use cc_engine::{
    ProjectCommandOutcome, ProjectManager, ProjectManagerConfig, TaskCommandOutcome, TaskManager,
    TaskManagerConfig, WorktreeLeaseManager, can_transition_task_status, create_isolated_worktree,
    derive_task_branch_name, remove_isolated_worktree,
};
use cc_protocol::{
    ClientCommand, ClientCommandEnvelope, DomainEvent, EffortLevel, ErrorCode, EventEnvelope,
    ExecutorTriple, HarnessKind, PermissionLevel, RoleSlot, TaskStatus, WorkMode,
};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use tokio::sync::Notify;
use uuid::Uuid;

fn make_temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cc_s09_{label}_{}", Uuid::now_v7().simple()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn run_git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?} failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn init_committed_git_repo(dir: &Path) {
    std::fs::create_dir_all(dir).expect("mkdir repo");
    run_git(dir, &["init", "-b", "main"]);
    run_git(dir, &["config", "user.email", "test@cc-agent.local"]);
    run_git(dir, &["config", "user.name", "CC Agent S09"]);
    std::fs::write(dir.join("README.md"), "# S-09 Repo\n").expect("write readme");
    run_git(dir, &["add", "README.md"]);
    run_git(dir, &["commit", "-m", "initial commit"]);
}

fn make_cmd(host_id: &str, client_pubkey: &str, command: ClientCommand) -> ClientCommandEnvelope {
    ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: host_id.to_owned(),
        client_pubkey_hex: client_pubkey.to_owned(),
        issued_at_ms: 1_760_000_000_000,
        command,
        ed25519_sig_hex: None,
    }
}

fn default_claude_triple() -> ExecutorTriple {
    ExecutorTriple {
        harness: HarnessKind::Claude,
        model_id: "claude-sonnet-4-6".to_owned(),
        effort: EffortLevel::High,
    }
}

#[tokio::test]
async fn s09_real_git_worktree_and_agents_exclude_keep_git_status_clean() {
    let tmp = make_temp_dir("worktree_clean");
    let repo_dir = tmp.join("my-repo");
    init_committed_git_repo(&repo_dir);

    let store = Arc::new(SqliteHostStore::open_in_memory("host-mac-s09").expect("host store"));
    let proj_mgr = ProjectManager::new(
        "host-mac-s09",
        Arc::clone(&store),
        ProjectManagerConfig::for_testing(tmp.join("home"), tmp.join("clones")),
    );
    let registered = proj_mgr
        .handle_command(
            make_cmd(
                "host-mac-s09",
                "client-desktop",
                ClientCommand::RegisterProject {
                    repo_path: repo_dir.to_string_lossy().into_owned(),
                    name: Some("my-repo".into()),
                    default_branch: None,
                    init_if_missing: false,
                },
            ),
            1_760_000_000_010,
        )
        .await
        .expect("register project");
    let project_id = match registered {
        ProjectCommandOutcome::ProjectRegistered { project, .. } => project.project_id,
        other => panic!("unexpected: {other:?}"),
    };

    let wt_root = tmp.join("worktrees");
    let task_mgr = TaskManager::new(
        "host-mac-s09",
        Arc::clone(&store),
        Arc::new(WorktreeLeaseManager::new()),
        TaskManagerConfig::for_testing(tmp.join("home"), wt_root.clone()),
    );

    let created = task_mgr
        .handle_command(
            make_cmd(
                "host-mac-s09",
                "client-desktop",
                ClientCommand::CreateTask {
                    project_id: project_id.clone(),
                    title: "Fix Auth Token Flow".into(),
                    work_mode: WorkMode::Worktree,
                    base_branch: None,
                    triple: default_claude_triple(),
                    channel_id: None,
                    permission_level: Some(PermissionLevel::FullAuto),
                    team_template_id: None,
                },
            ),
            1_760_000_000_020,
        )
        .await
        .expect("create worktree task");

    let task = match created {
        TaskCommandOutcome::TaskCreated { task, .. } => task,
        other => panic!("unexpected: {other:?}"),
    };
    assert_eq!(task.work_mode, WorkMode::Worktree);
    assert_eq!(task.status, TaskStatus::Queued);
    assert_eq!(task.base_branch.as_deref(), Some("main"));
    assert_eq!(task.permission_level, PermissionLevel::FullAuto);
    let branch = task.branch_name.as_deref().expect("branch_name");
    assert!(branch.starts_with("cc/fix-auth-token-flow-"));
    let wt_path = PathBuf::from(task.worktree_path.as_deref().expect("worktree_path"));
    assert!(wt_path.join("README.md").exists());
    assert!(wt_path.join(".agents").join("task").join("assets").is_dir());

    // Write runtime files inside `.agents/task/` and verify `git status --porcelain` stays 100% clean!
    std::fs::write(wt_path.join(".agents/task/plan.md"), "# Plan\n").expect("write plan");
    std::fs::write(wt_path.join(".agents/task/review.md"), "# Review\n").expect("write review");
    let wt_status = run_git(&wt_path, &["status", "--porcelain"]);
    assert!(
        wt_status.trim().is_empty(),
        "worktree git status must stay clean, got: {wt_status:?}"
    );
    let main_status = run_git(&repo_dir, &["status", "--porcelain"]);
    assert!(
        main_status.trim().is_empty(),
        "main repo git status must stay clean, got: {main_status:?}"
    );

    // FD-7 §7.1: single-task FullAuto override must NOT mutate Host or Project defaults!
    let host_settings = store.get_effective_settings().await.expect("settings");
    assert_eq!(host_settings.permission_level, PermissionLevel::Supervised);

    // Invalid base_branch returns GIT_WORKTREE_CREATE_FAILED with zero residual directories
    let before_count = std::fs::read_dir(wt_root.join(&project_id))
        .expect("read wt project dir")
        .count();
    let bad_branch_err = task_mgr
        .handle_command(
            make_cmd(
                "host-mac-s09",
                "client-ios",
                ClientCommand::CreateTask {
                    project_id: project_id.clone(),
                    title: "Missing Branch Task".into(),
                    work_mode: WorkMode::Worktree,
                    base_branch: Some("nonexistent-branch-xyz".into()),
                    triple: default_claude_triple(),
                    channel_id: None,
                    permission_level: None,
                    team_template_id: None,
                },
            ),
            1_760_000_000_030,
        )
        .await
        .unwrap_err();
    assert_eq!(bad_branch_err.code, ErrorCode::GitWorktreeCreateFailed);
    let after_count = std::fs::read_dir(wt_root.join(&project_id))
        .expect("read wt project dir")
        .count();
    assert_eq!(before_count, after_count, "failed worktree must leave zero residue");

    // Verify pure-CJK branch slug fallback produces a valid branch name
    assert!(derive_task_branch_name("修复主目录互斥锁", "task-abcdef").starts_with("cc/task-"));

    drop(task_mgr);
    drop(proj_mgr);
    drop(store);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn s09_concurrent_main_dir_write_mutex_readonly_exemption_and_lifecycle_transitions() {
    let tmp = make_temp_dir("main_dir_mutex");
    let repo_dir = tmp.join("mutex-repo");
    init_committed_git_repo(&repo_dir);

    let store = Arc::new(SqliteHostStore::open_in_memory("host-mac-mutex").expect("host store"));
    let proj_mgr = ProjectManager::new(
        "host-mac-mutex",
        Arc::clone(&store),
        ProjectManagerConfig::for_testing(tmp.join("home"), tmp.join("clones")),
    );
    let project_id = match proj_mgr
        .handle_command(
            make_cmd(
                "host-mac-mutex",
                "client-desktop",
                ClientCommand::RegisterProject {
                    repo_path: repo_dir.to_string_lossy().into_owned(),
                    name: Some("mutex-repo".into()),
                    default_branch: None,
                    init_if_missing: false,
                },
            ),
            1_760_000_000_100,
        )
        .await
        .expect("register")
    {
        ProjectCommandOutcome::ProjectRegistered { project, .. } => project.project_id,
        other => panic!("unexpected: {other:?}"),
    };

    let task_mgr = TaskManager::new(
        "host-mac-mutex",
        Arc::clone(&store),
        Arc::new(WorktreeLeaseManager::new()),
        TaskManagerConfig::for_testing(tmp.join("home"), tmp.join("worktrees")),
    );

    // 1. Concurrent Desktop + iOS main_dir write requests -> strictly 1 winner + 1 WORKSPACE_MAIN_DIR_BUSY
    let (r1, r2) = tokio::join!(
        task_mgr.handle_command(
            make_cmd(
                "host-mac-mutex",
                "client-desktop",
                ClientCommand::CreateTask {
                    project_id: project_id.clone(),
                    title: "修复构建".into(),
                    work_mode: WorkMode::MainDir,
                    base_branch: None,
                    triple: default_claude_triple(),
                    channel_id: None,
                    permission_level: Some(PermissionLevel::Supervised),
                    team_template_id: None,
                },
            ),
            1_760_000_000_110,
        ),
        task_mgr.handle_command(
            make_cmd(
                "host-mac-mutex",
                "client-ios",
                ClientCommand::CreateTask {
                    project_id: project_id.clone(),
                    title: "更新文档".into(),
                    work_mode: WorkMode::MainDir,
                    base_branch: None,
                    triple: default_claude_triple(),
                    channel_id: None,
                    permission_level: Some(PermissionLevel::Supervised),
                    team_template_id: None,
                },
            ),
            1_760_000_000_111,
        ),
    );
    assert_eq!(usize::from(r1.is_ok()) + usize::from(r2.is_ok()), 1);
    let busy_err = r1.as_ref().err().or_else(|| r2.as_ref().err()).expect("loser");
    assert_eq!(busy_err.code, ErrorCode::WorkspaceMainDirBusy);

    let winner_task = match r1.ok().or_else(|| r2.ok()).expect("winner") {
        TaskCommandOutcome::TaskCreated { task, .. } => task,
        other => panic!("unexpected: {other:?}"),
    };

    // 2. ReadOnly task on main_dir is NOT blocked by active write task (`S-09` §一 #2)
    let ro_out = task_mgr
        .handle_command(
            make_cmd(
                "host-mac-mutex",
                "client-ios",
                ClientCommand::CreateTask {
                    project_id: project_id.clone(),
                    title: "只读代码巡检".into(),
                    work_mode: WorkMode::MainDir,
                    base_branch: None,
                    triple: default_claude_triple(),
                    channel_id: None,
                    permission_level: Some(PermissionLevel::ReadOnly),
                    team_template_id: None,
                },
            ),
            1_760_000_000_120,
        )
        .await
        .expect("read_only main_dir allowed");
    assert!(matches!(ro_out, TaskCommandOutcome::TaskCreated { .. }));

    // 3. Cancel active write task -> frees main_dir mutex & rejects duplicate terminal transition
    task_mgr
        .handle_command(
            make_cmd(
                "host-mac-mutex",
                "client-desktop",
                ClientCommand::CancelTask {
                    task_id: winner_task.task_id.clone(),
                },
            ),
            1_760_000_000_130,
        )
        .await
        .expect("cancel active task");

    let second_cancel = task_mgr
        .handle_command(
            make_cmd(
                "host-mac-mutex",
                "client-desktop",
                ClientCommand::CancelTask {
                    task_id: winner_task.task_id.clone(),
                },
            ),
            1_760_000_000_131,
        )
        .await
        .unwrap_err();
    assert_eq!(second_cancel.code, ErrorCode::TaskAlreadyIdle);

    // Now a new main_dir write task succeeds cleanly!
    let next_write = task_mgr
        .handle_command(
            make_cmd(
                "host-mac-mutex",
                "client-ios",
                ClientCommand::CreateTask {
                    project_id: project_id.clone(),
                    title: "接续主目录写入".into(),
                    work_mode: WorkMode::MainDir,
                    base_branch: None,
                    triple: default_claude_triple(),
                    channel_id: None,
                    permission_level: Some(PermissionLevel::Supervised),
                    team_template_id: None,
                },
            ),
            1_760_000_000_140,
        )
        .await
        .expect("main_dir unlocked after cancel");
    assert!(matches!(next_write, TaskCommandOutcome::TaskCreated { .. }));

    // 4. Verify 9-state lifecycle matrix legal & illegal transitions
    assert!(can_transition_task_status(TaskStatus::Queued, TaskStatus::Running));
    assert!(can_transition_task_status(TaskStatus::Running, TaskStatus::AwaitingApproval));
    assert!(can_transition_task_status(TaskStatus::AwaitingApproval, TaskStatus::Running));
    assert!(can_transition_task_status(TaskStatus::Running, TaskStatus::UnderReview));
    assert!(can_transition_task_status(TaskStatus::UnderReview, TaskStatus::Completed));
    assert!(can_transition_task_status(TaskStatus::Failed, TaskStatus::Running));
    assert!(!can_transition_task_status(TaskStatus::Completed, TaskStatus::Running));
    assert!(!can_transition_task_status(TaskStatus::Completed, TaskStatus::Cancelled));
    assert!(!can_transition_task_status(TaskStatus::Cancelled, TaskStatus::Running));
    assert!(!can_transition_task_status(TaskStatus::Queued, TaskStatus::Completed));

    // 5. Verify ClientReplicaStore projects TaskCreated & TaskStatusChanged losslessly (0 schema migration)
    let replica = SqliteClientReplicaStore::open_in_memory().expect("replica");
    let replayed = store.replay_since(0, 200).await.expect("replay");
    replica
        .apply_replica_batch("host-mac-mutex", replayed)
        .await
        .expect("apply replica");
    let rep_tasks = replica
        .list_tasks("host-mac-mutex", Some(&project_id))
        .await
        .expect("list replica tasks");
    assert_eq!(rep_tasks.len(), 3);
    let rep_cancelled = replica
        .get_task("host-mac-mutex", &winner_task.task_id)
        .await
        .expect("get replica task")
        .expect("exists");
    assert_eq!(rep_cancelled.status, TaskStatus::Cancelled);
    assert_eq!(rep_cancelled.base_branch.as_deref(), Some("main"));

    drop(task_mgr);
    drop(proj_mgr);
    drop(store);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn s09_worktree_access_lease_enforces_one_writer_and_n_parallel_readers() {
    let leases = Arc::new(WorktreeLeaseManager::new());
    let ws = "/tmp/ws-lease-test";

    // Writer 1 acquires exclusive write lease
    let w1 = leases.acquire_exclusive_writer(ws).await;
    assert_eq!(leases.active_writer_count(ws).await, 1);

    // 3 SharedReaders acquire concurrently alongside Writer 1 without blocking (`FD-5`)
    let r1 = leases.acquire_shared_reader(ws).await;
    let r2 = leases.acquire_shared_reader(ws).await;
    let r3 = leases.acquire_shared_reader(ws).await;
    assert_eq!(leases.active_reader_count(ws).await, 3);
    assert_eq!(leases.active_writer_count(ws).await, 1);

    // Writer 2 attempts to acquire -> queues in WaitingWriteLease until Writer 1 drops
    let w2_acquired = Arc::new(Notify::new());
    let w2_release = Arc::new(Notify::new());
    let leases_bg = Arc::clone(&leases);
    let w2_acq_bg = Arc::clone(&w2_acquired);
    let w2_rel_bg = Arc::clone(&w2_release);
    let w2_handle = tokio::spawn(async move {
        let _guard = leases_bg.acquire_exclusive_writer(ws).await;
        w2_acq_bg.notify_one();
        w2_rel_bg.notified().await;
    });

    // Wait briefly until Writer 2 enters WaitingWriteLease
    for _ in 0..50 {
        if leases.waiting_writer_count(ws).await == 1 {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert_eq!(leases.waiting_writer_count(ws).await, 1);
    assert_eq!(leases.active_writer_count(ws).await, 1);

    // Release Writer 1 -> Writer 2 immediately promoted while 3 readers remain active
    drop(w1);
    w2_acquired.notified().await;
    assert_eq!(leases.waiting_writer_count(ws).await, 0);
    assert_eq!(leases.active_writer_count(ws).await, 1);
    assert_eq!(leases.active_reader_count(ws).await, 3);

    w2_release.notify_one();
    w2_handle.await.expect("w2 join");
    drop(r1);
    drop(r2);
    drop(r3);

    assert_eq!(leases.active_writer_count(ws).await, 0);
    assert_eq!(leases.active_reader_count(ws).await, 0);
}

#[tokio::test]
async fn s09_atomic_transition_race_failed_revival_mutex_b05_nesting_rollback_and_redaction() {
    let tmp = make_temp_dir("hardening");
    let repo_dir = tmp.join("hard-repo");
    init_committed_git_repo(&repo_dir);

    let store = Arc::new(SqliteHostStore::open_in_memory("host-mac-hard").expect("host store"));
    let proj_mgr = ProjectManager::new(
        "host-mac-hard",
        Arc::clone(&store),
        ProjectManagerConfig::for_testing(tmp.join("home"), tmp.join("clones")),
    );
    let project_id = match proj_mgr
        .handle_command(
            make_cmd(
                "host-mac-hard",
                "client-desktop",
                ClientCommand::RegisterProject {
                    repo_path: repo_dir.to_string_lossy().into_owned(),
                    name: Some("hard-repo".into()),
                    default_branch: None,
                    init_if_missing: false,
                },
            ),
            1_760_000_000_200,
        )
        .await
        .expect("register")
    {
        ProjectCommandOutcome::ProjectRegistered { project, .. } => project.project_id,
        other => panic!("unexpected: {other:?}"),
    };

    let wt_root = tmp.join("worktrees");
    let task_mgr = TaskManager::new(
        "host-mac-hard",
        Arc::clone(&store),
        Arc::new(WorktreeLeaseManager::new()),
        TaskManagerConfig::for_testing(tmp.join("home"), wt_root.clone()),
    );

    // 1. Secret-in-title redaction BEFORE Git branch derivation + 120-CJK-char title acceptance
    let secret_token = "sk-ant-api03-1234567890abcdefghijklmnop";
    let secret_created = task_mgr
        .handle_command(
            make_cmd(
                "host-mac-hard",
                "client-desktop",
                ClientCommand::CreateTask {
                    project_id: project_id.clone(),
                    title: format!("Debug {secret_token}"),
                    work_mode: WorkMode::Worktree,
                    base_branch: None,
                    triple: default_claude_triple(),
                    channel_id: None,
                    permission_level: None,
                    team_template_id: None,
                },
            ),
            1_760_000_000_205,
        )
        .await
        .expect("create redacted worktree task");
    let secret_task = match secret_created {
        TaskCommandOutcome::TaskCreated { task, .. } => task,
        other => panic!("unexpected: {other:?}"),
    };
    let secret_branch = secret_task.branch_name.as_deref().expect("branch");
    assert!(!secret_branch.contains("1234567890"));
    assert!(!secret_task.title.contains("1234567890"));
    let wt_checked_out = run_git(
        Path::new(secret_task.worktree_path.as_deref().expect("wt")),
        &["rev-parse", "--abbrev-ref", "HEAD"],
    );
    assert_eq!(wt_checked_out.trim(), secret_branch);

    // 120-character CJK title (360 UTF-8 bytes) must be accepted
    let cjk_120: String = "字".repeat(120);
    let cjk_ok = task_mgr
        .handle_command(
            make_cmd(
                "host-mac-hard",
                "client-desktop",
                ClientCommand::CreateTask {
                    project_id: project_id.clone(),
                    title: cjk_120,
                    work_mode: WorkMode::Worktree,
                    base_branch: None,
                    triple: default_claude_triple(),
                    channel_id: None,
                    permission_level: None,
                    team_template_id: None,
                },
            ),
            1_760_000_000_206,
        )
        .await;
    assert!(cjk_ok.is_ok(), "120-CJK-char title must succeed");

    // 2. B-05 anti-nesting: block nested worktree inside repo_path (including `..`) AND grandchild sub-worktree
    let nested_inside_repo = repo_dir.join("sub").join("..").join("nested-wt");
    let nested_err = create_isolated_worktree(
        Path::new("git"),
        &repo_dir,
        &nested_inside_repo,
        "cc/nested-001",
        "main",
        Some("host-mac-hard"),
    )
    .await
    .unwrap_err();
    assert_eq!(nested_err.code, ErrorCode::GitWorktreeCreateFailed);

    let existing_wt = PathBuf::from(secret_task.worktree_path.as_deref().expect("wt"));
    let grandchild_wt = wt_root.join("grandchild-wt");
    let grandchild_err = create_isolated_worktree(
        Path::new("git"),
        &existing_wt,
        &grandchild_wt,
        "cc/grandchild-001",
        "main",
        Some("host-mac-hard"),
    )
    .await
    .unwrap_err();
    assert_eq!(grandchild_err.code, ErrorCode::GitWorktreeCreateFailed);

    // 3. Complete rollback cleanup: `remove_isolated_worktree` removes dir, prunes metadata & deletes branch
    let rollback_wt = wt_root.join(&project_id).join("task-rollback-01");
    let rollback_branch = "cc/rollback-check-0001";
    create_isolated_worktree(
        Path::new("git"),
        &repo_dir,
        &rollback_wt,
        rollback_branch,
        "main",
        Some("host-mac-hard"),
    )
    .await
    .expect("create rollback wt");
    assert!(rollback_wt.exists());
    remove_isolated_worktree(
        Path::new("git"),
        &repo_dir,
        &rollback_wt,
        Some(rollback_branch),
    )
    .await
    .expect("remove rollback wt");
    assert!(!rollback_wt.exists());
    let remaining_branch = run_git(&repo_dir, &["branch", "--list", rollback_branch]);
    assert!(remaining_branch.trim().is_empty(), "rolled-back branch leaked: {remaining_branch}");
    let wt_list = run_git(&repo_dir, &["worktree", "list", "--porcelain"]);
    assert!(
        !wt_list.contains("task-rollback-01"),
        "stale worktree admin entry leaked: {wt_list}"
    );

    // 4. Atomic concurrent transition race (Completed vs Cancelled) -> strictly 1 wins, terminal preserved
    task_mgr
        .transition_task_status(
            Uuid::now_v7(),
            "client-desktop",
            &secret_task.task_id,
            TaskStatus::Running,
            None,
            1_760_000_000_210,
        )
        .await
        .expect("to running");

    let (t_comp, t_canc) = tokio::join!(
        task_mgr.transition_task_status(
            Uuid::now_v7(),
            "client-desktop",
            &secret_task.task_id,
            TaskStatus::Completed,
            None,
            1_760_000_000_220,
        ),
        task_mgr.transition_task_status(
            Uuid::now_v7(),
            "client-ios",
            &secret_task.task_id,
            TaskStatus::Cancelled,
            Some("remote cancel".into()),
            1_760_000_000_221,
        ),
    );
    assert_eq!(usize::from(t_comp.is_ok()) + usize::from(t_canc.is_ok()), 1);
    let final_task = store
        .get_task(&secret_task.task_id)
        .await
        .expect("get task")
        .expect("exists");
    assert!(matches!(
        final_task.status,
        TaskStatus::Completed | TaskStatus::Cancelled
    ));

    // 5. Failed main_dir task revival blocked with WORKSPACE_MAIN_DIR_BUSY when another main_dir writer is active
    let t1 = match task_mgr
        .handle_command(
            make_cmd(
                "host-mac-hard",
                "client-desktop",
                ClientCommand::CreateTask {
                    project_id: project_id.clone(),
                    title: "Main writer 1".into(),
                    work_mode: WorkMode::MainDir,
                    base_branch: None,
                    triple: default_claude_triple(),
                    channel_id: None,
                    permission_level: Some(PermissionLevel::Supervised),
                    team_template_id: None,
                },
            ),
            1_760_000_000_230,
        )
        .await
        .expect("t1")
    {
        TaskCommandOutcome::TaskCreated { task, .. } => task,
        other => panic!("unexpected: {other:?}"),
    };
    task_mgr
        .transition_task_status(
            Uuid::now_v7(),
            "client-desktop",
            &t1.task_id,
            TaskStatus::Failed,
            Some("transient error".into()),
            1_760_000_000_235,
        )
        .await
        .expect("t1 fail");

    let _t2 = task_mgr
        .handle_command(
            make_cmd(
                "host-mac-hard",
                "client-ios",
                ClientCommand::CreateTask {
                    project_id: project_id.clone(),
                    title: "Main writer 2".into(),
                    work_mode: WorkMode::MainDir,
                    base_branch: None,
                    triple: default_claude_triple(),
                    channel_id: None,
                    permission_level: Some(PermissionLevel::Supervised),
                    team_template_id: None,
                },
            ),
            1_760_000_000_240,
        )
        .await
        .expect("t2 acquires main_dir after t1 failed");

    let revive_err = task_mgr
        .transition_task_status(
            Uuid::now_v7(),
            "client-desktop",
            &t1.task_id,
            TaskStatus::Running,
            None,
            1_760_000_000_245,
        )
        .await
        .unwrap_err();
    assert_eq!(revive_err.code, ErrorCode::WorkspaceMainDirBusy);

    // 6. ReplicaStore ignores late TurnStarted arriving after terminal Completed/Cancelled
    let replica = SqliteClientReplicaStore::open_in_memory().expect("replica");
    let replayed = store.replay_since(0, 200).await.expect("replay");
    let max_seq = replayed.last().map(|e| e.event_seq).unwrap_or(0);
    replica
        .apply_replica_batch("host-mac-hard", replayed)
        .await
        .expect("apply");
    let late_turn = EventEnvelope {
        host_id: "host-mac-hard".into(),
        event_seq: max_seq + 1,
        project_id: Some(project_id.clone()),
        task_id: Some(secret_task.task_id.clone()),
        session_id: None,
        ts_ms: 1_760_000_000_999,
        causality_cmd_id: None,
        event: DomainEvent::TurnStarted {
            turn_seq: 99,
            role: RoleSlot::Implementer,
            triple: default_claude_triple(),
            prompt: "late event".into(),
            mentions: Vec::new(),
            asset_hashes: Vec::new(),
            missing_mentions: Vec::new(),
        },
    };
    replica
        .apply_replica_batch("host-mac-hard", vec![late_turn])
        .await
        .expect("apply late turn");
    let rep_after = replica
        .get_task("host-mac-hard", &secret_task.task_id)
        .await
        .expect("get")
        .expect("exists");
    assert_eq!(
        rep_after.status, final_task.status,
        "late TurnStarted must never resurrect terminal task"
    );

    drop(task_mgr);
    drop(proj_mgr);
    drop(store);
    let _ = std::fs::remove_dir_all(&tmp);
}
