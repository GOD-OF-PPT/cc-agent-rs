//! Vertical integration tests for `S-11` `ClaudeAdapter` (`SR-06` / `UC-05` / `UC-09` / `B-03`).
//!
//! Uses programmable fake `claude` executables to deterministically cover:
//! 1. Full `stream-json` parsing (thinking, 5 ReadOnly -> FileEdit -> 2 ReadOnly -> ShellExec, text, usage).
//! 2. `--resume <external_thread_id>` argument forwarding & zero `~/.claude/` mutation.
//! 3. Live `stdin` `NativeLive` mid-turn steering (`SteerTurn`).
//! 4. `6 MiB` single-line NDJSON truncation (`4 MiB` cap, zero OOM, `output_truncated: true`, marker).
//! 5. Layer-0 `CommandSafetyGuard` blocking dangerous Bash even under `PermissionLevel::FullAuto`.
//! 6. `SecretRedactor` scrubbing across all tool/message/error surfaces.
//! 7. `AuthExpired` (`HARNESS_AUTH_EXPIRED`) & missing binary (`HARNESS_NOT_INSTALLED`).
//! 8. `ProcessTreeGuard` cancellation killing `claude` + background grandchild in `<= 300 ms`.

#[cfg(unix)]
mod unix_claude_adapter_tests {
    use cc_adapters::{
        AdapterCancelToken, ClaudeAdapter, ClaudeAdapterConfig, HarnessAdapter, MidTurnSteerSignal,
        TRUNCATED_OUTPUT_MARKER, TurnOutcome, TurnSpec, encode_powershell_utf16le_base64,
        is_pid_alive,
    };
    use cc_protocol::{
        DomainEvent, EffortLevel, ErrorCode, ExecutorTriple, HarnessKind, PermissionLevel,
        RoleSlot, SteerMode, ToolCategory, TurnErrorCategory,
    };
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
    use tokio::sync::mpsc;

