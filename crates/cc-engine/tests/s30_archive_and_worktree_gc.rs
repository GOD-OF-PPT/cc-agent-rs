//! Vertical integration tests for `S-30` (ArchiveTask, Offline Guard, Dirty-Protected Worktree GC,
//! Private Checkpoint Ref Pruning & TOCTOU Protection).

use cc_adapters::{MockScenarioId, ScriptedMockHarness};
use cc_db::{
    ClientReplicaStore, HostMutation, HostStore, SqliteClientReplicaStore, SqliteHostStore,
    StoredTaskAssetRecord,
};
use cc_engine::{
    CausalityVerdict, CausalityWorldSnapshot, MinimalTaskStreamPump, StreamCommandOutcome,
    capture_pre_turn_tree, create_isolated_worktree, evaluate_stale_causality,
    is_safe_worktree_gc_path, sanitize_checkpoint_task_id,
};
use cc_protocol::{
    AssetState, ClientCommand, ClientCommandEnvelope, DomainEvent, EffortLevel, ErrorCode,
    ExecutorTriple, HarnessKind, OfflineSkipReason, PermissionLevel, TaskDetail, TaskStatus,
    WorkMode,
};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use uuid::Uuid;

fn make_temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cc-agent-s30-{tag}-{}", Uuid::now_v7()));
    std::fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

fn run_git(dir: &Path, args: &[&str]) -> String {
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
        "git {:?} in {} failed: {}",
        args,
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn init_git_repo(repo_dir: &Path) {
    std::fs::create_dir_all(repo_dir).expect("create repo dir");
    run_git(repo_dir, &["init", "-b", "main"]);
    run_git(repo_dir, &["config", "user.name", "CC Agent Test"]);
    run_git(repo_dir, &["config", "user.email", "test@cc-agent.local"]);
    std::fs::write(repo_dir.join("README.md"), "# S-30 Repo\n").expect("write README");
    run_git(repo_dir, &["add", "."]);
    run_git(repo_dir, &["commit", "-m", "initial commit"]);
}

fn default_triple() -> ExecutorTriple {
    ExecutorTriple {
        harness: HarnessKind::Claude,
        model_id: "claude-sonnet-4-6".to_owned(),
        effort: EffortLevel::High,
    }
}

fn cmd_envelope(host_id: &str, cmd_id: Uuid, command: ClientCommand) -> ClientCommandEnvelope {
    ClientCommandEnvelope {
        host_id: host_id.to_owned(),
        client_cmd_id: cmd_id,
        client_pubkey_hex: "client-s30-pub".to_owned(),
        issued_at_ms: 1_760_000_000_000,
        ed25519_sig_hex: Some("00".repeat(64)),
        command,
    }
}

async fn seed_project(store: &SqliteHostStore, project_id: &str, repo_path: &Path) {
    let repo_str = repo_path.to_string_lossy().into_owned();
    let project = cc_protocol::ProjectSummary {
        project_id: project_id.to_owned(),
        name: "S30 Project".to_owned(),
        repo_path: repo_str.clone(),
        github_repo: None,
        default_branch: "main".to_owned(),
        safe_commands: vec![],
        deploy_command: None,
        max_concurrent: 3,
        fallback_chain: vec![],
        created_at_ms: 1_760_000_000_000,
    };
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "client-s30-pub",
            HostMutation::RegisterProject {
                project_id: project_id.to_owned(),
                name: "S30 Project".to_owned(),
                repo_path: repo_str,
                github_repo: None,
                default_branch: "main".to_owned(),
                fallback_chain: vec![],
                created_at_ms: 1_760_000_000_000,
                event: DomainEvent::ProjectRegistered { project },
            },
        )
        .await
        .expect("register project");
}

