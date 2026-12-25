//! Vertical engine integration tests for `S-17`:
//! - `HARNESS_AUTH_EXPIRED` suspends task safely to `TaskStatus::PausedStandby` preserving prompt & anchor
//! - Premature `ResumeSuspendedTurn` before `agy login` finishes rejects with `HARNESS_AUTH_EXPIRED`
//!   (`仍未检测到有效 AGY 登录态，请确认终端中已完成 agy login`) without losing suspended context
//! - Post-relogin concurrent multi-device `ResumeSuspendedTurn` executes at most once (`S-17` §4.2 row 2)
//!   and resumes via ACP `session/load`
//! - Scoped `/` slash menu for `HarnessKind::Agy` excludes `.claude/commands/*.md` (`CS-02`).

#[cfg(unix)]
mod unix_s17_engine_tests {
    use cc_adapters::{
        AgyAcpAdapter, AgyAcpAdapterConfig, ClaudeAdapter, ClaudeAdapterConfig, DoctorProbeConfig,
        HostDoctorProber, MultiHarnessAdapter,
    };
    use cc_crypto::SecretRedactor;
    use cc_db::{HostMutation, HostStore, SqliteHostStore};
    use cc_engine::{MinimalTaskStreamPump, StreamCommandOutcome, list_scoped_slash_commands};
    use cc_protocol::{
        ClientCommand, ClientCommandEnvelope, DisposalPolicy, DomainEvent, EffortLevel, ErrorCode,
        ExecutorTriple, HarnessKind, PermissionLevel, ProjectSummary, TaskDetail, TaskStatus,
        WorkMode,
    };
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};
    use uuid::Uuid;

    fn unique_tmp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("cc_s17_eng_{tag}_{}_{}", std::process::id(), nanos));
        std::fs::create_dir_all(&dir).expect("create tmp dir");
        dir
    }

    fn write_exec(path: &Path, body: &str) {
        std::fs::write(path, body).expect("write script");
        let mut perms = std::fs::metadata(path).expect("meta").permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(path, perms).expect("chmod");
    }

    #[tokio::test]
    async fn s17_auth_expired_suspends_to_paused_standby_and_resumes_once_after_relogin() {
        let base = unique_tmp_dir("auth_resume");
        let bin_dir = base.join("bin");
        let home_dir = base.join("home");
        let wt_dir = base.join("worktree");
        std::fs::create_dir_all(&bin_dir).unwrap();
        std::fs::create_dir_all(&home_dir).unwrap();
        std::fs::create_dir_all(&wt_dir).unwrap();
        // Initialize a real Git repo in `wt_dir` so `turn_checkpoints` is durably populated
        // and late-replay `TaskAlreadyIdle` rejection is proven even with existing checkpoints.
        std::fs::write(wt_dir.join("README.md"), "# s17 auth resume test\n").unwrap();
        for args in [
            vec!["init", "-b", "main"],
            vec!["config", "user.name", "cc-agent-test"],
            vec!["config", "user.email", "test@cc-agent.local"],
            vec!["add", "."],
            vec!["commit", "-m", "init"],
        ] {
            let status = std::process::Command::new("git")
                .args(&args)
                .current_dir(&wt_dir)
                .status()
                .expect("run git setup");
            assert!(status.success(), "git {args:?} failed");
        }

        let auth_marker = base.join("agy-logged-in.flag");
        let wire_log = base.join("agy-wire.jsonl");
        let agy_bin = bin_dir.join("agy");

        let script = format!(
            r#"#!/usr/bin/env python3
import json, os, sys, time

MARKER = r"{marker}"
WIRE_LOG = r"{wire_log}"

if len(sys.argv) >= 2 and sys.argv[1] == "--version":
    print("agy 1.6.1")
    sys.exit(0)
if len(sys.argv) >= 3 and sys.argv[1] == "auth" and sys.argv[2] == "status":
    if os.path.exists(MARKER):
        print("authenticated")
        sys.exit(0)
    print("not logged in", file=sys.stderr)
    sys.exit(1)

def emit(obj):
    sys.stdout.write(json.dumps(obj, ensure_ascii=False) + "\n")
    sys.stdout.flush()

session_id = "agy-sess-relogin-77"
while True:
    raw = sys.stdin.readline()
    if not raw:
        break
    line = raw.strip()
    if not line:
        continue
    msg = json.loads(line)
    with open(WIRE_LOG, "a", encoding="utf-8") as f:
        f.write(json.dumps(msg) + "\n")
    m = msg.get("method")
    rid = msg.get("id")
    params = msg.get("params") or {{}}
    if m == "initialize":
        emit({{"jsonrpc": "2.0", "id": rid, "result": {{"protocolVersion": 1, "agentCapabilities": {{}}, "agentInfo": {{"name": "agy-fake", "version": "1.6.1"}}}}}})
    elif m == "session/new":
        emit({{"jsonrpc": "2.0", "id": rid, "result": {{"sessionId": session_id, "models": {{"currentModelId": "claude-opus-4-6", "availableModels": [{{"modelId": "claude-opus-4-6", "name": "Claude Opus 4.6"}}]}} }}}})
    elif m == "session/load":
        session_id = params.get("sessionId") or session_id
        emit({{"jsonrpc": "2.0", "id": rid, "result": {{"sessionId": session_id}}}})
    elif m == "session/set_model":
        emit({{"jsonrpc": "2.0", "id": rid, "result": {{}}}})
    elif m == "session/prompt":
        if not os.path.exists(MARKER):
            emit({{"jsonrpc": "2.0", "id": rid, "error": {{"code": -32001, "message": "OAuth token expired: agy login required"}}}})
            sys.exit(0)
        time.sleep(0.15)
        text = (params.get("prompt") or [{{}}])[0].get("text", "")
        emit({{"jsonrpc": "2.0", "method": "session/update", "params": {{"sessionId": session_id, "update": {{"sessionUpdate": "agent_message_chunk", "content": {{"type": "text", "text": "Resumed cleanly: " + text}}}}}}}})
        emit({{"jsonrpc": "2.0", "id": rid, "result": {{"stopReason": "end_turn", "usage": {{"inputTokens": 50, "outputTokens": 25}}}}}})
"#,
            marker = auth_marker.display(),
            wire_log = wire_log.display(),
        );
        write_exec(&agy_bin, &script);

        let db_path = base.join("host.db");
        let store = Arc::new(SqliteHostStore::open_file(&db_path, "host-s17").expect("open store"));
        let prober = Arc::new(HostDoctorProber::new(
            DoctorProbeConfig::isolated(vec![bin_dir.clone()], home_dir.clone())
                .with_per_tool_timeout(Duration::from_secs(2))
                .with_overall_timeout(Duration::from_secs(5))
                .with_service_probe(|| true),
        ));
        let multi = Arc::new(
            MultiHarnessAdapter::new(
                ClaudeAdapter::new(ClaudeAdapterConfig::with_binary(bin_dir.join("claude"))),
                AgyAcpAdapter::new(AgyAcpAdapterConfig::with_binary(agy_bin.clone())),
            )
            .with_default_kind(HarnessKind::Agy),
        );
        let pump = Arc::new(
            MinimalTaskStreamPump::new("host-s17", Arc::clone(&store), multi)
                .with_doctor_prober(prober),
        );
        let mut rx = pump.subscribe();

        // Seed project & AGY task
        let now_ms = 1_760_002_000_000;
        let project = ProjectSummary {
            project_id: "proj-s17".to_owned(),
            name: "cc-agent-rs".to_owned(),
            repo_path: wt_dir.to_string_lossy().into_owned(),
            github_repo: None,
            default_branch: "main".to_owned(),
            safe_commands: Vec::new(),
            deploy_command: None,
            max_concurrent: 3,
            fallback_chain: Vec::new(),
            created_at_ms: now_ms,
        };
        store
            .commit_idempotent(
                Uuid::now_v7(),
                "pk-desk",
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
            .expect("reg proj");

        let triple = ExecutorTriple {
            harness: HarnessKind::Agy,
            model_id: "claude-opus-4-6".to_owned(),
            effort: EffortLevel::High,
        };
        let task = TaskDetail {
            host_id: "host-s17".to_owned(),
            task_id: "task-agy-17".to_owned(),
            project_id: "proj-s17".to_owned(),
            title: "验证 AGY 登录过期恢复".to_owned(),
            work_mode: WorkMode::Worktree,
            status: TaskStatus::Queued,
            last_turn_seq: 0,
            permission_level: PermissionLevel::FullAuto,
            default_triple: triple.clone(),
            channel_id: None,
            disposal_policy: DisposalPolicy::CreatePr,
            branch_name: Some("cc/s17".to_owned()),
            base_branch: Some("main".to_owned()),
            worktree_path: Some(wt_dir.to_string_lossy().into_owned()),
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
                "pk-desk",
                HostMutation::CreateTask {
                    task_id: task.task_id.clone(),
                    project_id: task.project_id.clone(),
                    title: task.title.clone(),
                    work_mode: WorkMode::Worktree,
                    branch_name: task.branch_name.clone(),
                    base_branch: task.base_branch.clone(),
                    worktree_path: task.worktree_path.clone(),
                    status: TaskStatus::Queued,
                    permission_level: PermissionLevel::FullAuto,
                    default_triple: triple,
                    channel_id: None,
                    team_template_json: None,
                    created_at_ms: now_ms,
                    event: DomainEvent::TaskCreated { task },
                },
            )
            .await
            .expect("create task");

        // 1. Send turn while unauthenticated -> fails with `HARNESS_AUTH_EXPIRED` and transitions to `PausedStandby`
        let start = pump
            .handle_command(
                ClientCommandEnvelope {
                    client_cmd_id: Uuid::now_v7(),
                    host_id: "host-s17".to_owned(),
                    client_pubkey_hex: "pk-desk".to_owned(),
                    issued_at_ms: now_ms + 10,
                    command: ClientCommand::SendTurn {
                        task_id: "task-agy-17".to_owned(),
                        prompt: "保留这段原始指令并续跑".to_owned(),
                        mentions: Vec::new(),
                        asset_hashes: Vec::new(),
                        expected_last_turn_seq: Some(0),
                    },
                    ed25519_sig_hex: None,
                },
                now_ms + 10,
            )
            .await
            .expect("start turn");
        assert!(matches!(start, StreamCommandOutcome::TurnStarted { turn_seq: 1, .. }));

        // Wait for TurnFailed(AuthExpired)
        let mut saw_auth_expired = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline {
            if let Ok(Ok(ev)) = tokio::time::timeout(Duration::from_millis(500), rx.recv()).await
                && matches!(
                    ev.event,
                    DomainEvent::TurnFailed {
                        category: cc_protocol::TurnErrorCategory::AuthExpired,
                        ..
                    }
                )
            {
                saw_auth_expired = true;
                break;
            }
        }
        assert!(saw_auth_expired, "expected TurnFailed(AuthExpired)");

        let suspended_task = store.get_task("task-agy-17").await.unwrap().unwrap();
        assert_eq!(
            suspended_task.status,
            TaskStatus::PausedStandby,
            "HARNESS_AUTH_EXPIRED must safely suspend task to PausedStandby"
        );

        // 2. Premature mobile resume BEFORE `agy login` finishes -> returns HARNESS_AUTH_EXPIRED with clear guidance
        let premature_err = pump
            .handle_command(
                ClientCommandEnvelope {
                    client_cmd_id: Uuid::now_v7(),
                    host_id: "host-s17".to_owned(),
                    client_pubkey_hex: "pk-ios".to_owned(),
                    issued_at_ms: now_ms + 100,
                    command: ClientCommand::ResumeSuspendedTurn {
                        task_id: "task-agy-17".to_owned(),
                    },
                    ed25519_sig_hex: None,
                },
                now_ms + 100,
            )
            .await
            .expect_err("premature resume must fail while still unauthenticated");
        assert_eq!(premature_err.code, ErrorCode::HarnessAuthExpired);
        assert!(premature_err.summary.contains("agy login"));
        assert_eq!(
            store.get_task("task-agy-17").await.unwrap().unwrap().status,
            TaskStatus::PausedStandby
        );

        // 3. Simulate completing `agy login` in desktop PTY, then fire concurrent resume from Desktop + iOS
        std::fs::write(&auth_marker, "ready").unwrap();
        let resume_cmd_id = Uuid::now_v7();
        let p1 = Arc::clone(&pump);
        let p2 = Arc::clone(&pump);
        let (r1, r2) = tokio::join!(
            p1.handle_command(
                ClientCommandEnvelope {
                    client_cmd_id: resume_cmd_id,
                    host_id: "host-s17".to_owned(),
                    client_pubkey_hex: "pk-desk".to_owned(),
                    issued_at_ms: now_ms + 200,
                    command: ClientCommand::ResumeSuspendedTurn {
                        task_id: "task-agy-17".to_owned(),
                    },
                    ed25519_sig_hex: None,
                },
                now_ms + 200,
            ),
            p2.handle_command(
                ClientCommandEnvelope {
                    client_cmd_id: Uuid::now_v7(),
                    host_id: "host-s17".to_owned(),
                    client_pubkey_hex: "pk-ios".to_owned(),
                    issued_at_ms: now_ms + 201,
                    command: ClientCommand::ResumeSuspendedTurn {
                        task_id: "task-agy-17".to_owned(),
                    },
                    ed25519_sig_hex: None,
                },
                now_ms + 201,
            )
        );
        let started_count = [r1.is_ok(), r2.is_ok()].into_iter().filter(|ok| *ok).count();
        assert_eq!(started_count, 1, "concurrent multi-device resume must start exactly once");

        // Wait for resumed turn completion & verify preserved original prompt was re-dispatched
        let mut resumed_text = String::new();
        let dl2 = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < dl2 {
            if let Ok(Ok(ev)) = tokio::time::timeout(Duration::from_millis(500), rx.recv()).await {
                if let DomainEvent::MessageCompleted { full_text, .. } = ev.event {
                    resumed_text = full_text;
                } else if matches!(ev.event, DomainEvent::TurnCompleted { .. }) {
                    break;
                }
            }
        }
        assert!(resumed_text.contains("保留这段原始指令并续跑"));

        // Verify `external_thread_id` survived `AuthExpired` and resumed via ACP `session/load` (`S-17` §一 #3)
        let wire_content = std::fs::read_to_string(&wire_log).expect("read agy wire log");
        assert!(
            wire_content.contains("\"method\": \"session/load\"")
                || wire_content.contains("\"method\":\"session/load\""),
            "resumed turn must invoke ACP session/load instead of session/new; wire:\n{wire_content}"
        );
        assert!(
            wire_content.contains("agy-sess-relogin-77"),
            "session/load must carry preserved external_thread_id"
        );

        // Verify refreshed `HostDoctorReport` was durably persisted in SQLite (`SaveHostDoctorReport`)
        let persisted_doc = store
            .get_host_doctor_report()
            .await
            .expect("get doctor report")
            .expect("persisted doctor report");
        let probe_items: Vec<cc_protocol::HostToolProbeItem> =
            serde_json::from_str(&persisted_doc.tools_json).expect("decode doctor items");
        assert!(
            probe_items.iter().any(|item| {
                item.tool == cc_protocol::HostToolKind::Agy
                    && item.installed
                    && item.auth_state == cc_protocol::HostToolAuthState::Ready
            }),
            "persisted HostDoctorReport must reflect Ready AGY auth state after resume"
        );

        // Confirm durable checkpoints exist for this real Git worktree, then prove late replay
        // of ResumeSuspendedTurn after recovery completed is cleanly rejected (`TaskAlreadyIdle`)
        // without re-executing the completed checkpoint.
        let ckpts = store
            .list_turn_checkpoints("task-agy-17")
            .await
            .expect("list checkpoints");
        assert!(
            !ckpts.is_empty(),
            "real Git worktree must populate turn_checkpoints before late-replay check"
        );
        let replay_err = pump
            .handle_command(
                ClientCommandEnvelope {
                    client_cmd_id: Uuid::now_v7(),
                    host_id: "host-s17".to_owned(),
                    client_pubkey_hex: "pk-ios".to_owned(),
                    issued_at_ms: now_ms + 500,
                    command: ClientCommand::ResumeSuspendedTurn {
                        task_id: "task-agy-17".to_owned(),
                    },
                    ed25519_sig_hex: None,
                },
                now_ms + 500,
            )
            .await
            .expect_err("non-suspended idle task must reject late resume replay");
        assert_eq!(replay_err.code, ErrorCode::TaskAlreadyIdle);

        // 4. Slash menu isolation (`FD-2` §2.4 / `CS-02`): AGY excludes `.claude/commands/*.md`
        std::fs::create_dir_all(wt_dir.join(".claude/commands")).unwrap();
        std::fs::write(wt_dir.join(".claude/commands/claude-only.md"), "Claude only").unwrap();
        std::fs::create_dir_all(wt_dir.join(".agy/commands")).unwrap();
        std::fs::write(wt_dir.join(".agy/commands/agy-custom.md"), "AGY custom").unwrap();
        let redactor = SecretRedactor::new();
        let agy_slash = list_scoped_slash_commands(&wt_dir, HarnessKind::Agy, &redactor);
        assert!(agy_slash.iter().any(|i| i.name == "/agy-custom"));
        assert!(!agy_slash.iter().any(|i| i.name == "/claude-only"));

        let _ = std::fs::remove_dir_all(&base);
    }
}
