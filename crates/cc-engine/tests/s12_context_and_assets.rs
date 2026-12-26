//! Vertical TDD integration tests for `S-12`:
//! - `.gitignore`-aware `< 20 ms` fuzzy `@file`/`@dir` index
//! - `128 KiB` UTF-8 multi-byte CJK safe char-boundary truncation & `> 128 KiB` 64-line summary fallback
//! - `@dir` strict `<= 2` levels, `<= 200` items, zero source inlining
//! - Path traversal (`../../etc/passwd` + symlink escape) rejection & missing-file race calm note
//! - Two-group strictly scoped `/` slash catalog (`builtin` + `.agents/skills` + active-harness-only)
//! - `/new` (`ResetTaskSession`) clearing `external_thread_id` while preserving Worktree files
//! - `256 KiB` chunked image upload, `BLAKE3` verification, `> 10 MiB` `ASSET_TOO_LARGE`, spoofed MIME
//!   `UNSUPPORTED_ASSET_MIME`, `> 10` mentions / `> 4` images `MENTION_LIMIT_EXCEEDED`, and dual-track
//!   (`.agents/task/assets/input-<blake3>.png` + native base64 image block) delivery into fake `claude`.

use cc_adapters::{ClaudeAdapter, ClaudeAdapterConfig};
use cc_crypto::SecretRedactor;
use cc_db::{HostStore, SqliteHostStore};
use cc_engine::{
    AssetChunkIngestOutcome, MAX_INLINE_FILE_BYTES, MinimalTaskStreamPump, StreamCommandOutcome,
    TaskAssetStore, WorkspaceFileIndex, expand_context_mentions, list_scoped_slash_commands,
    parse_mention_query, truncate_utf8_at_char_boundary,
};
use cc_protocol::{
    ClientCommand, ClientCommandEnvelope, ContextMention, DomainEvent, EffortLevel, ErrorCode,
    ExecutorTriple, HarnessKind, MAX_ASSET_BYTES, PermissionLevel, TaskDetail, TaskStatus,
    WorkMode, chunk_asset_bytes,
};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;

fn unique_temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "cc-agent-s12-{label}-{}-{}",
        std::process::id(),
        Uuid::now_v7()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

/// Generates a valid PNG buffer (`IHDR` 16x16 + payload padding) of exact byte length `>= 64`.
fn make_valid_png_bytes(target_len: usize) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(target_len.max(64));
    // PNG signature (8B)
    bytes.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    // IHDR chunk length (13) + type "IHDR" + width 16 + height 16 + bitdepth/colortype/etc.
    bytes.extend_from_slice(&13u32.to_be_bytes());
    bytes.extend_from_slice(b"IHDR");
    bytes.extend_from_slice(&16u32.to_be_bytes());
    bytes.extend_from_slice(&16u32.to_be_bytes());
    bytes.extend_from_slice(&[8, 2, 0, 0, 0]);
    bytes.extend_from_slice(&[0, 0, 0, 0]); // CRC placeholder
    while bytes.len() < target_len {
        bytes.push(((bytes.len() * 31) % 251) as u8);
    }
    bytes
}

fn default_claude_triple() -> ExecutorTriple {
    ExecutorTriple {
        harness: HarnessKind::Claude,
        model_id: "claude-sonnet-4-6".to_owned(),
        effort: EffortLevel::High,
    }
}

