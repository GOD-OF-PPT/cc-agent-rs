//! `S-22` Vertical Integration Tests (`UC-11`, `SR-10-CPU`, `M2 5/5` Milestone Closure):
//! 1. `scenario-22-external-discovery-and-lock-guard`:
//!    Incremental `mtime + byte_len` scanning across all 4 CLI roots, filtering of self-managed
//!    native sessions & `< 1` user-message probes, `EXTERNAL_SESSION_LOCKED` TOCTOU active lock
//!    protection (PID + start-time signature & `.lock`), unlock & redacted preview.
//! 2. `scenario-22-takeover-release-and-delta-sync`:
//!    Idempotent takeover (auto project register + concurrent dual-device `(harness, external_id)`
//!    single-task dedup) -> managed turn continuation + `S-21` cross-harness `/handoff`
//!    compatibility -> `ReleaseExternalSession` -> external CLI appends 5 turns ->
//!    `SyncExternalSessionDelta` + re-takeover catch up exact 5 delta entries (`0` duplicates,
//!    `0` gaps) + `SqliteClientReplicaStore` parity.
//! 3. `scenario-22-zero-copy-5mib-redaction-bench` (`SR-10-CPU`):
//!    5 MiB mixed-secret external JSONL scanned zero-copy (`Cow<'a, str>`, 0 `serde_json::Value`)
//!    and `SecretRedactor`-scrubbed in `< 40 ms` with `0` leaked secret tokens.

use cc_adapters::{
    ExternalScannerConfig, ExternalSessionScanner, MockScenarioId, ScriptedMockHarness,
    scan_jsonl_file_zero_copy,
};
use cc_crypto::SecretRedactor;
use cc_db::{
    ClientReplicaStore, HostStore, SqliteClientReplicaStore, SqliteHostStore, StoredSessionRecord,
};
use cc_engine::{
    MinimalTaskStreamPump, ProjectCommandOutcome, ProjectManager, ProjectManagerConfig,
    StreamCommandOutcome, TaskCommandOutcome, TaskManager, TaskManagerConfig, WorktreeLeaseManager,
};
use cc_protocol::{
    ClientCommand, ClientCommandEnvelope, DomainEvent, EffortLevel, ErrorCode, ExecutorTriple,
    HarnessKind, PermissionLevel, RoleSlot, WorkMode,
};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;

fn temp_dir_unique(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "cc-agent-rs-s22-{label}-{}",
        Uuid::now_v7()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn init_git_repo(dir: &Path) {
    let run = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .expect("git cmd");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run(&["init", "-b", "main"]);
    run(&["config", "user.email", "s22-test@cc-agent-rs.local"]);
    run(&["config", "user.name", "S22 Test"]);
    std::fs::create_dir_all(dir.join("src")).expect("src dir");
    std::fs::write(dir.join("src/lib.rs"), "pub fn health() -> bool { true }\n").expect("lib.rs");
    run(&["add", "."]);
    run(&["commit", "-m", "init"]);
}

fn cmd_env(host_id: &str, client_pubkey: &str, command: ClientCommand) -> ClientCommandEnvelope {
    ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: host_id.to_owned(),
        client_pubkey_hex: client_pubkey.to_owned(),
        issued_at_ms: 1_760_000_000_000,
        command,
        ed25519_sig_hex: None,
    }
}

