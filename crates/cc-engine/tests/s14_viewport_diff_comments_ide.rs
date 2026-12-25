//! `S-14` Vertical TDD Suite (`SR-08` < 20 ms 10k-line Diff, `notify 8.2.0` dirty cache,
//! binary/lockfile auto-collapse, inline review comments batch rework, and External IDE launcher).

use cc_adapters::{MockScenarioId, ScriptedMockHarness};
use cc_db::{HostMutation, HostStore, SqliteHostStore};
use cc_engine::{
    ExternalIdeKind, ExternalIdeLauncher, ExternalIdeOpenRequest, MinimalTaskStreamPump,
    ScriptedExternalIdeLauncher, StreamCommandOutcome, WorkspaceInspector,
    format_diff_comments_rework_prompt, is_collapsed_by_default_filename,
    validate_safe_worktree_rel_path,
};
use cc_protocol::{
    ClientCommand, ClientCommandEnvelope, DiffSide, DiffSyntaxSpan, DisposalPolicy, DomainEvent,
    EffortLevel, ErrorCode, ExecutorTriple, HarnessKind, PermissionLevel, ProjectSummary,
    SyntaxTokenKind, TaskDetail, TaskStatus, WorkMode,
};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use uuid::Uuid;

fn unique_temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "cc-agent-s14-{label}-{}-{}",
        std::process::id(),
        Uuid::now_v7()
    ));
    std::fs::create_dir_all(&dir).expect("mkdir temp dir");
    dir
}

fn run_git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

fn init_git_repo_with_commit(dir: &Path) {
    run_git(dir, &["init", "-b", "main"]);
    run_git(dir, &["config", "user.email", "test@cc-agent-rs.local"]);
    run_git(dir, &["config", "user.name", "CC Agent Test"]);
    std::fs::create_dir_all(dir.join("src")).expect("mkdir src");
    std::fs::write(
        dir.join("src/lib.rs"),
        "pub fn greet(name: &str) -> String {\n    format!(\"hello {name}\")\n}\n",
    )
    .expect("write lib.rs");
    std::fs::write(dir.join("Cargo.lock"), "# lock v1\nversion = 4\n").expect("write Cargo.lock");
    run_git(dir, &["add", "."]);
    run_git(dir, &["commit", "-m", "initial commit"]);
}

async fn setup_store_and_task(tmp: &Path, repo: &Path) -> (Arc<SqliteHostStore>, String) {
    let store = Arc::new(
        SqliteHostStore::open_file(tmp.join("host.db"), "host-mac-s14").expect("open store"),
    );
    let now_ms = 1_760_000_100_000i64;
    let project_id = "proj-s14".to_owned();
    let task_id = "task-s14".to_owned();
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "pk-desktop",
            HostMutation::RegisterProject {
                project_id: project_id.clone(),
                name: "cc-agent-rs".to_owned(),
                repo_path: repo.to_string_lossy().into_owned(),
                github_repo: None,
                default_branch: "main".to_owned(),
                fallback_chain: Vec::new(),
                created_at_ms: now_ms,
                event: DomainEvent::ProjectRegistered {
                    project: ProjectSummary {
                        project_id: project_id.clone(),
                        name: "cc-agent-rs".to_owned(),
                        repo_path: repo.to_string_lossy().into_owned(),
                        github_repo: None,
                        default_branch: "main".to_owned(),
                        safe_commands: vec![],
                        deploy_command: None,
                        max_concurrent: 4,
                        fallback_chain: vec![],
                        created_at_ms: now_ms,
                    },
                },
            },
        )
        .await
        .expect("register project");

    let triple = ExecutorTriple {
        harness: HarnessKind::Claude,
        model_id: "claude-sonnet-4-6".to_owned(),
        effort: EffortLevel::High,
    };
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "pk-desktop",
            HostMutation::CreateTask {
                task_id: task_id.clone(),
                project_id: project_id.clone(),
                title: "S-14 Diff Review".to_owned(),
                work_mode: WorkMode::Worktree,
                branch_name: Some("cc/s14".to_owned()),
                base_branch: Some("main".to_owned()),
                worktree_path: Some(repo.to_string_lossy().into_owned()),
                status: TaskStatus::Running,
                permission_level: PermissionLevel::Supervised,
                default_triple: triple.clone(),
                channel_id: None,
                team_template_json: None,
                created_at_ms: now_ms,
                event: DomainEvent::TaskCreated {
                    task: TaskDetail {
                        host_id: "host-mac-s14".to_owned(),
                        task_id: task_id.clone(),
                        project_id,
                        title: "S-14 Diff Review".to_owned(),
                        work_mode: WorkMode::Worktree,
                        status: TaskStatus::Running,
                        last_turn_seq: 0,
                        permission_level: PermissionLevel::Supervised,
                        default_triple: triple,
                        channel_id: None,
                        disposal_policy: DisposalPolicy::KeepWorktree,
                        branch_name: Some("cc/s14".to_owned()),
                        base_branch: Some("main".to_owned()),
                        worktree_path: Some(repo.to_string_lossy().into_owned()),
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
                        created_at_ms: now_ms,
                        updated_at_ms: now_ms,
                    },
                },
            },
        )
        .await
        .expect("create task");
    (store, task_id)
}