#[allow(clippy::too_many_arguments)]
async fn seed_task(
    store: &SqliteHostStore,
    host_id: &str,
    project_id: &str,
    task_id: &str,
    title: &str,
    status: TaskStatus,
    work_mode: WorkMode,
    branch_name: Option<String>,
    worktree_path: Option<String>,
) {
    let detail = TaskDetail {
        host_id: host_id.to_owned(),
        task_id: task_id.to_owned(),
        project_id: project_id.to_owned(),
        title: title.to_owned(),
        work_mode,
        branch_name: branch_name.clone(),
        base_branch: Some("main".to_owned()),
        worktree_path: worktree_path.clone(),
        status,
        last_turn_seq: 1,
        permission_level: PermissionLevel::Supervised,
        default_triple: default_triple(),
        channel_id: Some("default".to_owned()),
        disposal_policy: cc_protocol::DisposalPolicy::CreatePr,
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
        created_at_ms: 1_760_000_000_100,
        updated_at_ms: 1_760_000_000_100,
    };
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "client-s30-pub",
            HostMutation::CreateTask {
                task_id: task_id.to_owned(),
                project_id: project_id.to_owned(),
                title: title.to_owned(),
                work_mode,
                branch_name,
                base_branch: Some("main".to_owned()),
                worktree_path,
                status,
                permission_level: PermissionLevel::Supervised,
                default_triple: default_triple(),
                channel_id: Some("default".to_owned()),
                team_template_json: None,
                created_at_ms: 1_760_000_000_100,
                event: DomainEvent::TaskCreated { task: detail },
            },
        )
        .await
        .expect("create task");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn s30_archive_task_reversible_preserves_event_log_and_guards_active() {
    let temp = make_temp_dir("archive");
    let repo_dir = temp.join("repo");
    init_git_repo(&repo_dir);

    let host_id = "host-s30-archive";
    let store = Arc::new(SqliteHostStore::open_in_memory(host_id).expect("open host store"));
    let adapter = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Claude,
        MockScenarioId::HappyStream,
    ));
    let pump = MinimalTaskStreamPump::new(host_id, Arc::clone(&store), adapter);

    seed_project(&store, "proj-1", &repo_dir).await;
    seed_task(
        &store,
        host_id,
        "proj-1",
        "task-running",
        "Active Running Task",
        TaskStatus::Running,
        WorkMode::Worktree,
        Some("cc/running-1".to_owned()),
        None,
    )
    .await;
    seed_task(
        &store,
        host_id,
        "proj-1",
        "task-done",
        "Completed Task",
        TaskStatus::Completed,
        WorkMode::Worktree,
        Some("cc/done-1".to_owned()),
        None,
    )
    .await;
    seed_task(
        &store,
        host_id,
        "proj-1",
        "task-failed",
        "Failed Concluded Task",
        TaskStatus::Failed,
        WorkMode::Worktree,
        Some("cc/failed-1".to_owned()),
        None,
    )
    .await;

    // 1. Offline Stale Causality Guard rejects archiving active non-terminal tasks with `TaskNotTerminal`
    let world = CausalityWorldSnapshot::from_host_store(store.as_ref())
        .await
        .expect("load causality world");
    assert_eq!(
        evaluate_stale_causality(
            &ClientCommand::ArchiveTask {
                task_id: "task-running".to_owned(),
                archive: true,
            },
            &world,
        ),
        CausalityVerdict::Stale {
            reason: OfflineSkipReason::TaskNotTerminal,
            restored_draft: None,
            task_id: Some("task-running".to_owned()),
        }
    );
    assert_eq!(
        evaluate_stale_causality(
            &ClientCommand::ArchiveTask {
                task_id: "task-done".to_owned(),
                archive: true,
            },
            &world,
        ),
        CausalityVerdict::Fresh
    );
    assert_eq!(
        evaluate_stale_causality(
            &ClientCommand::ArchiveTask {
                task_id: "task-failed".to_owned(),
                archive: true,
            },
            &world,
        ),
        CausalityVerdict::Fresh
    );

    // 2. Online ArchiveTask against active task returns `TASK_NOT_TERMINAL_FOR_ARCHIVE`
    let err = pump
        .handle_command(
            cmd_envelope(
                host_id,
                Uuid::now_v7(),
                ClientCommand::ArchiveTask {
                    task_id: "task-running".to_owned(),
                    archive: true,
                },
            ),
            1_760_000_010_000,
        )
        .await
        .expect_err("archiving running task must fail");
    assert_eq!(err.code, ErrorCode::TaskNotTerminalForArchive);

    let events_before = store.replay_since(0, 200).await.expect("replay before");
    let count_before = events_before.len();

    // 3. Archive completed task + idempotency + zero event_log deletion
    let arch_cmd_id = Uuid::now_v7();
    let out = pump
        .handle_command(
            cmd_envelope(
                host_id,
                arch_cmd_id,
                ClientCommand::ArchiveTask {
                    task_id: "task-done".to_owned(),
                    archive: true,
                },
            ),
            1_760_000_020_000,
        )
        .await
        .expect("archive completed task");
    let first_seq = match out {
        StreamCommandOutcome::TaskArchived {
            task_id,
            archived: true,
            archived_at_ms: Some(1_760_000_020_000),
            event_seq,
        } => {
            assert_eq!(task_id, "task-done");
            event_seq
        }
        other => panic!("expected TaskArchived, got {other:?}"),
    };

    // Duplicate cmd_id converges cleanly without appending duplicate event
    let dup = pump
        .handle_command(
            cmd_envelope(
                host_id,
                arch_cmd_id,
                ClientCommand::ArchiveTask {
                    task_id: "task-done".to_owned(),
                    archive: true,
                },
            ),
            1_760_000_020_001,
        )
        .await
        .expect("duplicate archive");
    assert_eq!(
        dup,
        StreamCommandOutcome::DuplicateIgnored {
            result_seq: first_seq
        }
    );

    // Archive Failed task also succeeds (`S-30` §一 #2)
    let fail_arch = pump
        .handle_command(
            cmd_envelope(
                host_id,
                Uuid::now_v7(),
                ClientCommand::ArchiveTask {
                    task_id: "task-failed".to_owned(),
                    archive: true,
                },
            ),
            1_760_000_025_000,
        )
        .await
        .expect("archive failed task");
    assert!(matches!(
        fail_arch,
        StreamCommandOutcome::TaskArchived {
            archived: true,
            archived_at_ms: Some(1_760_000_025_000),
            ..
        }
    ));

    let done_row = store
        .get_task("task-done")
        .await
        .expect("get done")
        .expect("task exists");
    assert_eq!(done_row.archived_at_ms, Some(1_760_000_020_000));

    // Verify ClientReplicaStore projects `archived_at_ms` accurately
    let all_events = store.replay_since(0, 200).await.expect("replay after");
    assert_eq!(all_events.len(), count_before + 2);
    let replica = SqliteClientReplicaStore::open_in_memory().expect("open replica");
    replica
        .apply_replica_batch(host_id, all_events.clone())
        .await
        .expect("ingest events");
    let rep_done = replica
        .list_tasks(host_id, None)
        .await
        .expect("replica list tasks")
        .into_iter()
        .find(|t| t.task_id == "task-done")
        .expect("replica task-done");
    assert_eq!(rep_done.archived_at_ms, Some(1_760_000_020_000));

    // 4. Unarchive (`archive: false`) restores archived_at_ms = None while preserving event_log
    let unarch = pump
        .handle_command(
            cmd_envelope(
                host_id,
                Uuid::now_v7(),
                ClientCommand::ArchiveTask {
                    task_id: "task-done".to_owned(),
                    archive: false,
                },
            ),
            1_760_000_030_000,
        )
        .await
        .expect("unarchive task");
    assert!(matches!(
        unarch,
        StreamCommandOutcome::TaskArchived {
            archived: false,
            archived_at_ms: None,
            ..
        }
    ));
    let done_after_unarch = store
        .get_task("task-done")
        .await
        .expect("get done after unarch")
        .expect("task exists");
    assert_eq!(done_after_unarch.archived_at_ms, None);

    let events_final = store.replay_since(0, 200).await.expect("replay final");
    assert_eq!(
        events_final.len(),
        count_before + 3,
        "archive/unarchive must NEVER delete event_log rows"
    );

    let _ = std::fs::remove_dir_all(&temp);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn s30_worktree_gc_dirty_protection_checkpoint_prune_toctou_and_force_dirty() {
    let temp = make_temp_dir("gc");
    let repo_dir = temp.join("repo");
    let wt_root = temp.join("worktrees");
    init_git_repo(&repo_dir);
    std::fs::create_dir_all(&wt_root).expect("create wt root");

    let git_bin = PathBuf::from("git");
    assert!(!is_safe_worktree_gc_path(&repo_dir, &repo_dir));
    assert!(!is_safe_worktree_gc_path(&repo_dir, &repo_dir.join("sub")));
    assert!(is_safe_worktree_gc_path(&repo_dir, &wt_root.join("clean-1")));

    let host_id = "host-s30-gc";
    let store = Arc::new(SqliteHostStore::open_in_memory(host_id).expect("open host store"));
    let adapter = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Claude,
        MockScenarioId::HappyStream,
    ));
    let pump = MinimalTaskStreamPump::new(host_id, Arc::clone(&store), adapter);
    seed_project(&store, "proj-gc", &repo_dir).await;

    // Provision 5 isolated worktrees: 2 clean, 1 uncommitted dirty, 1 unpushed commit dirty, 1 active running
    let wt_clean_1 = wt_root.join("wt-clean-1");
    let wt_clean_2 = wt_root.join("wt-clean-2");
    let wt_dirty_uncommitted = wt_root.join("wt-dirty-uncommitted");
    let wt_dirty_unpushed = wt_root.join("wt-dirty-unpushed");
    let wt_running = wt_root.join("wt-running");

    for (wt_path, branch) in [
        (&wt_clean_1, "cc/clean-1"),
        (&wt_clean_2, "cc/clean-2"),
        (&wt_dirty_uncommitted, "cc/dirty-uncommitted"),
        (&wt_dirty_unpushed, "cc/dirty-unpushed"),
        (&wt_running, "cc/running-active"),
    ] {
        create_isolated_worktree(&git_bin, &repo_dir, wt_path, branch, "main", Some(host_id))
            .await
            .expect("create worktree");
    }

    // Add large assets inside `.agents/task/assets/` and private Git checkpoint refs for clean-1 & clean-2
    let asset_bytes_1 = vec![0xABu8; 24_576];
    std::fs::write(
        wt_clean_1.join(".agents/task/assets/mockup-1.png"),
        &asset_bytes_1,
    )
    .expect("write clean-1 asset");
    let asset_bytes_2 = vec![0xCDu8; 16_384];
    std::fs::write(
        wt_clean_2.join(".agents/task/assets/mockup-2.png"),
        &asset_bytes_2,
    )
    .expect("write clean-2 asset");

    capture_pre_turn_tree(&git_bin, &wt_clean_1, "task-clean-1", 1, Some(host_id))
        .await
        .expect("capture clean-1 checkpoint");
    capture_pre_turn_tree(&git_bin, &wt_clean_2, "task-clean-2", 1, Some(host_id))
        .await
        .expect("capture clean-2 checkpoint");

    // Verify private checkpoint refs exist before GC
    let safe_clean_1 = sanitize_checkpoint_task_id("task-clean-1");
    let refs_before = run_git(
        &repo_dir,
        &[
            "for-each-ref",
            &format!("refs/cc-agent/checkpoints/{safe_clean_1}/"),
        ],
    );
    assert!(
        !refs_before.is_empty(),
        "checkpoint ref must exist prior to GC"
    );

    // Dirty #1: uncommitted local edit
    std::fs::write(
        wt_dirty_uncommitted.join("uncommitted_draft.rs"),
        "pub fn unsaved() {}\n",
    )
    .expect("write uncommitted draft");

    // Dirty #2: local commit NOT merged into `main` and NOT pushed
    std::fs::write(
        wt_dirty_unpushed.join("unpushed_feature.rs"),
        "pub fn unpushed() {}\n",
    )
    .expect("write unpushed feature");
    run_git(&wt_dirty_unpushed, &["add", "unpushed_feature.rs"]);
    run_git(&wt_dirty_unpushed, &["commit", "-m", "feat: unpushed work"]);

    // Seed tasks into HostStore
    seed_task(
        &store,
        host_id,
        "proj-gc",
        "task-clean-1",
        "Clean Merged Feature",
        TaskStatus::Completed,
        WorkMode::Worktree,
        Some("cc/clean-1".to_owned()),
        Some(wt_clean_1.to_string_lossy().into_owned()),
    )
    .await;
    seed_task(
        &store,
        host_id,
        "proj-gc",
        "task-clean-2",
        "Clean Cancelled Experiment",
        TaskStatus::Cancelled,
        WorkMode::Worktree,
        Some("cc/clean-2".to_owned()),
        Some(wt_clean_2.to_string_lossy().into_owned()),
    )
    .await;
    seed_task(
        &store,
        host_id,
        "proj-gc",
        "task-dirty-uncommitted",
        "Dirty Uncommitted WIP",
        TaskStatus::Completed,
        WorkMode::Worktree,
        Some("cc/dirty-uncommitted".to_owned()),
        Some(wt_dirty_uncommitted.to_string_lossy().into_owned()),
    )
    .await;
    seed_task(
        &store,
        host_id,
        "proj-gc",
        "task-dirty-unpushed",
        "Dirty Unpushed Branch",
        TaskStatus::Failed,
        WorkMode::Worktree,
        Some("cc/dirty-unpushed".to_owned()),
        Some(wt_dirty_unpushed.to_string_lossy().into_owned()),
    )
    .await;
    seed_task(
        &store,
        host_id,
        "proj-gc",
        "task-running",
        "Active Running Worktree",
        TaskStatus::Running,
        WorkMode::Worktree,
        Some("cc/running-active".to_owned()),
        Some(wt_running.to_string_lossy().into_owned()),
    )
    .await;

    // Seed asset metadata rows to verify DB cleanup on GC
    store
        .upsert_task_asset(StoredTaskAssetRecord {
            task_id: "task-clean-1".to_owned(),
            blake3_hex: "a".repeat(64),
            kind: "image".to_owned(),
            mime: "image/png".to_owned(),
            rel_path: ".agents/task/assets/mockup-1.png".to_owned(),
            byte_len: asset_bytes_1.len() as u64,
            width: Some(1280),
            height: Some(720),
            state: AssetState::Ready,
            created_at_ms: 1_760_000_000_200,
        })
        .await
        .expect("seed clean-1 asset row");

    // 1. Preview excludes active `task-running`, classifies 2 clean vs 2 dirty, computes asset_bytes
    let preview = pump.preview_worktree_gc().await.expect("preview gc");
    assert_eq!(preview.len(), 4, "active running task must be excluded");
    assert!(preview.iter().all(|c| c.task_id != "task-running"));

    let clean_preview: Vec<_> = preview.iter().filter(|c| !c.dirty_protected).collect();
    let dirty_preview: Vec<_> = preview.iter().filter(|c| c.dirty_protected).collect();
    assert_eq!(clean_preview.len(), 2);
    assert_eq!(dirty_preview.len(), 2);
    // Safe items sorted before dirty items
    assert!(!preview[0].dirty_protected);
    assert!(!preview[1].dirty_protected);
    assert!(preview[2].dirty_protected);
    assert!(preview[3].dirty_protected);

    let c1 = clean_preview
        .iter()
        .find(|c| c.task_id == "task-clean-1")
        .expect("clean-1 candidate");
    assert!(c1.asset_bytes >= asset_bytes_1.len() as u64);
    assert!(c1.approx_bytes >= c1.asset_bytes);
    assert_eq!(c1.dirty_reason, None);

    for d in &dirty_preview {
        assert!(
            d.dirty_reason.as_deref().is_some_and(|r| !r.is_empty()),
            "dirty candidate {} must explain dirty reason",
            d.task_id
        );
    }

    // 2. Attempting GC on active task fails hard with `TASK_NOT_TERMINAL_FOR_ARCHIVE`
    let active_err = pump
        .handle_command(
            cmd_envelope(
                host_id,
                Uuid::now_v7(),
                ClientCommand::ExecuteWorktreeGc {
                    task_ids: vec!["task-running".to_owned()],
                    force_dirty: false,
                },
            ),
            1_760_000_100_000,
        )
        .await
        .expect_err("active task GC must fail");
    assert_eq!(active_err.code, ErrorCode::TaskNotTerminalForArchive);
    assert!(wt_running.exists(), "active worktree must stay untouched");

    // 3. Batch safe GC (`force_dirty: false`) cleans ONLY 2 clean worktrees, prunes checkpoint refs,
    //    leaves BOTH dirty worktrees 100% intact, and preserves `event_log`!
    let events_before_gc = store.replay_since(0, 500).await.expect("replay before gc").len();
    let batch_out = pump
        .handle_command(
            cmd_envelope(
                host_id,
                Uuid::now_v7(),
                ClientCommand::ExecuteWorktreeGc {
                    task_ids: vec![
                        "task-clean-1".to_owned(),
                        "task-clean-2".to_owned(),
                        "task-dirty-uncommitted".to_owned(),
                        "task-dirty-unpushed".to_owned(),
                    ],
                    force_dirty: false,
                },
            ),
            1_760_000_110_000,
        )
        .await
        .expect("batch safe gc");

    match batch_out {
        StreamCommandOutcome::WorktreeGcExecuted {
            cleaned_task_ids,
            skipped_dirty_task_ids,
            freed_bytes,
            ..
        } => {
            assert_eq!(cleaned_task_ids, vec!["task-clean-1", "task-clean-2"]);
            assert_eq!(
                skipped_dirty_task_ids,
                vec!["task-dirty-uncommitted", "task-dirty-unpushed"]
            );
            assert!(
                freed_bytes >= (asset_bytes_1.len() + asset_bytes_2.len()) as u64,
                "freed_bytes={freed_bytes} should include cleaned assets"
            );
        }
        other => panic!("expected WorktreeGcExecuted, got {other:?}"),
    }

    assert!(!wt_clean_1.exists(), "clean-1 worktree dir must be removed");
    assert!(!wt_clean_2.exists(), "clean-2 worktree dir must be removed");
    assert!(
        wt_dirty_uncommitted.join("uncommitted_draft.rs").exists(),
        "dirty uncommitted file must be 100% preserved"
    );
    assert!(
        wt_dirty_unpushed.join("unpushed_feature.rs").exists(),
        "dirty unpushed branch dir must be 100% preserved"
    );

    let refs_after = run_git(
        &repo_dir,
        &[
            "for-each-ref",
            &format!("refs/cc-agent/checkpoints/{safe_clean_1}/"),
        ],
    );
    assert!(
        refs_after.is_empty(),
        "private checkpoint namespace for cleaned task must be pruned"
    );

    let clean_1_row = store
        .get_task("task-clean-1")
        .await
        .expect("get clean-1")
        .expect("task row preserved");
    assert_eq!(clean_1_row.worktree_path, None);
    assert!(
        store
            .list_task_assets("task-clean-1")
            .await
            .expect("list assets")
            .is_empty()
    );
    let events_after_gc = store.replay_since(0, 500).await.expect("replay after gc").len();
    assert_eq!(
        events_after_gc,
        events_before_gc + 1,
        "Worktree GC must NEVER delete event_log rows"
    );

    // 4. TOCTOU Protection (`S-30` §四 4.2): clean at preview time -> external IDE modifies file ->
    //    `ExecuteWorktreeGc(force_dirty: false)` rejects with `WORKTREE_DIRTY_PROTECTED`!
    let wt_toctou = wt_root.join("wt-toctou");
    create_isolated_worktree(
        &git_bin,
        &repo_dir,
        &wt_toctou,
        "cc/toctou-race",
        "main",
        Some(host_id),
    )
    .await
    .expect("create toctou wt");
    seed_task(
        &store,
        host_id,
        "proj-gc",
        "task-toctou",
        "TOCTOU Race Worktree",
        TaskStatus::Completed,
        WorkMode::Worktree,
        Some("cc/toctou-race".to_owned()),
        Some(wt_toctou.to_string_lossy().into_owned()),
    )
    .await;

    let pre_toctou = pump.preview_worktree_gc().await.expect("preview toctou");
    let toctou_cand = pre_toctou
        .iter()
        .find(|c| c.task_id == "task-toctou")
        .expect("toctou candidate");
    assert!(!toctou_cand.dirty_protected, "initially clean at preview time");

    // Simulate external IDE writing unsaved code before user clicks Clean
    std::fs::write(
        wt_toctou.join("ide_unsaved.rs"),
        "pub fn valuable_change() {}\n",
    )
    .expect("simulate external IDE write");

    let toctou_err = pump
        .handle_command(
            cmd_envelope(
                host_id,
                Uuid::now_v7(),
                ClientCommand::ExecuteWorktreeGc {
                    task_ids: vec!["task-toctou".to_owned()],
                    force_dirty: false,
                },
            ),
            1_760_000_120_000,
        )
        .await
        .expect_err("TOCTOU dirty worktree must be rejected");
    assert_eq!(toctou_err.code, ErrorCode::WorktreeDirtyProtected);
    assert!(
        wt_toctou.join("ide_unsaved.rs").exists(),
        "TOCTOU external IDE edit must remain intact on disk"
    );

    // 5. Explicit single-row `force_dirty: true` (after Arm-to-Confirm) + idempotency + Replica projection
    let force_cmd_id = Uuid::now_v7();
    let force_out = pump
        .handle_command(
            cmd_envelope(
                host_id,
                force_cmd_id,
                ClientCommand::ExecuteWorktreeGc {
                    task_ids: vec!["task-dirty-uncommitted".to_owned()],
                    force_dirty: true,
                },
            ),
            1_760_000_130_000,
        )
        .await
        .expect("explicit force_dirty gc");
    let force_seq = match force_out {
        StreamCommandOutcome::WorktreeGcExecuted {
            cleaned_task_ids,
            skipped_dirty_task_ids,
            freed_bytes,
            event_seq,
        } => {
            assert_eq!(cleaned_task_ids, vec!["task-dirty-uncommitted"]);
            assert!(skipped_dirty_task_ids.is_empty());
            assert!(freed_bytes > 0);
            event_seq
        }
        other => panic!("expected WorktreeGcExecuted, got {other:?}"),
    };
    assert!(
        !wt_dirty_uncommitted.exists(),
        "explicit force_dirty must remove target worktree"
    );

    let force_dup = pump
        .handle_command(
            cmd_envelope(
                host_id,
                force_cmd_id,
                ClientCommand::ExecuteWorktreeGc {
                    task_ids: vec!["task-dirty-uncommitted".to_owned()],
                    force_dirty: true,
                },
            ),
            1_760_000_130_001,
        )
        .await
        .expect("duplicate force_dirty gc");
    assert_eq!(
        force_dup,
        StreamCommandOutcome::DuplicateIgnored {
            result_seq: force_seq
        }
    );

    // Verify ClientReplicaStore folds WorktreeGcExecuted cleanly
    let all_events = store.replay_since(0, 500).await.expect("replay all");
    let replica = SqliteClientReplicaStore::open_in_memory().expect("open replica");
    replica
        .apply_replica_batch(host_id, all_events)
        .await
        .expect("ingest all");
    let rep_tasks = replica
        .list_tasks(host_id, None)
        .await
        .expect("replica list tasks");
    let rep_clean = rep_tasks
        .iter()
        .find(|t| t.task_id == "task-clean-1")
        .expect("rep clean-1");
    assert_eq!(rep_clean.worktree_path, None);
    let rep_unpushed = rep_tasks
        .iter()
        .find(|t| t.task_id == "task-dirty-unpushed")
        .expect("rep unpushed");
    assert!(
        rep_unpushed.worktree_path.is_some(),
        "uncleaned dirty task must retain worktree_path in replica"
    );

    let _ = std::fs::remove_dir_all(&temp);
}