#[test]
fn utf8_cjk_128kib_truncation_oversized_64_lines_range_slice_and_missing_file_race() {
    let tmp = unique_temp_dir("mentions_budget");
    let redactor = SecretRedactor::new();

    // 1. Direct CJK multi-byte boundary safety check right at 128 KiB (3-byte Chinese chars straddling 131072)
    let cjk_payload = "中文字符边界截断校验".repeat(5_000); // 150,000 bytes
    assert!(cjk_payload.len() > MAX_INLINE_FILE_BYTES);
    let (sliced, was_truncated) = truncate_utf8_at_char_boundary(&cjk_payload, MAX_INLINE_FILE_BYTES);
    assert!(was_truncated);
    assert!(sliced.len() <= MAX_INLINE_FILE_BYTES);
    assert!(std::str::from_utf8(sliced.as_bytes()).is_ok());

    // 2. Oversized (> 128 KiB) file degrades to first 64 lines + total line count + Read hint
    let mut big_lines = String::new();
    for i in 1..=2_500 {
        big_lines.push_str(&format!(
            "line-{i:04}: 中文工程上下文预算压测数据用于验证超过128KiB时自动降级前64行概要\n"
        ));
    }
    assert!(big_lines.len() > MAX_INLINE_FILE_BYTES);
    std::fs::write(tmp.join("big_cjk.rs"), &big_lines).expect("write big_cjk.rs");

    // 3. Normal file for `:L10-L15` line slicing
    let mut small = String::new();
    for i in 1..=30 {
        small.push_str(&format!("fn step_{i:02}() {{}}\n"));
    }
    std::fs::write(tmp.join("small.rs"), &small).expect("write small.rs");

    // Parse query helper
    assert_eq!(
        parse_mention_query("@small.rs:L10-L15"),
        ("small.rs".to_owned(), Some(10), Some(15))
    );
    assert_eq!(
        parse_mention_query("src/lib.rs:10-40"),
        ("src/lib.rs".to_owned(), Some(10), Some(40))
    );

    let expanded = expand_context_mentions(
        &tmp,
        &[
            ContextMention {
                rel_path: "big_cjk.rs".to_owned(),
                is_dir: false,
                start_line: None,
                end_line: None,
            },
            ContextMention {
                rel_path: "small.rs".to_owned(),
                is_dir: false,
                start_line: Some(10),
                end_line: Some(15),
            },
            ContextMention {
                rel_path: "deleted_during_race.rs".to_owned(),
                is_dir: false,
                start_line: None,
                end_line: None,
            },
        ],
        &redactor,
        Some("host-mac"),
        Some(HarnessKind::Claude),
    )
    .expect("expand mentions");

    assert!(expanded.context_block.contains("仅展示前 64 行概要"));
    assert!(expanded.context_block.contains("line-0064:"));
    assert!(
        !expanded.context_block.contains("line-0065:"),
        "oversized file must not inline line 65"
    );
    assert!(expanded.context_block.contains("fn step_10()"));
    assert!(expanded.context_block.contains("fn step_15()"));
    assert!(!expanded.context_block.contains("fn step_16()"));
    assert_eq!(expanded.missing_paths, vec!["deleted_during_race.rs"]);
    assert!(
        expanded
            .context_block
            .contains("[注：用户引用的 deleted_during_race.rs 当前在磁盘不存在]")
    );

    // 4. More than 10 mentions returns MENTION_LIMIT_EXCEEDED
    let eleven: Vec<ContextMention> = (0..11)
        .map(|i| ContextMention {
            rel_path: format!("f{i}.rs"),
            is_dir: false,
            start_line: None,
            end_line: None,
        })
        .collect();
    let err = expand_context_mentions(&tmp, &eleven, &redactor, None, None).unwrap_err();
    assert_eq!(err.code, ErrorCode::MentionLimitExceeded);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn directory_tree_respects_gitignore_depth_2_cap_200_fuzzy_search_under_20ms_and_blocks_traversal() {
    let tmp = unique_temp_dir("dir_tree_and_index");
    let redactor = SecretRedactor::new();

    // Initialize `.git` directory so `ignore` honors `.gitignore`
    std::fs::create_dir_all(tmp.join(".git")).expect("git dir");
    std::fs::write(tmp.join(".gitignore"), "ignored_secret/\ntarget/\n*.log\n").expect("gitignore");

    std::fs::create_dir_all(tmp.join("ignored_secret")).expect("ignored");
    std::fs::write(tmp.join("ignored_secret/hidden.txt"), "SECRET_IGNORED").expect("write");
    std::fs::write(tmp.join("debug.log"), "LOG_IGNORED").expect("write");

    // Deep nested dir (depth 3 must be omitted from `@dir` 2-level tree)
    std::fs::create_dir_all(tmp.join("src/a/b/c")).expect("nested");
    std::fs::write(tmp.join("src/top.rs"), "const TOP_SOURCE_MUST_NOT_INLINE: &str = \"NO\";")
        .expect("top");
    std::fs::write(tmp.join("src/a/depth2.rs"), "depth2").expect("d2");
    std::fs::write(tmp.join("src/a/b/depth3.rs"), "depth3").expect("d3");

    // Create 230 files inside `many/` to test 200-entry hard cap
    std::fs::create_dir_all(tmp.join("many")).expect("many");
    for i in 0..230 {
        std::fs::write(tmp.join(format!("many/item_{i:03}.rs")), "x").expect("many item");
    }

    // Fuzzy index search respects `.gitignore` and runs < 20 ms
    let index = WorkspaceFileIndex::new();
    let _warm = index.search(&tmp, "top", 30);
    let t0 = Instant::now();
    let matches = index.search(&tmp, "depth2", 30);
    let elapsed = t0.elapsed();
    assert!(
        elapsed < Duration::from_millis(20),
        "fuzzy search took {elapsed:?}, expected < 20ms"
    );
    assert!(matches.iter().any(|m| m.rel_path == "src/a/depth2.rs"));
    let ignored_matches = index.search(&tmp, "hidden", 30);
    assert!(
        ignored_matches.is_empty(),
        "gitignore entries must never appear in fuzzy search: {ignored_matches:?}"
    );

    // Expand `@src` and `@many`: zero source inlining, depth <= 2, cap <= 200
    let expanded = expand_context_mentions(
        &tmp,
        &[
            ContextMention {
                rel_path: "src".to_owned(),
                is_dir: true,
                start_line: None,
                end_line: None,
            },
            ContextMention {
                rel_path: "many".to_owned(),
                is_dir: true,
                start_line: None,
                end_line: None,
            },
        ],
        &redactor,
        None,
        None,
    )
    .expect("expand dirs");

    assert!(expanded.context_block.contains("- top.rs"));
    assert!(expanded.context_block.contains("- a/depth2.rs"));
    assert!(
        !expanded.context_block.contains("depth3.rs"),
        "depth 3 must be excluded from 2-level tree"
    );
    assert!(
        !expanded.context_block.contains("TOP_SOURCE_MUST_NOT_INLINE"),
        "@dir must never inline file contents"
    );
    assert!(expanded.context_block.contains("目录树已达 200 项上限"));
    assert!(!expanded.context_block.contains("item_210.rs"));

    // Path traversal hard-rejected (`../../etc/passwd` & absolute path)
    for bad in ["../../etc/passwd", "/etc/passwd", "src/../../etc/hosts", "C:\\Windows\\win.ini"] {
        let res = expand_context_mentions(
            &tmp,
            &[ContextMention {
                rel_path: bad.to_owned(),
                is_dir: false,
                start_line: None,
                end_line: None,
            }],
            &redactor,
            None,
            None,
        );
        assert!(res.is_err(), "traversal path `{bad}` must be rejected");
    }

    // Symlink escaping worktree must also be rejected on Unix
    #[cfg(unix)]
    {
        let outside = unique_temp_dir("outside_escape");
        std::fs::write(outside.join("secret.txt"), "OUTSIDE").expect("write outside");
        std::os::unix::fs::symlink(outside.join("secret.txt"), tmp.join("escape_link.txt"))
            .expect("symlink");
        let err = expand_context_mentions(
            &tmp,
            &[ContextMention {
                rel_path: "escape_link.txt".to_owned(),
                is_dir: false,
                start_line: None,
                end_line: None,
            }],
            &redactor,
            None,
            None,
        )
        .unwrap_err();
        assert!(
            !err.summary.contains(&tmp.display().to_string()),
            "symlink traversal error must never disclose host absolute path: {}",
            err.summary
        );
        let _ = std::fs::remove_dir_all(&outside);
    }

    // Secret-like tokens inside traversal error paths are scrubbed by SecretRedactor (`CS-10`)
    let fake_secret = ["sk", "ant", "api03", "1234567890abcdef1234567890"].join("-");
    let secret_traversal = format!("../secrets/{fake_secret}.env");
    let secret_err = expand_context_mentions(
        &tmp,
        &[ContextMention {
            rel_path: secret_traversal,
            is_dir: false,
            start_line: None,
            end_line: None,
        }],
        &redactor,
        None,
        None,
    )
    .unwrap_err();
    assert!(
        !secret_err.summary.contains(&fake_secret),
        "secret token must be redacted from traversal error summary: {}",
        secret_err.summary
    );
    assert!(secret_err.summary.contains("[REDACTED]"));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn slash_catalog_strictly_isolates_active_harness_and_excludes_future_stubs() {
    let tmp = unique_temp_dir("slash_catalog");
    let redactor = SecretRedactor::new();

    // Universal skill
    std::fs::create_dir_all(tmp.join(".agents/skills/tdd")).expect("skill dir");
    std::fs::write(
        tmp.join(".agents/skills/tdd/SKILL.md"),
        "---\nname: tdd\ndescription: 红绿重构测试驱动开发\n---\nBody",
    )
    .expect("skill md");

    // Claude-only command
    std::fs::create_dir_all(tmp.join(".claude/commands")).expect("claude cmd dir");
    std::fs::write(
        tmp.join(".claude/commands/compact-review.md"),
        "---\ndescription: Claude 专属精简代码审阅\n---\nReview prompt",
    )
    .expect("claude md");

    // Codex-only command (must NEVER leak when Claude is active!)
    std::fs::create_dir_all(tmp.join(".codex/commands")).expect("codex cmd dir");
    std::fs::write(
        tmp.join(".codex/commands/codex-only.md"),
        "---\ndescription: Codex 专属命令\n---\nCodex prompt",
    )
    .expect("codex md");

    // Frontmatter with `allowed-tools` and no `description` must fall back to body text, not YAML keys,
    // and command slugs containing secret-like tokens must be scrubbed (`CS-10`).
    std::fs::write(
        tmp.join(".claude/commands/yaml-fallback.md"),
        "---\nallowed-tools: Bash\n---\n# Heading\n真实正文第一行说明\n",
    )
    .expect("yaml fallback md");
    let fake_tok = ["ghp", "1234567890abcdef1234567890abcdef1234"].join("_");
    std::fs::write(
        tmp.join(format!(".claude/commands/{fake_tok}.md")),
        "---\ndescription: test\n---\nBody",
    )
    .expect("secret slug md");

    let claude_cmds = list_scoped_slash_commands(&tmp, HarnessKind::Claude, &redactor);
    let claude_names: Vec<&str> = claude_cmds.iter().map(|c| c.name.as_str()).collect();
    assert!(claude_names.contains(&"/doctor"));
    assert!(claude_names.contains(&"/new"));
    assert!(claude_names.contains(&"/tdd"));
    assert!(claude_names.contains(&"/compact-review"));
    let yaml_cmd = claude_cmds
        .iter()
        .find(|c| c.name == "/yaml-fallback")
        .expect("yaml-fallback command");
    assert_eq!(yaml_cmd.description, "真实正文第一行说明");
    assert!(
        claude_cmds
            .iter()
            .all(|c| !c.name.contains(&fake_tok) && !c.template.as_deref().unwrap_or("").contains(&fake_tok)),
        "secret-like command slugs must be redacted: {claude_cmds:?}"
    );
    assert!(
        !claude_names.contains(&"/codex-only"),
        "Codex command must never appear under Claude"
    );
    assert!(
        claude_names.contains(&"/undo"),
        "S-16 unlocks /undo in Group 1 builtins"
    );
    assert!(
        claude_names.contains(&"/handoff"),
        "S-21 unlocks /handoff in Group 1 builtins"
    );
    assert!(
        claude_names.contains(&"/goal"),
        "S-23 unlocks /goal in Group 1 builtins"
    );
    assert!(
        claude_names.contains(&"/feedback"),
        "S-42 unlocks /feedback in Group 1 builtins"
    );

    let codex_cmds = list_scoped_slash_commands(&tmp, HarnessKind::Codex, &redactor);
    let codex_names: Vec<&str> = codex_cmds.iter().map(|c| c.name.as_str()).collect();
    assert!(codex_names.contains(&"/codex-only"));
    assert!(!codex_names.contains(&"/compact-review"));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[cfg(unix)]
#[tokio::test]
async fn chunked_256kib_image_upload_validation_dual_track_claude_stdin_and_new_session_reset() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = unique_temp_dir("assets_and_dual_track");
    let worktree = tmp.join("wt");
    std::fs::create_dir_all(&worktree).expect("wt");
    std::fs::write(worktree.join("src.rs"), "pub fn answer() -> u32 { 42 }\n").expect("src.rs");
    let db_path = tmp.join("host.db");
    let store = Arc::new(SqliteHostStore::open_file(&db_path, "host-mac-s12").expect("open store"));

    // Seed project + task in SQLite so FK constraints on `task_assets` and `sessions` are exercised end-to-end
    let proj_id = "proj-s12".to_owned();
    let task_id = "task-s12".to_owned();
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "client-pub",
            cc_db::HostMutation::RegisterProject {
                project_id: proj_id.clone(),
                name: "cc-agent-rs".to_owned(),
                repo_path: worktree.display().to_string(),
                github_repo: None,
                default_branch: "main".to_owned(),
                fallback_chain: Vec::new(),
                created_at_ms: 1_760_000_000_000,
                event: DomainEvent::ProjectRegistered {
                    project: cc_protocol::ProjectSummary {
                        project_id: proj_id.clone(),
                        name: "cc-agent-rs".to_owned(),
                        repo_path: worktree.display().to_string(),
                        github_repo: None,
                        default_branch: "main".to_owned(),
                        safe_commands: vec![],
                        deploy_command: None,
                        max_concurrent: 3,
                        fallback_chain: vec![],
                        created_at_ms: 1_760_000_000_000,
                    },
                },
            },
        )
        .await
        .expect("register project");

    store
        .commit_idempotent(
            Uuid::now_v7(),
            "client-pub",
            cc_db::HostMutation::CreateTask {
                task_id: task_id.clone(),
                project_id: proj_id.clone(),
                title: "S-12 双轨图片与上下文".to_owned(),
                work_mode: WorkMode::Worktree,
                branch_name: Some("cc/s12".to_owned()),
                base_branch: Some("main".to_owned()),
                worktree_path: Some(worktree.display().to_string()),
                status: TaskStatus::Queued,
                permission_level: PermissionLevel::FullAuto,
                default_triple: default_claude_triple(),
                channel_id: None,
                team_template_json: None,
                created_at_ms: 1_760_000_000_001,
                event: DomainEvent::TaskCreated {
                    task: TaskDetail {
                        host_id: "host-mac-s12".to_owned(),
                        task_id: task_id.clone(),
                        project_id: proj_id.clone(),
                        title: "S-12 双轨图片与上下文".to_owned(),
                        work_mode: WorkMode::Worktree,
                        status: TaskStatus::Queued,
                        last_turn_seq: 0,
                        permission_level: PermissionLevel::FullAuto,
                        default_triple: default_claude_triple(),
                        channel_id: None,
                        disposal_policy: cc_protocol::DisposalPolicy::CreatePr,
                        branch_name: Some("cc/s12".to_owned()),
                        base_branch: Some("main".to_owned()),
                        worktree_path: Some(worktree.display().to_string()),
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
                        created_at_ms: 1_760_000_000_001,
                        updated_at_ms: 1_760_000_000_001,
                    },
                },
            },
        )
        .await
        .expect("create task");

    let asset_store = TaskAssetStore::new();

    // 1. Upload 600 KiB valid PNG split into 3 x 256 KiB chunks
    let png_bytes = make_valid_png_bytes(600 * 1024);
    let expected_hash = blake3::hash(&png_bytes).to_hex().to_string();
    let chunks = chunk_asset_bytes("tx-png-1", &task_id, "image/png", &png_bytes).expect("chunk");
    assert_eq!(chunks.len(), 3);

    let out0 = asset_store
        .ingest_chunk(store.as_ref(), &worktree, chunks[0].clone(), Some("host-mac-s12"), 100)
        .await
        .expect("chunk 0");
    assert!(matches!(out0, AssetChunkIngestOutcome::InProgress { progress_pct: 33, .. }));
    assert_eq!(asset_store.received_chunks("tx-png-1"), vec![0]);

    let out1 = asset_store
        .ingest_chunk(store.as_ref(), &worktree, chunks[1].clone(), Some("host-mac-s12"), 101)
        .await
        .expect("chunk 1");
    assert!(matches!(out1, AssetChunkIngestOutcome::InProgress { progress_pct: 66, .. }));

    let out2 = asset_store
        .ingest_chunk(store.as_ref(), &worktree, chunks[2].clone(), Some("host-mac-s12"), 102)
        .await
        .expect("chunk 2");
    let expected_rel = format!(".agents/task/assets/input-{expected_hash}.png");
    match out2 {
        AssetChunkIngestOutcome::Completed {
            blake3_hex,
            rel_path,
            width,
            height,
            byte_len,
            ..
        } => {
            assert_eq!(blake3_hex, expected_hash);
            assert_eq!(rel_path, expected_rel);
            assert_eq!(width, Some(16));
            assert_eq!(height, Some(16));
            assert_eq!(byte_len, png_bytes.len() as u64);
        }
        other => panic!("expected Completed, got {other:?}"),
    }
    assert!(worktree.join(&expected_rel).is_file());
    let db_asset = store
        .get_task_asset(&task_id, &expected_hash)
        .await
        .expect("get asset")
        .expect("persisted in task_assets");
    assert_eq!(db_asset.rel_path, expected_rel);

    // 2. Reject spoofed `.zip` claiming `image/png` with `UNSUPPORTED_ASSET_MIME`
    let zip_bytes = b"PK\x03\x04fake-zip-archive-payload";
    let zip_chunks =
        chunk_asset_bytes("tx-zip", &task_id, "image/png", zip_bytes).expect("chunk zip");
    let zip_err = asset_store
        .ingest_chunk(store.as_ref(), &worktree, zip_chunks[0].clone(), None, 103)
        .await
        .unwrap_err();
    assert_eq!(zip_err.code, ErrorCode::UnsupportedAssetMime);

    // 3. Reject `> 10 MiB` with `ASSET_TOO_LARGE`
    let mut big_chunk = chunks[0].clone();
    big_chunk.transfer_id = "tx-huge".to_owned();
    big_chunk.total_bytes = (MAX_ASSET_BYTES + 1) as u32;
    let size_err = asset_store
        .ingest_chunk(store.as_ref(), &worktree, big_chunk, None, 104)
        .await
        .unwrap_err();
    assert_eq!(size_err.code, ErrorCode::AssetTooLarge);

    // 4. Dual-track injection into fake `claude` stdin (both native base64 image block AND workspace rel_path)
    //    plus `/new` (`ResetTaskSession`) clearing `--resume` on subsequent turn while preserving files.
    let stdin_log = tmp.join("stdin.jsonl");
    let args_log = tmp.join("args.log");
    let fake_script = format!(
        r#"#!/bin/sh
if [ "$1" = "--warmup" ]; then exit 0; fi
printf '%s\n' "$*" >> "{args}"
IFS= read -r first_line
printf '%s\n' "$first_line" >> "{stdin}"
printf '%s\n' '{{"type":"system","subtype":"init","session_id":"claude-s12-thread-1"}}'
printf '%s\n' '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"收到图片与上下文"}}]}}}}'
printf '%s\n' '{{"type":"result","subtype":"success","session_id":"claude-s12-thread-1","is_error":false,"duration_ms":80,"result":"收到图片与上下文"}}'
"#,
        args = args_log.display(),
        stdin = stdin_log.display(),
    );
    let fake_bin = tmp.join("claude");
    std::fs::write(&fake_bin, fake_script).expect("write fake claude");
    let mut perms = std::fs::metadata(&fake_bin).expect("meta").permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&fake_bin, perms).expect("chmod");
    let _ = std::process::Command::new(&fake_bin).arg("--warmup").output();

    let adapter = Arc::new(ClaudeAdapter::new(ClaudeAdapterConfig::with_binary(fake_bin)));
    let pump = MinimalTaskStreamPump::new(
        "host-mac-s12",
        Arc::clone(&store),
        adapter,
    );
    let mut rx = pump.subscribe();

    // Turn 1 with `@src.rs` + deleted-file race `@ghost.rs` + uploaded PNG attachment
    let cmd1 = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: "host-mac-s12".to_owned(),
        client_pubkey_hex: "client-pub".to_owned(),
        issued_at_ms: 200,
        command: ClientCommand::SendTurn {
            task_id: task_id.clone(),
            prompt: "分析截图报错".to_owned(),
            mentions: vec![
                ContextMention {
                    rel_path: "src.rs".to_owned(),
                    is_dir: false,
                    start_line: Some(1),
                    end_line: Some(1),
                },
                ContextMention {
                    rel_path: "ghost.rs".to_owned(),
                    is_dir: false,
                    start_line: None,
                    end_line: None,
                },
            ],
            asset_hashes: vec![expected_hash.clone()],
            expected_last_turn_seq: Some(0),
        },
        ed25519_sig_hex: None,
    };
    let out = pump.handle_command(cmd1, 200).await.expect("send turn 1");
    assert!(matches!(out, StreamCommandOutcome::TurnStarted { turn_seq: 1, .. }));

    // Wait for TurnCompleted(1) and verify TurnStarted persisted mentions + asset_hashes + missing_mentions
    let mut saw_started_with_chips = false;
    let mut saw_completed_1 = false;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Ok(Ok(env)) = tokio::time::timeout(Duration::from_millis(250), rx.recv()).await {
            match env.event {
                DomainEvent::TurnStarted {
                    turn_seq: 1,
                    mentions,
                    asset_hashes,
                    missing_mentions,
                    ..
                } => {
                    assert_eq!(mentions.len(), 2);
                    assert_eq!(mentions[0].rel_path, "src.rs");
                    assert_eq!(asset_hashes, vec![expected_hash.clone()]);
                    assert_eq!(missing_mentions, vec!["ghost.rs".to_owned()]);
                    saw_started_with_chips = true;
                }
                DomainEvent::TurnCompleted { turn_seq: 1, .. } => {
                    saw_completed_1 = true;
                    break;
                }
                _ => {}
            }
        }
    }
    assert!(saw_started_with_chips);
    assert!(saw_completed_1);

    let stdin_text = std::fs::read_to_string(&stdin_log).expect("read stdin log");
    assert!(
        stdin_text.contains("\"type\":\"image\"") && stdin_text.contains("\"media_type\":\"image/png\""),
        "Claude stdin must include native base64 image block: {stdin_text}"
    );
    assert!(
        stdin_text.contains(&expected_rel),
        "Claude stdin must include workspace relative asset path {expected_rel}"
    );
    assert!(
        stdin_text.contains("pub fn answer() -> u32 { 42 }"),
        "Claude stdin must include expanded @src.rs snippet"
    );
    assert!(
        stdin_text.contains("[注：用户引用的 ghost.rs 当前在磁盘不存在]"),
        "Claude stdin must include calm missing-file note"
    );

    // 5. Execute `/new` (`ResetTaskSession`) and verify Turn 2 does NOT pass `--resume` while `src.rs` stays intact
    let reset_cmd_id = Uuid::now_v7();
    let reset_cmd = ClientCommandEnvelope {
        client_cmd_id: reset_cmd_id,
        host_id: "host-mac-s12".to_owned(),
        client_pubkey_hex: "client-pub".to_owned(),
        issued_at_ms: 300,
        command: ClientCommand::ResetTaskSession {
            task_id: task_id.clone(),
        },
        ed25519_sig_hex: None,
    };
    let reset_out = pump
        .handle_command(reset_cmd.clone(), 300)
        .await
        .expect("reset session");
    assert!(matches!(reset_out, StreamCommandOutcome::SessionReset { .. }));
    assert!(worktree.join("src.rs").is_file(), "/new must preserve worktree files");

    let cmd2 = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: "host-mac-s12".to_owned(),
        client_pubkey_hex: "client-pub".to_owned(),
        issued_at_ms: 400,
        command: ClientCommand::SendTurn {
            task_id: task_id.clone(),
            prompt: "新会话首轮".to_owned(),
            mentions: vec![],
            asset_hashes: vec![],
            expected_last_turn_seq: Some(1),
        },
        ed25519_sig_hex: None,
    };
    pump.handle_command(cmd2, 400).await.expect("send turn 2");
    let deadline2 = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline2 {
        if let Ok(Ok(env)) = tokio::time::timeout(Duration::from_millis(250), rx.recv()).await
            && matches!(env.event, DomainEvent::TurnCompleted { turn_seq: 2, .. })
        {
            break;
        }
    }

    // Replaying the exact same `reset_cmd_id` must be DuplicateIgnored and MUST NOT wipe Turn 2's session!
    let dup_reset = pump
        .handle_command(reset_cmd, 450)
        .await
        .expect("duplicate reset");
    assert!(matches!(
        dup_reset,
        StreamCommandOutcome::DuplicateIgnored { .. }
    ));

    let cmd3 = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: "host-mac-s12".to_owned(),
        client_pubkey_hex: "client-pub".to_owned(),
        issued_at_ms: 500,
        command: ClientCommand::SendTurn {
            task_id: task_id.clone(),
            prompt: "验证重复 ResetTaskSession 未清除第二轮会话".to_owned(),
            mentions: vec![],
            asset_hashes: vec![],
            expected_last_turn_seq: Some(2),
        },
        ed25519_sig_hex: None,
    };
    pump.handle_command(cmd3, 500).await.expect("send turn 3");
    let deadline3 = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline3 {
        if let Ok(Ok(env)) = tokio::time::timeout(Duration::from_millis(250), rx.recv()).await
            && matches!(env.event, DomainEvent::TurnCompleted { turn_seq: 3, .. })
        {
            break;
        }
    }

    let args_lines: Vec<String> = std::fs::read_to_string(&args_log)
        .expect("read args")
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(args_lines.len(), 3);
    assert!(
        !args_lines[1].contains("--resume"),
        "after /new ResetTaskSession, turn 2 must NOT carry --resume: {:?}",
        args_lines[1]
    );
    assert!(
        args_lines[2].contains("--resume"),
        "duplicate ResetTaskSession must NOT wipe turn 2's external_thread_id before turn 3: {:?}",
        args_lines[2]
    );

    // 6. Terminal task (`Cancelled`) rejects `/new` instead of resurrecting to `Queued`
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "client-pub",
            cc_db::HostMutation::UpdateTaskStatus {
                task_id: task_id.clone(),
                status: TaskStatus::Cancelled,
                reason: Some("手动取消".to_owned()),
                updated_at_ms: 600,
            },
        )
        .await
        .expect("cancel task");
    let cancelled_reset = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-mac-s12".to_owned(),
                client_pubkey_hex: "client-pub".to_owned(),
                issued_at_ms: 650,
                command: ClientCommand::ResetTaskSession {
                    task_id: task_id.clone(),
                },
                ed25519_sig_hex: None,
            },
            650,
        )
        .await;
    assert!(
        cancelled_reset.is_err(),
        "ResetTaskSession on Cancelled task must be rejected"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}