#[test]
fn s14_sr08_10k_line_imara_diff_and_warmed_syntect_stage1_viewport_fast() {
    let inspector = WorkspaceInspector::new();
    inspector.wait_until_syntax_warm();

    let mut before = String::with_capacity(10_000 * 58);
    let mut after = String::with_capacity(10_000 * 60);
    for i in 0..10_000usize {
        let base = format!(
            "pub fn process_task_event_{i:05}(seq: u64, host: &str) -> usize {{ (seq as usize) ^ host.len() }}\n"
        );
        before.push_str(&base);
        if i % 333 == 10 {
            after.push_str(&format!(
                "pub fn process_task_event_{i:05}(seq: u64, host: &str, fast: bool) -> usize {{\n"
            ));
            after.push_str("    let factor = if fast { 2 } else { 1 }; // tuned\n");
            after.push_str("    ((seq as usize) ^ host.len()) * factor\n}\n");
        } else if i % 500 == 250 {
            // deleted line
        } else {
            after.push_str(&base);
        }
    }

    let t0 = Instant::now();
    let vp = inspector.compute_viewport_from_texts(
        "crates/cc-engine/src/workspace_inspector.rs",
        &before,
        &after,
        0,
        80,
    );
    let elapsed = t0.elapsed();

    assert_eq!(vp.start_line, 0);
    assert_eq!(vp.lines.len(), 80);
    assert!(vp.total_lines > 200);
    assert_eq!(vp.old_line_numbers.len(), 80);
    assert_eq!(vp.new_line_numbers.len(), 80);

    let tokens_json = vp
        .highlighted_tokens_json
        .as_deref()
        .expect("Stage-1 syntect tokens present");
    let spans: Vec<Vec<DiffSyntaxSpan>> =
        serde_json::from_str(tokens_json).expect("valid typed spans");
    assert_eq!(spans.len(), 80);
    assert!(
        spans
            .iter()
            .flatten()
            .any(|s| s.token == SyntaxTokenKind::Keyword),
        "must produce semantic keyword spans"
    );
    let budget_ms = if cfg!(debug_assertions) { 1000 } else { 20 };
    assert!(
        elapsed.as_millis() < budget_ms,
        "10k-line imara-diff + Stage-1 80-line warmed syntect exceeded {budget_ms} ms: {elapsed:?}"
    );

    // Stage-2 slice further down preserves exact old/new line numbers
    let vp2 = inspector.compute_viewport_from_texts(
        "crates/cc-engine/src/workspace_inspector.rs",
        &before,
        &after,
        80,
        80,
    );
    assert_eq!(vp2.start_line, 80);
    assert_eq!(vp2.lines.len(), 80);
    assert!(
        vp2.new_line_numbers.iter().flatten().any(|&n| n > 100),
        "Stage-2 slice must preserve exact real file line numbers"
    );
}

