//! Vertical `cc-engine` integration test for `S-11`:
//! Verifies `MinimalTaskStreamPump` + `SqliteHostStore` + `ClaudeAdapter` end-to-end:
//! - Hydrates task `worktree_path`, `default_triple`, `permission_level` from SQLite `tasks`
//! - Persists `sessions.external_thread_id` on Turn 1 without any schema migration
//! - Automatically forwards `--resume <external_thread_id>` to `ClaudeAdapter` on Turn 2
//! - Survives pump restart by reloading `sessions.external_thread_id` from SQLite!

#[cfg(unix)]
mod unix_claude_resume_tests {
    use cc_db::{HostMutation, HostStore, SqliteHostStore};
    use cc_engine::{ClaudeAdapter, ClaudeAdapterConfig, MinimalTaskStreamPump};
    use cc_protocol::{
        ClientCommand, ClientCommandEnvelope, DisposalPolicy, DomainEvent, EffortLevel,
        ExecutorTriple, HarnessKind, PermissionLevel, ProjectSummary, RoleSlot, TaskDetail,
        TaskStatus, WorkMode,
    };
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};
    use uuid::Uuid;

    fn unique_temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "cc_s11_engine_{tag}_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn write_script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, body).expect("write script");
        let mut perms = std::fs::metadata(&path).expect("meta").permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&path, perms).expect("chmod");
        let _ = std::process::Command::new(&path).arg("--warmup").output();
        path
    }

    #[tokio::test]
    async fn multi_turn_claude_pump_persists_external_thread_id_and_passes_resume() {
        let tmp = unique_temp_dir("resume");
        let worktree = tmp.join("wt-task-01");
        std::fs::create_dir_all(&worktree).expect("worktree dir");
        let call_log = tmp.join("invocations.log");

        let script = format!(
            r#"#!/bin/sh
if [ "$1" = "--warmup" ]; then exit 0; fi
printf 'PWD=%s ARGS=%s\n' "$(pwd)" "$*" >> "{log}"
IFS= read -r _line
printf '%s\n' '{{"type":"system","subtype":"init","session_id":"claude-persisted-thread-42"}}'
printf '%s\n' '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"turn ok"}}]}} }}'
printf '%s\n' '{{"type":"result","subtype":"success","session_id":"claude-persisted-thread-42","duration_ms":120,"usage":{{"input_tokens":1000,"output_tokens":200}}}}'
"#,
            log = call_log.display(),
        );
        let fake_claude = write_script(&tmp, "claude", &script);

        let store = Arc::new(SqliteHostStore::open_in_memory("host-mac-01").expect("open store"));
        let now_ms = 1_760_000_000_000i64;

        // Seed project & task in SQLite SSoT (reusing S-08/S-09 schema, zero migrations)
        let project = ProjectSummary {
            project_id: "proj-01".to_owned(),
            name: "cc-agent-rs".to_owned(),
            repo_path: worktree.to_string_lossy().into_owned(),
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
                "pubkey-client-1",
                HostMutation::RegisterProject {
                    project_id: project.project_id.clone(),
                    name: project.name.clone(),
                    repo_path: project.repo_path.clone(),
                    github_repo: None,
                    default_branch: "main".to_owned(),
                    fallback_chain: Vec::new(),
                    created_at_ms: now_ms,
                    event: DomainEvent::ProjectRegistered { project },
                },
            )
            .await
            .expect("register project");

        let triple = ExecutorTriple {
            harness: HarnessKind::Claude,
            model_id: "claude-sonnet-4-6".to_owned(),
            effort: EffortLevel::High,
        };
        let task = TaskDetail {
            host_id: "host-mac-01".to_owned(),
            task_id: "task-wt-01".to_owned(),
            project_id: "proj-01".to_owned(),
            title: "验证 ClaudeAdapter resume 持久化".to_owned(),
            work_mode: WorkMode::Worktree,
            status: TaskStatus::Queued,
            last_turn_seq: 0,
            permission_level: PermissionLevel::FullAuto,
            default_triple: triple.clone(),
            channel_id: None,
            disposal_policy: DisposalPolicy::CreatePr,
            branch_name: Some("cc/claude-resume-01".to_owned()),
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
            created_at_ms: now_ms,
            updated_at_ms: now_ms,
        };
        store
            .commit_idempotent(
                Uuid::now_v7(),
                "pubkey-client-1",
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
                    default_triple: triple.clone(),
                    channel_id: None,
                    team_template_json: None,
                    created_at_ms: now_ms,
                    event: DomainEvent::TaskCreated { task },
                },
            )
            .await
            .expect("create task");

        let adapter = Arc::new(ClaudeAdapter::new(ClaudeAdapterConfig::with_binary(
            fake_claude,
        )));

        // Turn 1 on Pump #1
        let pump1 = MinimalTaskStreamPump::new("host-mac-01", Arc::clone(&store), Arc::clone(&adapter));
        let mut rx1 = pump1.subscribe();
        pump1
            .handle_command(
                ClientCommandEnvelope {
                    client_cmd_id: Uuid::now_v7(),
                    host_id: "host-mac-01".to_owned(),
                    client_pubkey_hex: "pubkey-client-1".to_owned(),
                    issued_at_ms: now_ms + 10,
                    command: ClientCommand::SendTurn {
                        task_id: "task-wt-01".to_owned(),
                        prompt: "第一轮分析仓库".to_owned(),
                        mentions: vec![],
                        asset_hashes: vec![],
                        expected_last_turn_seq: Some(0),
                    },
                    ed25519_sig_hex: None,
                },
                now_ms + 10,
            )
            .await
            .expect("turn 1 start");

        let mut turn1_done = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline {
            if let Ok(Ok(ev)) =
                tokio::time::timeout(Duration::from_millis(500), rx1.recv()).await
                && matches!(ev.event, DomainEvent::TurnCompleted { turn_seq: 1, .. })
            {
                turn1_done = true;
                break;
            }
        }
        assert!(turn1_done, "Turn 1 must emit TurnCompleted");

        // Verify SQLite `sessions.external_thread_id` was durably persisted!
        let stored = store
            .get_active_session("task-wt-01", RoleSlot::Implementer)
            .await
            .expect("query active session")
            .expect("session row exists");
        assert_eq!(
            stored.external_thread_id.as_deref(),
            Some("claude-persisted-thread-42")
        );
        assert_eq!(stored.status, "idle");

        // Turn 2 on a brand-new Pump #2 (simulating daemon restart) MUST auto-pass `--resume claude-persisted-thread-42`!
        let pump2 = MinimalTaskStreamPump::new("host-mac-01", Arc::clone(&store), adapter);
        let mut rx2 = pump2.subscribe();
        pump2
            .handle_command(
                ClientCommandEnvelope {
                    client_cmd_id: Uuid::now_v7(),
                    host_id: "host-mac-01".to_owned(),
                    client_pubkey_hex: "pubkey-client-1".to_owned(),
                    issued_at_ms: now_ms + 500,
                    command: ClientCommand::SendTurn {
                        task_id: "task-wt-01".to_owned(),
                        prompt: "第二轮继续修复".to_owned(),
                        mentions: vec![],
                        asset_hashes: vec![],
                        expected_last_turn_seq: None,
                    },
                    ed25519_sig_hex: None,
                },
                now_ms + 500,
            )
            .await
            .expect("turn 2 start");

        let mut turn2_done = false;
        let deadline2 = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline2 {
            if let Ok(Ok(ev)) =
                tokio::time::timeout(Duration::from_millis(500), rx2.recv()).await
                && matches!(ev.event, DomainEvent::TurnCompleted { .. })
            {
                turn2_done = true;
                break;
            }
        }
        assert!(turn2_done, "Turn 2 must emit TurnCompleted");

        let log_text = std::fs::read_to_string(&call_log).expect("read call log");
        let lines: Vec<&str> = log_text.lines().collect();
        assert_eq!(lines.len(), 2, "expected 2 CLI invocations");
        assert!(!lines[0].contains("--resume"), "Turn 1 should not pass --resume");
        assert!(
            lines[1].contains("--resume claude-persisted-thread-42"),
            "Turn 2 must pass persisted --resume anchor, got: {}",
            lines[1]
        );
        let canonical_wt = std::fs::canonicalize(&worktree)
            .unwrap_or_else(|_| worktree.clone())
            .to_string_lossy()
            .into_owned();
        assert!(
            lines[0].contains(&canonical_wt) || lines[0].contains("wt-task-01"),
            "Turn 1 must execute in task worktree cwd, got: {}",
            lines[0]
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