async fn wait_for_idle<S: HostStore>(
    pump: &MinimalTaskStreamPump<S, ScriptedMockHarness>,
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
async fn scenario_22_external_discovery_incremental_cache_noise_filter_and_lock_guard() {
    let tmp = temp_dir_unique("discovery-lock");
    let repo_dir = tmp.join("repo-alpha");
    std::fs::create_dir_all(&repo_dir).expect("repo");
    init_git_repo(&repo_dir);

    let codex_dir = tmp.join("codex-sessions");
    let claude_dir = tmp.join("claude-projects");
    let droid_dir = tmp.join("droid-sessions");
    let agy_dir = tmp.join("agy-brain");
    for d in [&codex_dir, &claude_dir, &droid_dir, &agy_dir] {
        std::fs::create_dir_all(d).expect("cli dir");
    }

    let host_id = "host-s22-disc";
    let store = Arc::new(SqliteHostStore::open_in_memory(host_id).expect("host store"));

    // Seed a self-managed native Claude session so discovery MUST filter it out!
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
                    name: Some("repo-alpha".into()),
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
    let TaskCommandOutcome::TaskCreated { task: native_task, .. } = task_mgr
        .handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::CreateTask {
                    project_id: project.project_id.clone(),
                    title: "Self-managed native task".into(),
                    work_mode: WorkMode::Worktree,
                    base_branch: Some("main".into()),
                    permission_level: Some(PermissionLevel::Supervised),
                    triple: ExecutorTriple {
                        harness: HarnessKind::Claude,
                        model_id: "claude-opus-5-5".into(),
                        effort: EffortLevel::High,
                    },
                    channel_id: Some("default".into()),
                    team_template_id: None,
                },
            ),
            1_100,
        )
        .await
        .expect("create native task")
    else {
        panic!("expected TaskCreated");
    };
    store
        .upsert_session(StoredSessionRecord {
            session_id: "sess-native-managed".into(),
            task_id: native_task.task_id.clone(),
            role_slot: RoleSlot::Implementer,
            session_kind: "managed".into(),
            triple: native_task.default_triple.clone(),
            channel_id: "default".into(),
            permission_level: PermissionLevel::Supervised,
            external_thread_id: Some("claude-self-managed-999".into()),
            context_usage_pct: 10.0,
            lineage_bridge_json: "{}".into(),
            switched_from_id: None,
            switched_to_id: None,
            status: "idle".into(),
            updated_at_ms: 1_200,
        })
        .await
        .expect("upsert native session");

    // 1. Write 4 external JSONL transcripts + 1 probe noise (< 1 user message) + 1 self-managed session
    let secret_ant = concat!("sk-", "ant-api03-ExternalPreviewSecret77889900");
    let repo_str = repo_dir.to_string_lossy();

    // (a) Self-managed Claude log (MUST be filtered out)
    std::fs::write(
        claude_dir.join("claude-self-managed-999.jsonl"),
        format!(
            "{{\"type\":\"user\",\"sessionId\":\"claude-self-managed-999\",\"cwd\":\"{repo_str}\",\"gitBranch\":\"main\",\"message\":{{\"role\":\"user\",\"content\":\"managed inside app\"}}}}\n"
        ),
    )
    .expect("write self-managed");

    // (b) Empty probe noise with 0 user messages (MUST be filtered out)
    std::fs::write(
        codex_dir.join("probe-empty.jsonl"),
        format!(
            "{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"codex-probe-0\",\"cwd\":\"{repo_str}\"}}}}\n{{\"type\":\"system\",\"text\":\"health ping\"}}\n"
        ),
    )
    .expect("write probe");

    // (c) Locked external Claude session (locked via live PID in companion `.lock` file!)
    let claude_locked_log = claude_dir.join("claude-ext-locked.jsonl");
    std::fs::write(
        &claude_locked_log,
        format!(
            "{{\"type\":\"user\",\"sessionId\":\"claude-ext-locked\",\"cwd\":\"{repo_str}\",\"gitBranch\":\"feat/auth-refresh\",\"message\":{{\"role\":\"user\",\"content\":\"修复 JWT refresh 并发竞态 token={secret_ant}\"}}}}\n\
             {{\"type\":\"assistant\",\"sessionId\":\"claude-ext-locked\",\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"text\",\"text\":\"已定位到 refresh mutex 重入点，建议加单飞行锁。\"}}]}}}}\n"
        ),
    )
    .expect("write locked claude");
    let claude_lock_file = claude_dir.join("claude-ext-locked.jsonl.lock");
    std::fs::write(&claude_lock_file, format!("{}", std::process::id())).expect("write live pid lock");

    // (d) Unlocked external Codex session
    let codex_free_log = codex_dir.join("codex-ext-free.jsonl");
    std::fs::write(
        &codex_free_log,
        format!(
            "{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"codex-ext-free\",\"cwd\":\"{repo_str}\",\"git\":{{\"branch\":\"feat/zero-copy\"}}}}}}\n\
             {{\"type\":\"message\",\"role\":\"user\",\"text\":\"重构外部日志扫描器为零拷贝 Cow\"}}\n\
             {{\"type\":\"message\",\"role\":\"assistant\",\"text\":\"已完成 64 KiB BufReader 改造。\"}}\n"
        ),
    )
    .expect("write codex free");

    // (e) Unlocked external Droid & AGY sessions
    std::fs::write(
        droid_dir.join("droid-ext-1.jsonl"),
        format!("{{\"session_id\":\"droid-ext-1\",\"cwd\":\"{repo_str}\",\"branch\":\"fix/boot\",\"role\":\"user\",\"text\":\"排查 Droid 冷启动超时\"}}\n"),
    )
    .expect("write droid");
    let agy_sub = agy_dir.join("agy-conv-1");
    std::fs::create_dir_all(&agy_sub).expect("agy sub");
    std::fs::write(
        agy_sub.join("transcript.jsonl"),
        format!("{{\"cwd\":\"{repo_str}\",\"branch\":\"feat/acp\",\"role\":\"user\",\"text\":\"验证 AGY ACP 外部接管\"}}\n"),
    )
    .expect("write agy");

    let scanner = Arc::new(ExternalSessionScanner::new(ExternalScannerConfig {
        codex_dir: Some(codex_dir),
        claude_dir: Some(claude_dir),
        droid_dir: Some(droid_dir),
        agy_dir: Some(agy_dir),
        preview_entry_limit: 40,
        recent_write_lock_window: Duration::from_secs(0),
    }));

    let adapter = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Claude,
        MockScenarioId::Scenario22ExternalDiscoveryAndLockGuard,
    ));
    let pump = MinimalTaskStreamPump::new(host_id, Arc::clone(&store), adapter)
        .with_external_scanner(Arc::clone(&scanner));

    // Scan 1: discovers exact 4 external sessions (excludes self-managed + empty probe noise)
    let discovered = pump.list_external_sessions().await.expect("list external");
    assert_eq!(discovered.len(), 4, "must discover 4 external sessions across 4 harnesses");
    let ids: Vec<&str> = discovered.iter().map(|s| s.external_id.as_str()).collect();
    assert!(!ids.contains(&"claude-self-managed-999"));
    assert!(!ids.contains(&"codex-probe-0"));
    assert!(ids.contains(&"claude-ext-locked"));
    assert!(ids.contains(&"codex-ext-free"));
    assert!(ids.contains(&"droid-ext-1"));
    assert!(ids.contains(&"agy-conv-1"));

    let parses_after_first = scanner.parse_count();
    assert!(parses_after_first >= 4);

    // Scan 2 with zero file mutations -> 100% mtime+byte_len cache hits (0 additional file parses!)
    let discovered_cached = pump.list_external_sessions().await.expect("list cached");
    assert_eq!(discovered_cached.len(), 4);
    assert_eq!(
        scanner.parse_count(),
        parses_after_first,
        "unchanged files MUST skip re-parsing via mtime + byte_len cache"
    );

    // Preview locked Claude session: MUST scrub secret_ant AND report locked_by_external == true!
    let preview = pump
        .preview_external_session("claude-ext-locked", HarnessKind::Claude)
        .await
        .expect("preview locked");
    assert!(preview.summary.locked_by_external);
    assert_eq!(preview.resume_command, "claude --resume claude-ext-locked");
    assert!(!preview.summary.title.contains(secret_ant));
    assert!(preview.entries.iter().all(|e| !e.text.contains(secret_ant)));
    assert!(preview.entries.iter().any(|e| e.text.contains("[REDACTED]")));

    // Attempt takeover while original terminal holds active PID lock -> MUST fail with EXTERNAL_SESSION_LOCKED!
    let locked_err = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-ios",
                ClientCommand::TakeoverExternalSession {
                    external_id: "claude-ext-locked".into(),
                    harness: HarnessKind::Claude,
                },
            ),
            2_000,
        )
        .await
        .expect_err("locked session must reject takeover");
    assert_eq!(locked_err.code, ErrorCode::ExternalSessionLocked);
    assert_eq!(
        locked_err.summary,
        "原终端仍在使用该会话，已切换为只读预览以防冲突"
    );
    assert_eq!(locked_err.recovery.label, "刷新锁状态");

    // Release external PID lock (user exits CLI in terminal) -> refresh preview -> unlocked!
    std::fs::remove_file(&claude_lock_file).expect("remove lock");
    let refreshed = pump
        .preview_external_session("claude-ext-locked", HarnessKind::Claude)
        .await
        .expect("preview unlocked");
    assert!(!refreshed.summary.locked_by_external);

    // TOCTOU race simulation: lock re-acquired right before TakeoverExternalSession -> blocked again!
    scanner.set_simulated_lock(HarnessKind::Claude, "claude-ext-locked", true);
    let toctou_err = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-ios",
                ClientCommand::TakeoverExternalSession {
                    external_id: "claude-ext-locked".into(),
                    harness: HarnessKind::Claude,
                },
            ),
            2_100,
        )
        .await
        .expect_err("TOCTOU re-lock must block takeover");
    assert_eq!(toctou_err.code, ErrorCode::ExternalSessionLocked);
    scanner.set_simulated_lock(HarnessKind::Claude, "claude-ext-locked", false);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn scenario_22_takeover_dual_device_dedup_handoff_release_and_delta_catchup() {
    let tmp = temp_dir_unique("takeover-delta");
    let repo_dir = tmp.join("repo-delta");
    std::fs::create_dir_all(&repo_dir).expect("repo");
    init_git_repo(&repo_dir);

    let codex_dir = tmp.join("codex-sessions");
    std::fs::create_dir_all(&codex_dir).expect("codex dir");
    let codex_log = codex_dir.join("codex-ext-77.jsonl");
    let repo_str = repo_dir.to_string_lossy();
    std::fs::write(
        &codex_log,
        format!(
            "{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"codex-ext-77\",\"cwd\":\"{repo_str}\",\"git\":{{\"branch\":\"feat/s22-delta\"}}}}}}\n\
             {{\"type\":\"message\",\"role\":\"user\",\"text\":\"先梳理外部会话字节游标方案\"}}\n\
             {{\"type\":\"message\",\"role\":\"assistant\",\"text\":\"已记录初始游标与幂等去重表设计。\"}}\n"
        ),
    )
    .expect("write codex log");

    let host_id = "host-s22-delta";
    let store = Arc::new(SqliteHostStore::open_in_memory(host_id).expect("host store"));
    let replica = SqliteClientReplicaStore::open_in_memory().expect("replica store");

    let scanner = Arc::new(ExternalSessionScanner::new(ExternalScannerConfig {
        codex_dir: Some(codex_dir),
        claude_dir: None,
        droid_dir: None,
        agy_dir: None,
        preview_entry_limit: 40,
        recent_write_lock_window: Duration::from_secs(0),
    }));
    let adapter = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Codex,
        MockScenarioId::Scenario22TakeoverReleaseAndDeltaSync,
    ));
    let pump = MinimalTaskStreamPump::new(host_id, Arc::clone(&store), adapter)
        .with_external_scanner(Arc::clone(&scanner));

    // 1. Desktop takes over external Codex session -> auto-registers local repo + creates managed Task
    let takeover_out = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::TakeoverExternalSession {
                    external_id: "codex-ext-77".into(),
                    harness: HarnessKind::Codex,
                },
            ),
            1_000,
        )
        .await
        .expect("takeover ok");
    let StreamCommandOutcome::ExternalSessionTakenOver {
        task_id,
        external_id,
        harness,
        delta_items,
        ..
    } = takeover_out
    else {
        panic!("expected ExternalSessionTakenOver, got {takeover_out:?}");
    };
    assert_eq!(external_id, "codex-ext-77");
    assert_eq!(harness, HarnessKind::Codex);
    assert_eq!(delta_items, 2);

    // 2. Concurrent iOS device attempts takeover on the exact same external session -> single-task dedup!
    let sibling_out = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-ios",
                ClientCommand::TakeoverExternalSession {
                    external_id: "codex-ext-77".into(),
                    harness: HarnessKind::Codex,
                },
            ),
            1_050,
        )
        .await
        .expect("sibling takeover converges");
    assert!(
        matches!(sibling_out, StreamCommandOutcome::DuplicateIgnored { .. }),
        "concurrent takeover on active external session must converge without duplicate task"
    );
    let all_tasks = store.list_tasks(None).await.expect("list tasks");
    assert_eq!(all_tasks.len(), 1, "must create strictly 1 managed task");
    let managed_task = &all_tasks[0];
    let ext_info = managed_task
        .external_takeover
        .as_ref()
        .expect("external_takeover hydrated");
    assert!(!ext_info.released);
    assert_eq!(ext_info.resume_command, "codex resume codex-ext-77");
    assert!(ext_info.synced_cursor_bytes > 0);

    // 3. Continue managed turn on taken-over task + verify S-21 cross-harness `/handoff` compatibility!
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-ios",
            ClientCommand::SendTurn {
                task_id: task_id.clone(),
                prompt: "手机端接管后继续补单测".into(),
                mentions: Vec::new(),
                asset_hashes: Vec::new(),
                expected_last_turn_seq: None,
            },
        ),
        2_000,
    )
    .await
    .expect("managed turn ok");
    wait_for_idle(&pump, &task_id).await;

    // Cross-harness `/handoff` Codex -> Claude MUST preserve external_takeover metadata (`S-22` §一 #3)
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-ios",
            ClientCommand::SwitchExecutor {
                task_id: task_id.clone(),
                target: ExecutorTriple {
                    harness: HarnessKind::Claude,
                    model_id: "claude-opus-5-5".into(),
                    effort: EffortLevel::High,
                },
                channel_id: Some("default".into()),
                enable_safe_switchback: false,
            },
        ),
        3_000,
    )
    .await
    .expect("cross-harness handoff on taken-over task ok");
    let after_handoff = store
        .get_task(&task_id)
        .await
        .expect("get task")
        .expect("exists");
    assert_eq!(after_handoff.default_triple.harness, HarnessKind::Claude);
    assert_eq!(
        after_handoff
            .external_takeover
            .as_ref()
            .map(|e| e.external_id.as_str()),
        Some("codex-ext-77")
    );

    // Regression (S-22 §一 #1): post-/handoff self-managed Claude thread MUST be filtered out of discovery!
    if let Some(mut active_claude_sess) = store
        .get_active_session(&task_id, RoleSlot::Implementer)
        .await
        .expect("get claude session")
    {
        active_claude_sess.external_thread_id = Some("claude-handoff-managed-thread".into());
        store
            .upsert_session(active_claude_sess)
            .await
            .expect("record managed claude thread id");
    }
    let (managed_ids, taken_map) = cc_engine::collect_external_session_index(store.as_ref())
        .await
        .expect("collect index");
    assert!(
        managed_ids.contains(&(HarnessKind::Claude, "claude-handoff-managed-thread".into())),
        "post-/handoff managed Claude session must be filtered out as self-managed"
    );
    assert_eq!(
        taken_map.get(&(HarnessKind::Codex, "codex-ext-77".into())),
        Some(&task_id),
        "original taken-over Codex external session must stay mapped to task_id"
    );

    // 4. Release back to local terminal CLI -> marks released = true & returns official resume command
    let release_out = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::ReleaseExternalSession {
                    task_id: task_id.clone(),
                },
            ),
            4_000,
        )
        .await
        .expect("release ok");
    assert!(matches!(
        release_out,
        StreamCommandOutcome::ExternalSessionReleased {
            ref resume_command,
            ..
        } if resume_command == "codex resume codex-ext-77"
    ));
    let after_release = store
        .get_task(&task_id)
        .await
        .expect("get released task")
        .expect("exists");
    assert!(
        after_release
            .external_takeover
            .as_ref()
            .expect("ext")
            .released
    );

    // 5. Simulate user returning to external terminal and appending 5 new dialogue entries (including a secret!)
    let leaked_ghp = concat!("gh", "p_ExternalAppendSecret1234567890abcd");
    {
        let mut f = OpenOptions::new()
            .append(true)
            .open(&codex_log)
            .expect("open append");
        writeln!(
            f,
            r#"{{"type":"message","role":"user","text":"外部第1轮：补充错误码断言 {leaked_ghp}"}}"#
        )
        .expect("w1");
        writeln!(
            f,
            r#"{{"type":"message","role":"assistant","text":"外部第1轮回复：已补充 EXTERNAL_SESSION_LOCKED 断言。"}}"#
        )
        .expect("w2");
        writeln!(
            f,
            r#"{{"type":"message","role":"user","text":"外部第2轮：再加一个游标幂等检查"}}"#
        )
        .expect("w3");
        writeln!(
            f,
            r#"{{"type":"message","role":"assistant","text":"外部第2轮回复：已确认字节游标单调递增。"}}"#
        )
        .expect("w4");
        writeln!(
            f,
            r#"{{"type":"message","role":"user","text":"外部第3轮：准备切回手机查看结果"}}"#
        )
        .expect("w5");
        f.flush().expect("flush");
    }

    // Trigger byte-cursor delta sync -> catches up exact 5 new entries, 0 duplicates, 0 secret leaks!
    let sync_out = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-ios",
                ClientCommand::SyncExternalSessionDelta {
                    task_id: task_id.clone(),
                },
            ),
            5_000,
        )
        .await
        .expect("delta sync ok");
    assert!(matches!(
        sync_out,
        StreamCommandOutcome::ExternalSessionDeltaSynced { delta_items: 5, .. }
    ));

    // Re-running delta sync with no new external writes returns 0 duplicates!
    let sync_again = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-ios",
                ClientCommand::SyncExternalSessionDelta {
                    task_id: task_id.clone(),
                },
            ),
            5_100,
        )
        .await
        .expect("second delta sync ok");
    assert!(matches!(
        sync_again,
        StreamCommandOutcome::ExternalSessionDeltaSynced { delta_items: 0, .. }
    ));

    // Verify all emitted events replicate cleanly to ClientReplicaStore with 0 secret leaks!
    let all_events = store.replay_since(0, 500).await.expect("replay");
    let delta_ev = all_events
        .iter()
        .find_map(|e| match &e.event {
            DomainEvent::ExternalSessionSynced {
                delta_items: 5,
                appended_entries,
                ..
            } => Some(appended_entries.clone()),
            _ => None,
        })
        .expect("delta event with 5 appended entries");
    assert_eq!(delta_ev.len(), 5);
    assert!(delta_ev.iter().all(|e| !e.text.contains(leaked_ghp)));
    assert!(delta_ev[0].text.contains("[REDACTED]"));

    replica
        .apply_replica_batch(host_id, all_events)
        .await
        .expect("apply replica");
    let replica_tasks = replica.list_tasks(host_id, None).await.expect("replica tasks");
    assert_eq!(replica_tasks.len(), 1);
    let rep_ext = replica_tasks[0]
        .external_takeover
        .as_ref()
        .expect("replica external_takeover hydrated");
    assert_eq!(rep_ext.external_id, "codex-ext-77");
    assert!(rep_ext.released);
    assert_eq!(rep_ext.resume_command, "codex resume codex-ext-77");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn scenario_22_zero_copy_5mib_redaction_bench_sr10_cpu() {
    let tmp = temp_dir_unique("5mib-sr10");
    let log_path = tmp.join("claude-5mib.jsonl");

    let secret_ant = concat!("sk-", "ant-api03-SR10CpuGateSecret1122334455");
    let secret_proj = concat!("sk-", "proj-SR10CpuGateOpenAI6677889900");

    let mut f = std::fs::File::create(&log_path).expect("create 5mib");
    let clean = r#"{"type":"assistant","sessionId":"claude-sr10-5m","cwd":"/Users/gordon/workspace/cc-agent-rs","gitBranch":"main","message":{"role":"assistant","content":[{"type":"text","text":"Zero-copy Cow<str> scan verifying SR-10-CPU throughput exceeds 300 MiB/s with 64 KiB buffered reader and zero serde_json::Value allocations."}]}}"#;
    let dirty = format!(
        r#"{{"type":"user","sessionId":"claude-sr10-5m","cwd":"/Users/gordon/workspace/cc-agent-rs","gitBranch":"main","message":{{"role":"user","content":"Audit keys {secret_ant} and {secret_proj}"}}}}"#
    );
    let mut written = 0usize;
    let mut i = 0usize;
    while written < 5 * 1024 * 1024 {
        if i.is_multiple_of(300) {
            writeln!(f, "{dirty}").expect("dirty");
            written += dirty.len() + 1;
        } else {
            writeln!(f, "{clean}").expect("clean");
            written += clean.len() + 1;
        }
        i += 1;
    }
    f.flush().expect("flush");
    drop(f);

    let redactor = SecretRedactor::new();
    let _warm = scan_jsonl_file_zero_copy(&log_path, HarnessKind::Claude, &redactor, 40)
        .expect("warm scan");

    let started = Instant::now();
    let report = scan_jsonl_file_zero_copy(&log_path, HarnessKind::Claude, &redactor, 40)
        .expect("bench scan");
    let elapsed = started.elapsed();

    assert!(report.byte_len >= 5 * 1024 * 1024);
    assert_eq!(report.external_id, "claude-sr10-5m");
    assert!(!report.title.contains(secret_ant));
    assert!(!report.title.contains(secret_proj));
    for entry in &report.entries {
        assert!(!entry.text.contains(secret_ant));
        assert!(!entry.text.contains(secret_proj));
    }
    assert!(
        elapsed < Duration::from_millis(40),
        "SR-10-CPU 5 MiB zero-copy redaction took {:?} (> 40 ms)",
        elapsed
    );

    let _ = std::fs::remove_dir_all(&tmp);
}