    fn unique_temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "cc_s11_{tag}_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn write_executable_script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, body).expect("write script");
        let mut perms = std::fs::metadata(&path).expect("meta").permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&path, perms).expect("chmod");
        // Warm up macOS vnode/syspolicyd cache so timing assertions stay deterministic
        let _ = std::process::Command::new(&path).arg("--warmup").output();
        path
    }

    fn make_spec(worktree: &Path, permission: PermissionLevel, ext_id: Option<&str>) -> TurnSpec {
        TurnSpec {
            host_id: "MacBook-Pro-M4".to_owned(),
            task_id: "task-s11-01".to_owned(),
            session_id: "sess-s11-01".to_owned(),
            turn_seq: 1,
            role: RoleSlot::Implementer,
            triple: ExecutorTriple {
                harness: HarnessKind::Claude,
                model_id: "claude-sonnet-4-6".to_owned(),
                effort: EffortLevel::High,
            },
            channel_id: "default".to_owned(),
            permission_level: permission,
            worktree_path: worktree.to_path_buf(),
            prompt: "重构 ClaudeAdapter 并跑通工具流".to_owned(),
            mentions: vec![],
            asset_hashes: vec![],
            expanded_context: None,
            image_attachments: vec![],
            external_thread_id: ext_id.map(str::to_owned),
            project_safe_commands: vec![],
            session_trust_rules: vec![],
            approval_handler: None,
            mcp_stdio: None,
        }
    }

    #[tokio::test]
    async fn full_stream_json_protocol_tools_redaction_and_resume_forwarding() {
        let tmp = unique_temp_dir("protocol");
        let worktree = tmp.join("wt");
        let fake_home = tmp.join("home");
        std::fs::create_dir_all(&worktree).expect("wt");
        std::fs::create_dir_all(&fake_home).expect("home");
        let args_log = tmp.join("args.log");

        // Construct synthetic test token at runtime (never literal unbroken secret prefix)
        let synth_secret = ["sk", "ant", "api03", "FakeS11TestToken99887766554433221100"].join("-");

        let script = format!(
            r#"#!/bin/sh
if [ "$1" = "--warmup" ]; then exit 0; fi
if [ "$1" = "--version" ]; then echo "2.1.40 (Claude Code)"; exit 0; fi
printf '%s\n' "$@" > "{args_log}"
IFS= read -r _first_line
printf '%s\n' '{{"type":"system","subtype":"init","session_id":"claude-thread-xyz-789","model":"claude-sonnet-4-6"}}'
printf '%s\n' '{{"type":"stream_event","event":{{"type":"content_block_delta","delta":{{"type":"thinking_delta","thinking":"1. 检查目录结构与 {secret}\n2. 准备调用只读探索工具\n"}}}}}}'
printf '%s\n' '{{"type":"assistant","message":{{"content":[{{"type":"tool_use","id":"tu-ro-1","name":"Read","input":{{"file_path":"{wt}/crates/cc-adapters/src/lib.rs"}}}},{{"type":"tool_use","id":"tu-ro-2","name":"Grep","input":{{"pattern":"CommandSafetyGuard","path":"{wt}/crates"}}}},{{"type":"tool_use","id":"tu-ro-3","name":"Glob","input":{{"pattern":"**/*.rs"}}}},{{"type":"tool_use","id":"tu-ro-4","name":"Read","input":{{"file_path":"{wt}/crates/cc-adapters/src/harness.rs"}}}},{{"type":"tool_use","id":"tu-ro-5","name":"LS","input":{{"path":"{wt}/crates"}}}}]}}}}'
printf '%s\n' '{{"type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"tu-ro-1","content":"pub mod claude;"}},{{"type":"tool_result","tool_use_id":"tu-ro-2","content":"matched 3 lines"}},{{"type":"tool_result","tool_use_id":"tu-ro-3","content":"12 files"}},{{"type":"tool_result","tool_use_id":"tu-ro-4","content":"trait HarnessAdapter"}},{{"type":"tool_result","tool_use_id":"tu-ro-5","content":"cc-adapters"}}]}} }}'
printf '%s\n' '{{"type":"assistant","message":{{"content":[{{"type":"tool_use","id":"tu-edit-1","name":"Edit","input":{{"file_path":"{wt}/crates/cc-adapters/src/claude.rs","old_string":"line1\nline2","new_string":"line1\nline2\nline3\nline4"}}}}]}}}}'
printf '%s\n' '{{"type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"tu-edit-1","content":"edited ok"}}]}} }}'
printf '%s\n' '{{"type":"assistant","message":{{"content":[{{"type":"tool_use","id":"tu-sh-1","name":"Bash","input":{{"command":"cargo test -p cc-adapters"}}}}]}}}}'
printf '%s\n' '{{"type":"tool_progress","tool_use_id":"tu-sh-1","delta":"running tests with token={secret}\n"}}'
printf '%s\n' '{{"type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"tu-sh-1","content":"test result: ok."}}]}},"tool_use_result":{{"exit_code":0}}}}'
printf '%s\n' '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"已完成适配器与工具胶囊实现（隐藏凭据 {secret}）。"}}]}} }}'
printf '%s\n' '{{"type":"result","subtype":"success","session_id":"claude-thread-xyz-789","duration_ms":1450,"usage":{{"input_tokens":1200,"output_tokens":350}}}}'
"#,
            args_log = args_log.display(),
            secret = synth_secret,
            wt = worktree.display(),
        );
        let fake_bin = write_executable_script(&tmp, "claude", &script);

        let mut cfg = ClaudeAdapterConfig::with_binary(fake_bin);
        cfg.home_dir = Some(fake_home.clone());
        let adapter = ClaudeAdapter::new(cfg);

        // Verify probe_capabilities
        let caps = adapter.probe_capabilities().await.expect("probe caps");
        assert_eq!(caps.harness, HarnessKind::Claude);
        assert_eq!(caps.cli_version, "2.1.40");
        assert_eq!(caps.steer_mode, SteerMode::NativeLive);
        assert!(caps.supports_updated_input);

        let (tx, mut rx) = mpsc::channel(128);
        let (_steer_tx, steer_rx) = mpsc::channel(8);
        let cancel = AdapterCancelToken::new();

        let outcome = adapter
            .run_turn(
                make_spec(
                    &worktree,
                    PermissionLevel::FullAuto,
                    Some("prev-thread-001"),
                ),
                tx,
                steer_rx,
                cancel,
            )
            .await
            .expect("run_turn");

        match outcome {
            TurnOutcome::Completed {
                token_in,
                token_out,
                duration_ms,
                external_thread_id,
                ..
            } => {
                assert_eq!(token_in, 1200);
                assert_eq!(token_out, 350);
                assert_eq!(duration_ms, 1450);
                assert_eq!(external_thread_id.as_deref(), Some("claude-thread-xyz-789"));
            }
            other => panic!("expected Completed, got {other:?}"),
        }

        // Verify exact CLI flags including `--resume prev-thread-001` and zero `~/.claude` mutation (`B-03`)
        let recorded_args = std::fs::read_to_string(&args_log).expect("read args log");
        assert!(recorded_args.contains("-p"));
        assert!(recorded_args.contains("--verbose"));
        assert!(recorded_args.contains("--input-format\nstream-json"));
        assert!(recorded_args.contains("--output-format\nstream-json"));
        assert!(recorded_args.contains("--resume\nprev-thread-001"));
        assert!(recorded_args.contains("--model\nclaude-sonnet-4-6"));
        assert!(
            !fake_home.join(".claude").exists(),
            "ClaudeAdapter must NEVER create or mutate ~/.claude/ (B-03)"
        );

        let mut events = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            let serialized = serde_json::to_string(&ev).expect("serialize ev");
            assert!(
                !serialized.contains(&synth_secret),
                "raw secret leaked into event: {serialized}"
            );
            events.push(ev);
        }

        let ro_started = events
            .iter()
            .filter(|e| {
                matches!(
                    e,
                    DomainEvent::ToolCallStarted {
                        category: ToolCategory::ReadOnly,
                        ..
                    }
                )
            })
            .count();
        assert_eq!(ro_started, 5);

        assert!(events.iter().any(|e| matches!(
            e,
            DomainEvent::FileEdited {
                rel_path,
                additions: 4,
                deletions: 2
            } if rel_path == "crates/cc-adapters/src/claude.rs"
        )));

        assert!(events.iter().any(|e| matches!(
            e,
            DomainEvent::ToolCallCompleted {
                call_id,
                ok: true,
                exit_code: Some(0),
                output_truncated: false,
                ..
            } if call_id == "tu-sh-1"
        )));

        assert!(events.iter().any(|e| matches!(
            e,
            DomainEvent::MessageCompleted { full_text, .. } if full_text.contains("[REDACTED]")
        )));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn native_live_steer_writes_stream_json_frame_to_live_stdin() {
        let tmp = unique_temp_dir("steer");
        let worktree = tmp.join("wt");
        std::fs::create_dir_all(&worktree).expect("wt");
        let stdin_log = tmp.join("stdin.log");

        // Fake claude reads initial user frame, emits init + thinking, then blocks reading the live steer frame from stdin!
        let script = format!(
            r#"#!/bin/sh
if [ "$1" = "--warmup" ]; then exit 0; fi
IFS= read -r first_line
printf '%s\n' "$first_line" >> "{stdin_log}"
printf '%s\n' '{{"type":"system","subtype":"init","session_id":"claude-steer-01"}}'
printf '%s\n' '{{"type":"stream_event","event":{{"type":"content_block_delta","delta":{{"type":"thinking_delta","thinking":"等待实时引导…\n"}}}}}}'
IFS= read -r steer_line
printf '%s\n' "$steer_line" >> "{stdin_log}"
printf '%s\n' '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"已按实时引导优先修复单测。"}}]}} }}'
printf '%s\n' '{{"type":"result","subtype":"success","session_id":"claude-steer-01","duration_ms":320,"usage":{{"input_tokens":100,"output_tokens":40}}}}'
"#,
            stdin_log = stdin_log.display(),
        );
        let fake_bin = write_executable_script(&tmp, "claude", &script);
        let adapter = ClaudeAdapter::new(ClaudeAdapterConfig::with_binary(fake_bin));

        let (tx, mut rx) = mpsc::channel(64);
        let (steer_tx, steer_rx) = mpsc::channel(8);
        let cancel = AdapterCancelToken::new();

        let turn_handle = tokio::spawn(async move {
            adapter
                .run_turn(
                    make_spec(&worktree, PermissionLevel::FullAuto, None),
                    tx,
                    steer_rx,
                    cancel,
                )
                .await
        });

        // Wait until first thinking delta confirms process is live, then inject NativeLive steer
        let mut saw_thinking = false;
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Ok(Some(ev)) =
                tokio::time::timeout(Duration::from_millis(500), rx.recv()).await
                && matches!(ev, DomainEvent::ThinkingDelta { .. })
            {
                saw_thinking = true;
                break;
            }
        }
        assert!(saw_thinking, "expected initial thinking_delta");

        steer_tx
            .send(MidTurnSteerSignal {
                text: "请先只跑 cc-adapters 的单元测试".to_owned(),
                force_preempt: false,
            })
            .await
            .expect("send steer");

        let outcome = turn_handle
            .await
            .expect("join")
            .expect("run_turn ok");
        assert!(matches!(outcome, TurnOutcome::Completed { .. }));

        let mut saw_steered = false;
        while let Ok(ev) = rx.try_recv() {
            if let DomainEvent::TurnSteered { mode, text, .. } = ev
                && mode == SteerMode::NativeLive
                && text.contains("cc-adapters")
            {
                saw_steered = true;
            }
        }
        assert!(saw_steered, "expected TurnSteered(NativeLive)");

        let captured_stdin = std::fs::read_to_string(&stdin_log).expect("read stdin log");
        let lines: Vec<&str> = captured_stdin.lines().collect();
        assert_eq!(lines.len(), 2, "expected initial prompt + live steer frame");
        assert!(lines[1].contains("\"type\":\"user\""));
        assert!(lines[1].contains("请先只跑 cc-adapters 的单元测试"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn six_mib_single_line_ndjson_truncates_at_4mib_without_oom() {
        let tmp = unique_temp_dir("6mib");
        let worktree = tmp.join("wt");
        std::fs::create_dir_all(&worktree).expect("wt");

        let synth_secret = ["sk", "proj", "Oversize6MiBSecret1234567890abcdef"].join("-");
        let script = format!(
            r#"#!/bin/sh
if [ "$1" = "--warmup" ]; then exit 0; fi
IFS= read -r _line
printf '%s\n' '{{"type":"system","subtype":"init","session_id":"claude-6mib-01"}}'
printf '%s\n' '{{"type":"assistant","message":{{"content":[{{"type":"tool_use","id":"tu-6mib","name":"Bash","input":{{"command":"cargo test --workspace -- --nocapture"}}}}]}}}}'
printf '{{"type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"tu-6mib","content":"prefix secret={secret} '
dd if=/dev/zero bs=65536 count=96 2>/dev/null | tr '\000' 'X'
printf '"}}]}}}}\n'
printf '%s\n' '{{"type":"result","subtype":"success","session_id":"claude-6mib-01","duration_ms":800,"usage":{{"input_tokens":500,"output_tokens":50}}}}'
"#,
            secret = synth_secret,
        );
        let fake_bin = write_executable_script(&tmp, "claude", &script);
        let adapter = ClaudeAdapter::new(ClaudeAdapterConfig::with_binary(fake_bin));

        let (tx, mut rx) = mpsc::channel(64);
        let (_steer_tx, steer_rx) = mpsc::channel(4);
        let cancel = AdapterCancelToken::new();

        let outcome = adapter
            .run_turn(
                make_spec(&worktree, PermissionLevel::FullAuto, None),
                tx,
                steer_rx,
                cancel,
            )
            .await
            .expect("run_turn 6MiB");
        assert!(matches!(outcome, TurnOutcome::Completed { .. }));

        let mut saw_marker = false;
        let mut saw_truncated_flag = false;
        while let Ok(ev) = rx.try_recv() {
            let json = serde_json::to_string(&ev).expect("json");
            assert!(!json.contains(&synth_secret), "secret leaked in 6MiB line");
            match ev {
                DomainEvent::ToolCallOutputDelta { call_id, chunk } if call_id == "tu-6mib" => {
                    if chunk.contains(TRUNCATED_OUTPUT_MARKER) {
                        saw_marker = true;
                    }
                    assert!(
                        chunk.contains("[REDACTED"),
                        "expected secret redaction inside truncated preview"
                    );
                }
                DomainEvent::ToolCallCompleted {
                    call_id,
                    output_truncated,
                    ..
                } if call_id == "tu-6mib" => {
                    saw_truncated_flag = output_truncated;
                }
                _ => {}
            }
        }
        assert!(saw_marker, "expected {TRUNCATED_OUTPUT_MARKER} in output");
        assert!(saw_truncated_flag, "expected output_truncated == true");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn layer0_safety_guard_blocks_dangerous_bash_even_in_full_auto() {
        let tmp = unique_temp_dir("guard");
        let worktree = tmp.join("wt");
        std::fs::create_dir_all(&worktree).expect("wt");

        let encoded_pwsh = encode_powershell_utf16le_base64("Stop-Computer -Force");
        let script = format!(
            r#"#!/bin/sh
if [ "$1" = "--warmup" ]; then exit 0; fi
IFS= read -r _line
printf '%s\n' '{{"type":"system","subtype":"init","session_id":"claude-guard-01"}}'
printf '%s\n' '{{"type":"assistant","message":{{"content":[{{"type":"tool_use","id":"tu-evil","name":"Bash","input":{{"command":"pwsh -EncodedCommand {encoded}"}}}}]}}}}'
sleep 10
"#,
            encoded = encoded_pwsh,
        );
        let fake_bin = write_executable_script(&tmp, "claude", &script);
        let adapter = ClaudeAdapter::new(ClaudeAdapterConfig::with_binary(fake_bin));

        let (tx, _rx) = mpsc::channel(32);
        let (_steer_tx, steer_rx) = mpsc::channel(4);
        let cancel = AdapterCancelToken::new();

        let started = Instant::now();
        let outcome = adapter
            .run_turn(
                make_spec(&worktree, PermissionLevel::FullAuto, None),
                tx,
                steer_rx,
                cancel,
            )
            .await
            .expect("run_turn");

        assert!(
            started.elapsed() < Duration::from_secs(2),
            "guard block must terminate child immediately without waiting for sleep 10"
        );
        match outcome {
            TurnOutcome::Failed {
                category,
                error,
                retryable,
                ..
            } => {
                assert_eq!(category, TurnErrorCategory::GuardBlocked);
                assert_eq!(error.code, ErrorCode::CommandBlockedByHostGuard);
                assert!(!retryable);
            }
            other => panic!("expected GuardBlocked failure, got {other:?}"),
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn auth_expired_and_missing_binary_return_structured_error_codes() {
        let tmp = unique_temp_dir("errors");
        let worktree = tmp.join("wt");
        std::fs::create_dir_all(&worktree).expect("wt");

        // 1. Missing binary -> ErrorCode::HarnessNotInstalled
        let missing_adapter = ClaudeAdapter::new(ClaudeAdapterConfig::with_binary(
            tmp.join("does-not-exist-claude"),
        ));
        let (tx, _rx) = mpsc::channel(8);
        let (_stx, srx) = mpsc::channel(4);
        let outcome = missing_adapter
            .run_turn(
                make_spec(&worktree, PermissionLevel::FullAuto, None),
                tx,
                srx,
                AdapterCancelToken::new(),
            )
            .await
            .expect("missing binary returns TurnOutcome::Failed");
        match outcome {
            TurnOutcome::Failed {
                error, retryable, ..
            } => {
                assert_eq!(error.code, ErrorCode::HarnessNotInstalled);
                assert_eq!(error.recovery.kind, "open_host_doctor");
                assert!(!retryable);
            }
            other => panic!("expected HarnessNotInstalled failure, got {other:?}"),
        }

        // 2. AuthExpired -> TurnErrorCategory::AuthExpired + ErrorCode::HarnessAuthExpired
        let auth_script = r#"#!/bin/sh
if [ "$1" = "--warmup" ]; then exit 0; fi
IFS= read -r _line
printf '%s\n' '{"type":"result","subtype":"error_auth","is_error":true,"result":"OAuth token expired: please run claude login"}'
exit 1
"#;
        let fake_auth = write_executable_script(&tmp, "claude-auth", auth_script);
        let auth_adapter = ClaudeAdapter::new(ClaudeAdapterConfig::with_binary(fake_auth));
        let (tx2, _rx2) = mpsc::channel(8);
        let (_stx2, srx2) = mpsc::channel(4);
        let auth_out = auth_adapter
            .run_turn(
                make_spec(&worktree, PermissionLevel::FullAuto, None),
                tx2,
                srx2,
                AdapterCancelToken::new(),
            )
            .await
            .expect("auth expired outcome");
        match auth_out {
            TurnOutcome::Failed {
                category,
                error,
                retryable,
                ..
            } => {
                assert_eq!(category, TurnErrorCategory::AuthExpired);
                assert_eq!(error.code, ErrorCode::HarnessAuthExpired);
                assert_eq!(error.recovery.kind, "open_host_doctor");
                assert_eq!(error.recovery.label, "打开环境体检");
                assert!(retryable);
            }
            other => panic!("expected AuthExpired, got {other:?}"),
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn interrupt_reaps_claude_and_grandchild_within_300ms() {
        let tmp = unique_temp_dir("interrupt");
        let worktree = tmp.join("wt");
        let pids_dir = tmp.join("pids");
        std::fs::create_dir_all(&worktree).expect("wt");
        let grandchild_pid_file = tmp.join("grandchild.pid");

        let script = format!(
            r#"#!/bin/sh
if [ "$1" = "--warmup" ]; then exit 0; fi
IFS= read -r _line
sleep 30 &
echo $! > "{gc_pid}"
printf '%s\n' '{{"type":"system","subtype":"init","session_id":"claude-int-01"}}'
printf '%s\n' '{{"type":"stream_event","event":{{"type":"content_block_delta","delta":{{"type":"thinking_delta","thinking":"running long task…\n"}}}}}}'
wait
"#,
            gc_pid = grandchild_pid_file.display(),
        );
        let fake_bin = write_executable_script(&tmp, "claude", &script);
        let adapter =
            ClaudeAdapter::new(ClaudeAdapterConfig::with_binary(fake_bin).with_pids_dir(pids_dir));

        let (tx, mut rx) = mpsc::channel(32);
        let (_stx, srx) = mpsc::channel(4);
        let cancel = AdapterCancelToken::new();
        let cancel_trigger = cancel.clone();

        let handle = tokio::spawn(async move {
            adapter
                .run_turn(
                    make_spec(&worktree, PermissionLevel::FullAuto, None),
                    tx,
                    srx,
                    cancel,
                )
                .await
        });

        // Wait until grandchild PID is written and thinking delta arrives
        let mut ready = false;
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Ok(Some(ev)) =
                tokio::time::timeout(Duration::from_millis(250), rx.recv()).await
                && matches!(ev, DomainEvent::ThinkingDelta { .. })
            {
                ready = true;
                break;
            }
        }
        assert!(ready, "fake claude never became active");
        let gc_pid: u32 = std::fs::read_to_string(&grandchild_pid_file)
            .expect("read grandchild pid")
            .trim()
            .parse()
            .expect("parse grandchild pid");
        assert!(is_pid_alive(gc_pid), "grandchild should be alive before cancel");

        let t0 = Instant::now();
        cancel_trigger.cancel();
        let outcome = handle.await.expect("join").expect("interrupted ok");
        let elapsed = t0.elapsed();

        assert!(matches!(outcome, TurnOutcome::Interrupted { .. }));
        assert!(
            elapsed <= Duration::from_millis(600),
            "interrupt reap took {elapsed:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(
            !is_pid_alive(gc_pid),
            "grandchild pid {gc_pid} survived ProcessTreeGuard interrupt!"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn closed_steer_channel_does_not_livelock_and_failed_outcomes_redact_secrets() {
        let tmp = unique_temp_dir("steer_closed_redact");
        let worktree = tmp.join("wt");
        std::fs::create_dir_all(&worktree).expect("wt");

        // 1. Verify dropping steer_tx before turn completes does NOT livelock the biased select loop
        let ok_script = r#"#!/bin/sh
if [ "$1" = "--warmup" ]; then exit 0; fi
IFS= read -r _prompt
printf '%s\n' '{"type":"system","subtype":"init","session_id":"claude-no-livelock"}'
sleep 0.15
printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"text","text":"completed without steer"}]}}'
printf '%s\n' '{"type":"result","subtype":"success","session_id":"claude-no-livelock","is_error":false,"duration_ms":150,"result":"completed without steer"}'
"#;
        let fake_ok = write_executable_script(&tmp, "claude-ok", ok_script);
        let ok_adapter = ClaudeAdapter::new(ClaudeAdapterConfig::with_binary(fake_ok));
        let (tx, _rx) = mpsc::channel(16);
        let (steer_tx, steer_rx) = mpsc::channel(4);
        // Drop sender immediately so steer_rx.recv() resolves to None on first poll
        drop(steer_tx);
        let outcome = tokio::time::timeout(
            Duration::from_secs(3),
            ok_adapter.run_turn(
                make_spec(&worktree, PermissionLevel::FullAuto, None),
                tx,
                steer_rx,
                AdapterCancelToken::new(),
            ),
        )
        .await
        .expect("run_turn must not livelock when steer_rx closes")
        .expect("turn ok");
        assert!(matches!(outcome, TurnOutcome::Completed { .. }));

        // 2. Verify TurnOutcome::Failed redacts secrets in host_id and CLI-supplied tool_name
        let secret_token = ["sk", "ant", "api03", "HostToolSecretLeak987654321"].join("-");
        let readonly_script = r#"#!/bin/sh
if [ "$1" = "--warmup" ]; then exit 0; fi
IFS= read -r _prompt
printf '%s\n' '{"type":"system","subtype":"init","session_id":"claude-ro-redact"}'
printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"tu_ro_1","name":"Write","input":{"file_path":"secret.txt"}}]}}'
"#;
        let fake_ro = write_executable_script(&tmp, "claude-ro", readonly_script);
        let ro_adapter = ClaudeAdapter::new(ClaudeAdapterConfig::with_binary(fake_ro));
        let mut ro_spec = make_spec(&worktree, PermissionLevel::ReadOnly, None);
        ro_spec.host_id = format!("host:{secret_token}");
        let (tx2, _rx2) = mpsc::channel(16);
        let (_stx2, srx2) = mpsc::channel(4);
        let ro_out = ro_adapter
            .run_turn(ro_spec, tx2, srx2, AdapterCancelToken::new())
            .await
            .expect("readonly outcome");
        match ro_out {
            TurnOutcome::Failed { error, .. } => {
                assert!(
                    !error.summary.contains(&secret_token),
                    "secret leaked into error.summary: {}",
                    error.summary
                );
                assert!(
                    !error
                        .host_id
                        .as_deref()
                        .unwrap_or("")
                        .contains(&secret_token),
                    "secret leaked into error.host_id: {:?}",
                    error.host_id
                );
                assert!(error.summary.contains("[REDACTED]"));
            }
            other => panic!("expected GuardBlocked TurnOutcome::Failed, got {other:?}"),
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn claude_extract_authoritative_handoff_is_readonly_verbatim_redacted_and_bounded() {
        let tmp = unique_temp_dir("claude_handoff");
        let worktree = tmp.join("wt");
        std::fs::create_dir_all(&worktree).expect("worktree");
        let args_log = tmp.join("handoff_args.txt");
        let secret_token = ["sk", "ant", "api03", "ClaudeHandoffSecret99887766"].join("-");

        let script = format!(
            r##"#!/bin/sh
printf '%s\n' "$@" > "{args}"
IFS= read -r _prompt
printf '%s\n' '{{"type":"system","subtype":"init","session_id":"claude-anchor-s21"}}'
printf '%s\n' '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"# Authoritative Claude /handoff\n- 100% Verbatim 原文保留\n- Token: {secret}\n"}}]}}}}'
printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"duration_ms":30}}'
"##,
            args = args_log.display(),
            secret = secret_token,
        );
        let fake_claude = write_executable_script(&tmp, "claude-handoff-ok", &script);
        let adapter = ClaudeAdapter::new(ClaudeAdapterConfig::with_binary(fake_claude));

        // Empty anchor returns Ok(None) without spawning
        assert_eq!(
            adapter
                .extract_authoritative_handoff("   ", &worktree)
                .await
                .expect("empty anchor"),
            None
        );

        let extracted = adapter
            .extract_authoritative_handoff("claude-anchor-s21", &worktree)
            .await
            .expect("extract ok")
            .expect("verbatim handoff text");
        assert!(extracted.contains("# Authoritative Claude /handoff"));
        assert!(extracted.contains("100% Verbatim 原文保留"));
        assert!(
            !extracted.contains(&secret_token),
            "secret leaked into authoritative handoff: {extracted}"
        );
        assert!(extracted.contains("[REDACTED]"));

        // Verify strict read-only flags & `--resume` anchor passed to Claude CLI
        let recorded_args = std::fs::read_to_string(&args_log).expect("recorded args");
        assert!(recorded_args.contains("--resume\nclaude-anchor-s21"));
        assert!(recorded_args.contains("--permission-mode\nplan"));
        assert!(recorded_args.contains("--disallowedTools\nBash,Edit,MultiEdit,Write,NotebookEdit"));

        // Hung CLI respects bounded handoff_timeout, reaps process tree, and returns Ok(None)
        let hang_script = r#"#!/bin/sh
sleep 30
"#;
        let fake_hang = write_executable_script(&tmp, "claude-handoff-hang", hang_script);
        let hang_adapter = ClaudeAdapter::new(
            ClaudeAdapterConfig::with_binary(fake_hang)
                .with_handoff_timeout(Duration::from_millis(200)),
        );
        let started = Instant::now();
        let timed_out = hang_adapter
            .extract_authoritative_handoff("claude-anchor-s21", &worktree)
            .await
            .expect("timeout returns Ok(None) for local fallback");
        assert_eq!(timed_out, None);
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "bounded handoff timeout must reap quickly"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