#[test]
fn s14_notify_dirty_cache_binary_and_lockfile_collapse_and_traversal_guard() {
    let tmp = unique_temp_dir("notify-diff");
    init_git_repo_with_commit(&tmp);

    let inspector = Arc::new(WorkspaceInspector::new());
    inspector.wait_until_syntax_warm();

    // Clean repo has 0 changed files
    let clean = inspector.list_changed_files(&tmp).expect("list clean");
    assert!(clean.is_empty(), "expected clean repo, got {clean:?}");

    let observed = Arc::new(Mutex::new(Vec::<Vec<cc_protocol::ChangedFileSummary>>::new()));
    let observed_cb = Arc::clone(&observed);
    let _watch = inspector
        .watch_worktree(&tmp, move |changed| {
            if let Ok(mut g) = observed_cb.lock() {
                g.push(changed);
            }
        })
        .expect("start notify watcher");

    // Mutate Rust file, Cargo.lock, and add binary PNG
    std::fs::write(
        tmp.join("src/lib.rs"),
        "pub fn greet(name: &str) -> String {\n    let trimmed = name.trim();\n    format!(\"hello {trimmed}!\")\n}\n",
    )
    .expect("edit lib.rs");
    std::fs::write(
        tmp.join("Cargo.lock"),
        "# lock v2\nversion = 4\n[[package]]\nname = \"notify\"\n",
    )
    .expect("edit Cargo.lock");
    std::fs::write(tmp.join("preview.png"), b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR")
        .expect("write binary png");

    // Wait briefly for notify callback (or trigger explicit refresh after dirty mark)
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if observed.lock().ok().is_some_and(|g| !g.is_empty()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(30));
    }

    // Also verify deterministic dirty-path refresh + list_changed_files
    inspector.mark_dirty_paths(
        &tmp,
        [
            "src/lib.rs".to_owned(),
            "Cargo.lock".to_owned(),
            "preview.png".to_owned(),
        ],
    );
    let changed = inspector.list_changed_files(&tmp).expect("list changed");
    assert_eq!(changed.len(), 3, "expected 3 changed files: {changed:?}");

    let lib = changed.iter().find(|f| f.rel_path == "src/lib.rs").expect("lib.rs");
    assert_eq!(lib.status, "M");
    assert!(!lib.is_binary);
    assert!(!lib.collapsed_by_default);
    assert!(lib.additions >= 2);
    assert!(lib.deletions >= 1);

    let lock = changed
        .iter()
        .find(|f| f.rel_path == "Cargo.lock")
        .expect("Cargo.lock");
    assert!(!lock.is_binary);
    assert!(lock.collapsed_by_default);
    assert!(is_collapsed_by_default_filename("apps/client/pnpm-lock.yaml"));

    let png = changed
        .iter()
        .find(|f| f.rel_path == "preview.png")
        .expect("preview.png");
    assert_eq!(png.status, "A");
    assert!(png.is_binary);
    assert!(png.collapsed_by_default);

    // Stage-1 viewport on lib.rs returns lines + tokens, while path traversal is rejected
    let vp = inspector
        .get_diff_viewport(&tmp, "src/lib.rs", 0, 80)
        .expect("viewport lib.rs");
    assert!(!vp.lines.is_empty());
    assert!(vp.highlighted_tokens_json.is_some());

    assert!(validate_safe_worktree_rel_path("../etc/passwd").is_err());
    assert!(validate_safe_worktree_rel_path("/etc/passwd").is_err());
    assert!(validate_safe_worktree_rel_path(".git/config").is_err());
    assert!(inspector.get_diff_viewport(&tmp, "../secret", 0, 80).is_err());

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn s14_inline_comments_persist_delete_and_batch_rework_triggers_turn() {
    let tmp = unique_temp_dir("comments-rework");
    let repo = tmp.join("repo");
    std::fs::create_dir_all(&repo).expect("mkdir repo");
    init_git_repo_with_commit(&repo);

    let (store, task_id) = setup_store_and_task(&tmp, &repo).await;
    let harness = Arc::new(
        ScriptedMockHarness::new(HarnessKind::Claude, MockScenarioId::InlineCommentsBatchRework)
            .with_step_delay(Duration::from_millis(5)),
    );
    let pump = MinimalTaskStreamPump::new("host-mac-s14", Arc::clone(&store), harness);
    let mut rx = pump.subscribe();

    // 1. Add 3 draft inline comments across 2 files (including one to delete)
    let c1_cmd = Uuid::now_v7();
    let out1 = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: c1_cmd,
                host_id: "host-mac-s14".to_owned(),
                client_pubkey_hex: "pk-desktop".to_owned(),
                issued_at_ms: 1_760_000_101_000,
                command: ClientCommand::AddDiffComment {
                    task_id: task_id.clone(),
                    rel_path: "src/lib.rs".to_owned(),
                    line_no: 2,
                    side: DiffSide::New,
                    body: "对空字符串输入做边界处理".to_owned(),
                },
                ed25519_sig_hex: None,
            },
            1_760_000_101_000,
        )
        .await
        .expect("add comment 1");
    let c1_id = match out1 {
        StreamCommandOutcome::DiffCommentUpdated {
            comment_id: Some(id),
            ..
        } => id,
        other => panic!("unexpected outcome: {other:?}"),
    };

    let c2_cmd = Uuid::now_v7();
    let out2 = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: c2_cmd,
                host_id: "host-mac-s14".to_owned(),
                client_pubkey_hex: "pk-iphone".to_owned(),
                issued_at_ms: 1_760_000_101_500,
                command: ClientCommand::AddDiffComment {
                    task_id: task_id.clone(),
                    rel_path: "Cargo.lock".to_owned(),
                    line_no: 4,
                    side: DiffSide::New,
                    body: "临时草稿，稍后删除".to_owned(),
                },
                ed25519_sig_hex: None,
            },
            1_760_000_101_500,
        )
        .await
        .expect("add comment 2");
    let c2_id = match out2 {
        StreamCommandOutcome::DiffCommentUpdated {
            comment_id: Some(id),
            ..
        } => id,
        other => panic!("unexpected outcome: {other:?}"),
    };

    let c3_cmd = Uuid::now_v7();
    let out3 = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: c3_cmd,
                host_id: "host-mac-s14".to_owned(),
                client_pubkey_hex: "pk-iphone".to_owned(),
                issued_at_ms: 1_760_000_102_000,
                command: ClientCommand::AddDiffComment {
                    task_id: task_id.clone(),
                    rel_path: "src/lib.rs".to_owned(),
                    line_no: 3,
                    side: DiffSide::Old,
                    body: "保留原格式日志前缀".to_owned(),
                },
                ed25519_sig_hex: None,
            },
            1_760_000_102_000,
        )
        .await
        .expect("add comment 3");
    let c3_id = match out3 {
        StreamCommandOutcome::DiffCommentUpdated {
            comment_id: Some(id),
            ..
        } => id,
        other => panic!("unexpected outcome: {other:?}"),
    };

    // 2. Delete comment 2 -> only 2 draft comments remain in SQLite
    let _ = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-mac-s14".to_owned(),
                client_pubkey_hex: "pk-desktop".to_owned(),
                issued_at_ms: 1_760_000_102_500,
                command: ClientCommand::DeleteDiffComment {
                    task_id: task_id.clone(),
                    comment_id: c2_id,
                },
                ed25519_sig_hex: None,
            },
            1_760_000_102_500,
        )
        .await
        .expect("delete comment 2");

    // 2b. Edit existing draft comment 1 via UpdateDiffComment
    let _ = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-mac-s14".to_owned(),
                client_pubkey_hex: "pk-desktop".to_owned(),
                issued_at_ms: 1_760_000_102_700,
                command: ClientCommand::UpdateDiffComment {
                    task_id: task_id.clone(),
                    comment_id: c1_id.clone(),
                    body: "对空字符串输入做边界处理并补充单测".to_owned(),
                },
                ed25519_sig_hex: None,
            },
            1_760_000_102_700,
        )
        .await
        .expect("update comment 1");

    let drafts = store.list_diff_comments(&task_id).await.expect("list drafts");
    assert_eq!(drafts.len(), 2);
    assert!(drafts.iter().all(|c| c.status == "draft"));
    assert!(drafts.iter().any(|c| c.body.contains("并补充单测")));

    let prompt_preview = format_diff_comments_rework_prompt(&drafts);
    assert!(prompt_preview.contains("src/lib.rs"));
    assert!(prompt_preview.contains("第 2 行"));
    assert!(prompt_preview.contains("第 3 行"));

    // 3. Submit batch -> both transition to `submitted` AND a structured rework Turn starts!
    let batch_out = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-mac-s14".to_owned(),
                client_pubkey_hex: "pk-desktop".to_owned(),
                issued_at_ms: 1_760_000_103_000,
                command: ClientCommand::SubmitDiffCommentsBatch {
                    task_id: task_id.clone(),
                    comment_ids: vec![c1_id.clone(), c3_id.clone()],
                },
                ed25519_sig_hex: None,
            },
            1_760_000_103_000,
        )
        .await
        .expect("submit batch");
    match batch_out {
        StreamCommandOutcome::DiffCommentsBatchSubmitted {
            submitted_count,
            rework_turn_seq,
            ..
        } => {
            assert_eq!(submitted_count, 2);
            assert_eq!(rework_turn_seq, Some(1));
        }
        other => panic!("unexpected batch outcome: {other:?}"),
    }

    let after_submit = store.list_diff_comments(&task_id).await.expect("list after submit");
    assert_eq!(after_submit.len(), 2);
    assert!(after_submit.iter().all(|c| c.status == "submitted"));

    // Verify TurnStarted + TurnCompleted broadcast with structured rework prompt
    let mut saw_rework_turn = false;
    let mut saw_completed = false;
    let _ = tokio::time::timeout(Duration::from_secs(3), async {
        while let Ok(env) = rx.recv().await {
            match env.event {
                DomainEvent::TurnStarted { prompt, .. } => {
                    if prompt.contains("对空字符串输入做边界处理并补充单测")
                        && prompt.contains("src/lib.rs")
                    {
                        saw_rework_turn = true;
                    }
                }
                DomainEvent::TurnCompleted { .. } => {
                    saw_completed = true;
                    break;
                }
                _ => {}
            }
        }
    })
    .await;
    assert!(saw_rework_turn, "must launch rework turn with batched diff comments");
    assert!(saw_completed, "rework turn must complete");

    // 4. Multi-device duplicate-submit race (`S-14` §4.2):
    // Add an unrelated new draft comment, then have a second device submit the already-submitted IDs
    // (c1_id, c3_id). Must NOT launch a duplicate rework turn and must NOT hijack the new draft!
    let c4_out = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-mac-s14".to_owned(),
                client_pubkey_hex: "pk-desktop".to_owned(),
                issued_at_ms: 1_760_000_104_000,
                command: ClientCommand::AddDiffComment {
                    task_id: task_id.clone(),
                    rel_path: "src/lib.rs".to_owned(),
                    line_no: 5,
                    side: DiffSide::New,
                    body: "下一轮才提交的新草稿".to_owned(),
                },
                ed25519_sig_hex: None,
            },
            1_760_000_104_000,
        )
        .await
        .expect("add comment 4");
    let c4_id = match c4_out {
        StreamCommandOutcome::DiffCommentUpdated {
            comment_id: Some(id),
            ..
        } => id,
        other => panic!("unexpected c4 outcome: {other:?}"),
    };

    let dup_out = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-mac-s14".to_owned(),
                client_pubkey_hex: "pk-iphone".to_owned(),
                issued_at_ms: 1_760_000_104_500,
                command: ClientCommand::SubmitDiffCommentsBatch {
                    task_id: task_id.clone(),
                    comment_ids: vec![c1_id, c3_id],
                },
                ed25519_sig_hex: None,
            },
            1_760_000_104_500,
        )
        .await
        .expect("duplicate device submit");
    match dup_out {
        StreamCommandOutcome::DiffCommentsBatchSubmitted {
            submitted_count,
            rework_turn_seq,
            ..
        } => {
            assert_eq!(submitted_count, 0, "already-submitted IDs must not re-submit");
            assert_eq!(rework_turn_seq, None, "must not launch duplicate rework turn");
        }
        other => panic!("unexpected dup outcome: {other:?}"),
    }

    let final_comments = store.list_diff_comments(&task_id).await.expect("list final comments");
    let c4 = final_comments
        .iter()
        .find(|c| c.comment_id == c4_id)
        .expect("c4 preserved");
    assert_eq!(
        c4.status, "draft",
        "unrelated new draft must NOT be hijacked into submitted"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn s14_external_ide_launcher_handles_missing_ide_and_exact_line_handoff() {
    let tmp = unique_temp_dir("ide-handoff");
    std::fs::create_dir_all(tmp.join("src")).expect("mkdir src");
    std::fs::write(tmp.join("src/main.rs"), "fn main() {}\n").expect("write main.rs");

    let launcher = ScriptedExternalIdeLauncher::with_installed([
        ExternalIdeKind::Zed,
        ExternalIdeKind::RevealInFileManager,
    ]);

    // Installed IDE launches cleanly with exact file + lineNo
    launcher
        .open(&ExternalIdeOpenRequest {
            ide: ExternalIdeKind::Zed,
            worktree_root: tmp.clone(),
            rel_path: Some("src/main.rs".to_owned()),
            line_no: Some(42),
            host_id: Some("host-mac-s14".to_owned()),
        })
        .expect("zed open");
    let launched = launcher.launched_requests();
    assert_eq!(launched.len(), 1);
    assert_eq!(launched[0].rel_path.as_deref(), Some("src/main.rs"));
    assert_eq!(launched[0].line_no, Some(42));

    // Missing IDE returns structured EXTERNAL_IDE_NOT_FOUND with exact recovery action
    let err = launcher
        .open(&ExternalIdeOpenRequest {
            ide: ExternalIdeKind::Cursor,
            worktree_root: tmp.clone(),
            rel_path: Some("src/main.rs".to_owned()),
            line_no: Some(12),
            host_id: Some("host-mac-s14".to_owned()),
        })
        .expect_err("cursor missing");
    assert_eq!(err.code, ErrorCode::ExternalIdeNotFound);
    assert!(err.summary.contains("Cursor"));
    assert_eq!(err.recovery.kind, "open_ide_settings");
    assert_eq!(err.recovery.label, "前往设置更换 IDE");

    // Path traversal, leading '-' flag injection, and non-existent worktree rejected before spawning IDE
    let traversal_err = launcher
        .open(&ExternalIdeOpenRequest {
            ide: ExternalIdeKind::Zed,
            worktree_root: tmp.clone(),
            rel_path: Some("../../etc/passwd".to_owned()),
            line_no: Some(1),
            host_id: Some("host-mac-s14".to_owned()),
        })
        .expect_err("traversal blocked");
    assert_eq!(traversal_err.code, ErrorCode::InvalidProjectConfig);

    let flag_err = launcher
        .open(&ExternalIdeOpenRequest {
            ide: ExternalIdeKind::Zed,
            worktree_root: tmp.clone(),
            rel_path: Some("-evil-flag".to_owned()),
            line_no: Some(1),
            host_id: Some("host-mac-s14".to_owned()),
        })
        .expect_err("leading dash flag blocked");
    assert_eq!(flag_err.code, ErrorCode::InvalidProjectConfig);

    // Escaping symlink ancestor for a non-existent leaf file must be blocked
    #[cfg(unix)]
    {
        let outside = unique_temp_dir("ide-escape-outside");
        std::fs::create_dir_all(&outside).expect("mkdir outside");
        let link_dir = tmp.join("escape_link");
        std::os::unix::fs::symlink(&outside, &link_dir).expect("create symlink");
        let symlink_err = launcher
            .open(&ExternalIdeOpenRequest {
                ide: ExternalIdeKind::Zed,
                worktree_root: tmp.clone(),
                rel_path: Some("escape_link/deleted_secret.txt".to_owned()),
                line_no: Some(1),
                host_id: Some("host-mac-s14".to_owned()),
            })
            .expect_err("escaping symlink ancestor blocked");
        assert_eq!(symlink_err.code, ErrorCode::InvalidProjectConfig);

        // Dangling symlink pointing outside worktree must also be rejected
        let dangling_link = tmp.join("dangling_escape");
        std::os::unix::fs::symlink(outside.join("nonexistent_target"), &dangling_link)
            .expect("create dangling symlink");
        let dangling_err = launcher
            .open(&ExternalIdeOpenRequest {
                ide: ExternalIdeKind::Zed,
                worktree_root: tmp.clone(),
                rel_path: Some("dangling_escape".to_owned()),
                line_no: Some(1),
                host_id: Some("host-mac-s14".to_owned()),
            })
            .expect_err("dangling symlink blocked");
        assert_eq!(dangling_err.code, ErrorCode::InvalidProjectConfig);

        let dangling_nested_err = launcher
            .open(&ExternalIdeOpenRequest {
                ide: ExternalIdeKind::Zed,
                worktree_root: tmp.clone(),
                rel_path: Some("dangling_escape/nested.txt".to_owned()),
                line_no: Some(1),
                host_id: Some("host-mac-s14".to_owned()),
            })
            .expect_err("dangling symlink nested path blocked");
        assert_eq!(dangling_nested_err.code, ErrorCode::InvalidProjectConfig);
        let _ = std::fs::remove_dir_all(&outside);
    }

    // Incremental dirty-path refresh must match full WalkBuilder across root `.gitignore`,
    // nested `.gitignore` anchored/slash patterns, `.git/info/exclude`, linked worktrees, and assets
    let git_repo = unique_temp_dir("dirty-gitignore");
    std::fs::create_dir_all(&git_repo).expect("mkdir git_repo");
    init_git_repo_with_commit(&git_repo);
    std::fs::write(git_repo.join(".gitignore"), "ignored_dir/\n*.log\n").expect("write gitignore");
    std::fs::create_dir_all(git_repo.join("apps/client")).expect("mkdir apps/client");
    std::fs::write(
        git_repo.join("apps/client/.gitignore"),
        "/dist\nsub/gen/\n",
    )
    .expect("write nested gitignore");
    std::fs::write(git_repo.join(".git/info/exclude"), "local_scratch.tmp\n")
        .expect("write info/exclude");
    let inspector = WorkspaceInspector::new();
    let _ = inspector.list_changed_files(&git_repo).expect("initial scan");

    std::fs::create_dir_all(git_repo.join("ignored_dir")).expect("mkdir ignored_dir");
    std::fs::write(git_repo.join("ignored_dir/build.o"), "obj").expect("write ignored");
    std::fs::write(git_repo.join("debug.log"), "log").expect("write log");
    std::fs::create_dir_all(git_repo.join("apps/client/dist")).expect("mkdir nested dist");
    std::fs::write(git_repo.join("apps/client/dist/index.js"), "bundle").expect("write dist");
    std::fs::create_dir_all(git_repo.join("apps/client/sub/gen")).expect("mkdir nested gen");
    std::fs::write(git_repo.join("apps/client/sub/gen/out.ts"), "gen").expect("write gen");
    std::fs::write(git_repo.join("local_scratch.tmp"), "scratch").expect("write exclude");
    std::fs::create_dir_all(git_repo.join(".agents/task/assets")).expect("mkdir assets");
    std::fs::write(git_repo.join(".agents/task/assets/pic.png"), [0u8, 1, 2]).expect("write asset");
    inspector.mark_dirty_paths(
        &git_repo,
        [
            "ignored_dir/build.o".to_owned(),
            "debug.log".to_owned(),
            "apps/client/dist/index.js".to_owned(),
            "apps/client/sub/gen/out.ts".to_owned(),
            "local_scratch.tmp".to_owned(),
            ".agents/task/assets/pic.png".to_owned(),
            "../outside.txt".to_owned(),
        ],
    );
    let after_dirty = inspector.list_changed_files(&git_repo).expect("dirty refresh");
    assert!(
        !after_dirty.iter().any(|f| f.rel_path.contains("ignored_dir")
            || f.rel_path.ends_with(".log")
            || f.rel_path.contains("apps/client/dist")
            || f.rel_path.contains("apps/client/sub/gen")
            || f.rel_path == "local_scratch.tmp"
            || f.rel_path.starts_with(".agents/task/assets/")
            || f.rel_path.contains("..")),
        "ignored/excluded/traversal dirty paths must never leak into ChangedFileSummary: {after_dirty:?}"
    );

    // Linked Git Worktree (`git worktree add`, where `.git` is a file) inherits `commondir/info/exclude`
    let linked_wt = unique_temp_dir("linked-wt-exclude");
    let wt_status = std::process::Command::new("git")
        .args(["worktree", "add", "-b", "feat/wt-exclude"])
        .arg(&linked_wt)
        .current_dir(&git_repo)
        .status()
        .expect("git worktree add");
    assert!(wt_status.success(), "git worktree add succeeded");
    let _ = inspector.list_changed_files(&linked_wt).expect("wt initial scan");
    std::fs::write(linked_wt.join("local_scratch.tmp"), "wt scratch").expect("write wt exclude");
    inspector.mark_dirty_paths(&linked_wt, ["local_scratch.tmp".to_owned()]);
    let wt_after = inspector.list_changed_files(&linked_wt).expect("wt dirty refresh");
    assert!(
        !wt_after.iter().any(|f| f.rel_path == "local_scratch.tmp"),
        "linked worktree must honor commondir/info/exclude on incremental dirty refresh: {wt_after:?}"
    );
    let _ = std::fs::remove_dir_all(&linked_wt);
    let _ = std::fs::remove_dir_all(&git_repo);

    let _ = std::fs::remove_dir_all(&tmp);
}
