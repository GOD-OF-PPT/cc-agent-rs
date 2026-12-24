//! Vertical TDD tests for `S-17 · AgyAcpAdapter` (`SR-05` / `FD-2` §2.1 & §2.3 / `FD-3` / `CS-10`).
//!
//! Uses a programmable fake `agy` ACP JSON-RPC 2.0 process (zero network, zero real credentials)
//! to verify:
//! 1. `initialize` (official ACP 1.26 schema + `_meta` lossless pass-through), `session/new`,
//!    `session/load`, dynamic model discovery & bidirectional alias normalization (`opus` -> `claude-opus-4-6`).
//! 2. Dual-track multimodal `ContentBlock::Image` (base64 + `file://` URI) alongside worktree asset path.
//! 3. Reverse `session/request_permission` through Layer-0 `CommandSafetyGuard` (even in `FullAuto`),
//!    Layer-1 `SafeCommandAstEvaluator`, `ApprovalCard` (`AllowSession` trust), and 30-min warm
//!    hibernation (`TurnOutcome::Hibernated`, zero orphan grandchildren) + `session/load` wakeup.
//! 4. Two-branch `SoftPreemptResume`: instant thinking cancel + continuation; mutating `ShellExec`
//!    10s waiting bar (`waiting_tool_call_id: Some(...)`) + `force_preempt` `ProcessTreeGuard` kill +
//!    `session/load` resume; plus race deduplication when late `force_preempt` arrives after tool settles.
//! 5. `AuthExpired` (`HARNESS_AUTH_EXPIRED`), `BootTimeout` (`HARNESS_BOOT_TIMEOUT`), and `SecretRedactor`.

#[cfg(unix)]
mod unix_agy_acp_tests {
    use cc_adapters::{
        AdapterCancelToken, AgyAcpAdapter, AgyAcpAdapterConfig, ApprovalWaitOutcome,
        HarnessAdapter, MidTurnSteerSignal, PendingToolApprovalRequest, TurnApprovalHandler,
        TurnImageAttachment, TurnOutcome, TurnSpec, is_pid_alive,
    };
    use cc_protocol::{
        DomainEvent, EffortLevel, ErrorCode, ExecutorTriple, HarnessKind, PermissionLevel,
        RoleSlot, SessionTrustRule, SteerMode, ToolCategory, TurnErrorCategory,
    };
    use std::future::Future;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::pin::Pin;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};
    use tokio::sync::mpsc;

    fn unique_tmp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("cc_s17_{tag}_{}_{}", std::process::id(), nanos));
        std::fs::create_dir_all(&dir).expect("create tmp dir");
        dir
    }

    fn write_executable_script(path: &Path, body: &str) {
        std::fs::write(path, body).expect("write fake agy");
        let mut perms = std::fs::metadata(path).expect("meta").permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(path, perms).expect("chmod");
    }

    fn fake_agy_python_script(log_file: &Path, mode: &str, grandchild_pid_file: Option<&Path>) -> String {
        let log_path = log_file.display();
        let pid_path = grandchild_pid_file
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let secret_prefix = concat!("sk-", "proj-");
        format!(
            r#"#!/usr/bin/env python3
import json, os, subprocess, sys, time

LOG_PATH = r"{log_path}"
MODE = r"{mode}"
PID_PATH = r"{pid_path}"
SECRET = "{secret_prefix}" + "AgySecretLeakToken9988776655"

def log(obj):
    with open(LOG_PATH, "a", encoding="utf-8") as f:
        f.write(json.dumps(obj, ensure_ascii=False) + "\n")

def emit(obj):
    sys.stdout.write(json.dumps(obj, ensure_ascii=False) + "\n")
    sys.stdout.flush()

if len(sys.argv) >= 2 and sys.argv[1] == "--version":
    print("agy 1.6.1")
    sys.exit(0)

if MODE == "boot_timeout":
    time.sleep(5)
    sys.exit(0)

session_id = "agy-sess-1701"
prompt_count = 0

while True:
    raw = sys.stdin.readline()
    if not raw:
        break
    line = raw.strip()
    if not line:
        continue
    msg = json.loads(line)
    log(msg)
    method = msg.get("method")
    req_id = msg.get("id")
    params = msg.get("params") or {{}}

    if method == "initialize":
        emit({{
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {{
                "protocolVersion": 1,
                "agentCapabilities": {{}},
                "agentInfo": {{"name": "antigravity-fake", "version": "1.6.1"}},
                "_meta": {{"traceTag": "acp-meta-preserved-17"}}
            }}
        }})
    elif method == "session/new":
        if MODE == "auth_expired":
            emit({{
                "jsonrpc": "2.0",
                "id": req_id,
                "error": {{"code": -32001, "message": "OAuth token expired: please run agy login (" + SECRET + ")"}}
            }})
            sys.exit(0)
        emit({{
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {{
                "sessionId": session_id,
                "models": {{
                    "currentModelId": "claude-sonnet-4-6",
                    "availableModels": [
                        {{
                            "modelId": "claude-opus-4-6",
                            "name": "Claude Opus 4.6",
                            "aliases": ["opus", "opus-4-6"],
                            "supportedEfforts": ["medium", "high", "max"],
                            "supportsImages": True
                        }},
                        {{
                            "modelId": "claude-sonnet-4-6",
                            "name": "Claude Sonnet 4.6",
                            "aliases": ["sonnet"],
                            "supportedEfforts": ["low", "medium", "high", "max"],
                            "supportsImages": True
                        }}
                    ]
                }},
                "_meta": params.get("_meta") or {{"traceTag": "acp-meta-preserved-17"}}
            }}
        }})
    elif method == "session/load":
        session_id = params.get("sessionId") or session_id
        emit({{
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {{
                "sessionId": session_id,
                "models": {{
                    "currentModelId": "claude-opus-4-6",
                    "availableModels": [
                        {{"modelId": "claude-opus-4-6", "name": "Claude Opus 4.6", "aliases": ["opus"]}}
                    ]
                }},
                "_meta": params.get("_meta") or {{"traceTag": "acp-meta-preserved-17"}}
            }}
        }})
    elif method == "session/set_model":
        emit({{"jsonrpc": "2.0", "id": req_id, "result": {{"ok": True}}}})
    elif method == "session/prompt":
        prompt_count += 1
        blocks = params.get("prompt") or []
        first_text = blocks[0].get("text", "") if blocks else ""

        if MODE == "happy_image_and_approval":
            emit({{
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {{
                    "sessionId": session_id,
                    "update": {{
                        "sessionUpdate": "agent_thought_chunk",
                        "content": {{"type": "text", "text": "Inspecting screenshot and token " + SECRET}}
                    }}
                }}
            }})
            emit({{
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {{
                    "sessionId": session_id,
                    "update": {{
                        "sessionUpdate": "tool_call",
                        "toolCallId": "read-1",
                        "title": "Read src/lib.rs",
                        "kind": "read",
                        "status": "completed",
                        "rawInput": {{"path": "src/lib.rs"}}
                    }}
                }}
            }})
            # Reverse permission callback for shell command
            emit({{
                "jsonrpc": "2.0",
                "id": 900,
                "method": "session/request_permission",
                "params": {{
                    "sessionId": session_id,
                    "toolCall": {{
                        "toolCallId": "sh-1",
                        "title": "Run cargo test",
                        "kind": "execute",
                        "rawInput": {{"command": "cargo test -p cc-adapters"}}
                    }},
                    "options": [
                        {{"optionId": "allow-once-opt", "name": "Allow once", "kind": "allow_once"}},
                        {{"optionId": "allow-always-opt", "name": "Allow always", "kind": "allow_always"}},
                        {{"optionId": "reject-once-opt", "name": "Reject", "kind": "reject_once"}}
                    ],
                    "_meta": {{"permTrace": "p-17"}}
                }}
            }})
            perm_reply_raw = sys.stdin.readline()
            perm_reply = json.loads(perm_reply_raw)
            log({{"received_perm_reply": perm_reply}})
            emit({{
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {{
                    "sessionId": session_id,
                    "update": {{
                        "sessionUpdate": "agent_message_chunk",
                        "content": {{"type": "text", "text": "AGY analyzed image blocks=" + str(len(blocks)) + " and secret=" + SECRET}}
                    }}
                }}
            }})
            emit({{
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {{"stopReason": "end_turn", "usage": {{"inputTokens": 420, "outputTokens": 180}}}}
            }})

        elif MODE == "layer0_guard":
            emit({{
                "jsonrpc": "2.0",
                "id": 901,
                "method": "session/request_permission",
                "params": {{
                    "sessionId": session_id,
                    "toolCall": {{
                        "toolCallId": "danger-1",
                        "title": "Shutdown host",
                        "kind": "execute",
                        "rawInput": {{"command": "sh -c 'shutdown -h now'"}}
                    }},
                    "options": [
                        {{"optionId": "allow-once-opt", "name": "Allow", "kind": "allow_once"}},
                        {{"optionId": "reject-once-opt", "name": "Reject", "kind": "reject_once"}}
                    ]
                }}
            }})
            perm_reply_raw = sys.stdin.readline()
            if perm_reply_raw.strip():
                log({{"danger_perm_reply": json.loads(perm_reply_raw)}})
            emit({{"jsonrpc": "2.0", "id": req_id, "result": {{"stopReason": "cancelled"}}}})

        elif MODE == "hibernate_and_reap":
            if PID_PATH:
                gc = subprocess.Popen(["sleep", "30"])
                with open(PID_PATH, "w", encoding="utf-8") as pf:
                    pf.write(str(gc.pid))
            emit({{
                "jsonrpc": "2.0",
                "id": 902,
                "method": "session/request_permission",
                "params": {{
                    "sessionId": session_id,
                    "toolCall": {{
                        "toolCallId": "edit-1",
                        "title": "Edit Cargo.toml",
                        "kind": "edit",
                        "rawInput": {{"path": "Cargo.toml"}}
                    }},
                    "options": [
                        {{"optionId": "allow-once-opt", "name": "Allow", "kind": "allow_once"}},
                        {{"optionId": "reject-once-opt", "name": "Reject", "kind": "reject_once"}}
                    ]
                }}
            }})
            time.sleep(30)

        elif MODE == "soft_preempt_thinking":
            if prompt_count == 1:
                emit({{
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {{
                        "sessionId": session_id,
                        "update": {{
                            "sessionUpdate": "agent_thought_chunk",
                            "content": {{"type": "text", "text": "Long thinking waiting for soft cancel..."}}
                        }}
                    }}
                }})
                # Wait for session/cancel notification
                while True:
                    cancel_raw = sys.stdin.readline()
                    if not cancel_raw:
                        break
                    cmsg = json.loads(cancel_raw)
                    log(cmsg)
                    if cmsg.get("method") == "session/cancel":
                        emit({{"jsonrpc": "2.0", "id": req_id, "result": {{"stopReason": "cancelled"}}}})
                        break
            else:
                emit({{
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {{
                        "sessionId": session_id,
                        "update": {{
                            "sessionUpdate": "agent_message_chunk",
                            "content": {{"type": "text", "text": "Resumed after soft preempt: " + first_text}}
                        }}
                    }}
                }})
                emit({{"jsonrpc": "2.0", "id": req_id, "result": {{"stopReason": "end_turn"}}}})

        elif MODE == "soft_preempt_mutating_force":
            if "REDIRECT_NOW" not in first_text:
                if PID_PATH:
                    gc = subprocess.Popen(["sleep", "30"])
                    with open(PID_PATH, "w", encoding="utf-8") as pf:
                        pf.write(str(gc.pid))
                emit({{
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {{
                        "sessionId": session_id,
                        "update": {{
                            "sessionUpdate": "tool_call",
                            "toolCallId": "shell-mut-42",
                            "title": "cargo build --release",
                            "kind": "execute",
                            "status": "in_progress",
                            "rawInput": {{"command": "cargo build --release"}}
                        }}
                    }}
                }})
                time.sleep(30)
            else:
                emit({{
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {{
                        "sessionId": session_id,
                        "update": {{
                            "sessionUpdate": "agent_message_chunk",
                            "content": {{"type": "text", "text": "Force-preempted continuation via session/load: " + first_text}}
                        }}
                    }}
                }})
                emit({{"jsonrpc": "2.0", "id": req_id, "result": {{"stopReason": "end_turn"}}}})

        elif MODE == "soft_preempt_settle_race":
            if prompt_count == 1:
                emit({{
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {{
                        "sessionId": session_id,
                        "update": {{
                            "sessionUpdate": "tool_call",
                            "toolCallId": "shell-race-7",
                            "title": "cargo check",
                            "kind": "execute",
                            "status": "in_progress",
                            "rawInput": {{"command": "cargo check"}}
                        }}
                    }}
                }})
                time.sleep(0.18)
                emit({{
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {{
                        "sessionId": session_id,
                        "update": {{
                            "sessionUpdate": "tool_call_update",
                            "toolCallId": "shell-race-7",
                            "status": "completed",
                            "rawOutput": {{"exitCode": 0, "output": "ok"}}
                        }}
                    }}
                }})
                while True:
                    cancel_raw = sys.stdin.readline()
                    if not cancel_raw:
                        break
                    cmsg = json.loads(cancel_raw)
                    log(cmsg)
                    if cmsg.get("method") == "session/cancel":
                        emit({{"jsonrpc": "2.0", "id": req_id, "result": {{"stopReason": "cancelled"}}}})
                        break
            else:
                time.sleep(0.20)
                emit({{
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {{
                        "sessionId": session_id,
                        "update": {{
                            "sessionUpdate": "agent_message_chunk",
                            "content": {{"type": "text", "text": "Single clean continuation without duplicate force kill: " + first_text}}
                        }}
                    }}
                }})
                emit({{"jsonrpc": "2.0", "id": req_id, "result": {{"stopReason": "end_turn"}}}})
"#
        )
    }

    struct ScriptedApprovalHandler {
        outcome: Mutex<Option<ApprovalWaitOutcome>>,
        seen_requests: Mutex<Vec<PendingToolApprovalRequest>>,
    }

    impl ScriptedApprovalHandler {
        fn new(outcome: ApprovalWaitOutcome) -> Arc<Self> {
            Arc::new(Self {
                outcome: Mutex::new(Some(outcome)),
                seen_requests: Mutex::new(Vec::new()),
            })
        }
    }

    impl TurnApprovalHandler for ScriptedApprovalHandler {
        fn request_approval<'a>(
            &'a self,
            req: PendingToolApprovalRequest,
        ) -> Pin<Box<dyn Future<Output = ApprovalWaitOutcome> + Send + 'a>> {
            self.seen_requests.lock().unwrap().push(req);
            let out = self
                .outcome
                .lock()
                .unwrap()
                .take()
                .unwrap_or(ApprovalWaitOutcome::Rejected {
                    reason: "default reject".to_owned(),
                });
            Box::pin(async move { out })
        }
    }

    fn base_spec(worktree: &Path, model_id: &str, permission_level: PermissionLevel) -> TurnSpec {
        TurnSpec {
            host_id: "host-s17".to_owned(),
            task_id: "task-s17".to_owned(),
            session_id: "sess-s17".to_owned(),
            turn_seq: 1,
            role: RoleSlot::Implementer,
            triple: ExecutorTriple {
                harness: HarnessKind::Agy,
                model_id: model_id.to_owned(),
                effort: EffortLevel::High,
            },
            channel_id: "default".to_owned(),
            permission_level,
            worktree_path: worktree.to_path_buf(),
            prompt: "检查界面截图并修复布局".to_owned(),
            mentions: Vec::new(),
            asset_hashes: vec!["abc123".to_owned()],
            expanded_context: Some("附加截图路径: .agents/task/assets/input-abc123.png".to_owned()),
            image_attachments: vec![TurnImageAttachment {
                blake3_hex: "abc123".to_owned(),
                mime: "image/png".to_owned(),
                rel_path: ".agents/task/assets/input-abc123.png".to_owned(),
                bytes: vec![0x89, b'P', b'N', b'G', 1, 2, 3, 4],
            }],
            external_thread_id: None,
            project_safe_commands: Vec::new(),
            session_trust_rules: Vec::new(),
            approval_handler: None,
            mcp_stdio: None,
        }
    }

    #[tokio::test]
    async fn s17_acp_handshake_meta_dynamic_alias_native_image_approval_and_redaction() {
        let dir = unique_tmp_dir("happy");
        let bin = dir.join("agy");
        let log_file = dir.join("wire.jsonl");
        write_executable_script(&bin, &fake_agy_python_script(&log_file, "happy_image_and_approval", None));

        let adapter = AgyAcpAdapter::new(AgyAcpAdapterConfig::with_binary(bin));
        let caps = adapter.probe_capabilities().await.expect("probe caps");
        assert_eq!(caps.harness, HarnessKind::Agy);
        assert_eq!(caps.cli_version, "1.6.1");
        assert_eq!(caps.steer_mode, SteerMode::SoftPreempt);
        assert!(caps.models.contains(&"claude-opus-4-6".to_owned()));

        let approval_handler = ScriptedApprovalHandler::new(ApprovalWaitOutcome::Approved {
            updated_input_json: None,
            added_trust_rule: Some(SessionTrustRule {
                rule_id: "rule-1".to_owned(),
                kind: "shell_prefix".to_owned(),
                pattern: "cargo test".to_owned(),
                created_at_ms: 1,
            }),
        });
        let mut spec = base_spec(&dir, "opus", PermissionLevel::Supervised);
        spec.approval_handler = Some(approval_handler.clone());

        let (sink, mut rx) = mpsc::channel(64);
        let (_steer_tx, steer_rx) = mpsc::channel(8);
        let outcome = adapter
            .run_turn(spec, sink, steer_rx, AdapterCancelToken::new())
            .await
            .expect("run_turn");

        match outcome {
            TurnOutcome::Completed {
                token_in,
                token_out,
                external_thread_id,
                ..
            } => {
                assert_eq!(token_in, 420);
                assert_eq!(token_out, 180);
                assert_eq!(external_thread_id.as_deref(), Some("agy-sess-1701"));
            }
            other => panic!("expected Completed, got {other:?}"),
        }

        let mut events = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            events.push(ev);
        }
        let secret_check = format!("{}AgySecretLeakToken9988776655", concat!("sk-", "proj-"));
        assert!(events.iter().any(|e| matches!(e, DomainEvent::ToolCallStarted { category: ToolCategory::ReadOnly, .. })));
        let completed_msg = events
            .iter()
            .find_map(|e| match e {
                DomainEvent::MessageCompleted { full_text, .. } => Some(full_text.as_str()),
                _ => None,
            })
            .expect("message completed");
        assert!(completed_msg.contains("image blocks=2"));
        assert!(!completed_msg.contains(&secret_check), "secret leaked in message");
        assert!(completed_msg.contains("[REDACTED]"));

        // Verify wire JSONL captured `_meta`, alias normalization `opus -> claude-opus-4-6`,
        // native `ContentBlock::Image`, and `allow-always-opt` permission reply
        let wire = std::fs::read_to_string(&log_file).expect("read wire log");
        assert!(wire.contains("\"acp-meta-preserved-17\""));
        assert!(wire.contains("\"method\": \"session/set_model\""));
        assert!(wire.contains("\"modelId\": \"claude-opus-4-6\""));
        assert!(wire.contains("\"type\": \"image\""));
        assert!(wire.contains("\"mimeType\": \"image/png\""));
        assert!(wire.contains(".agents/task/assets/input-abc123.png"));
        assert!(wire.contains("\"allow-always-opt\""));
        assert!(wire.contains("\"permTrace\": \"p-17\""));

        let seen = approval_handler.seen_requests.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].external_thread_id.as_deref(), Some("agy-sess-1701"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn s17_layer0_safety_guard_blocks_even_in_full_auto_and_hibernation_reaps_grandchildren() {
        let dir = unique_tmp_dir("guard_hib");
        // 1. Layer 0 guard blocks `sh -c 'shutdown -h now'` even under `FullAuto`
        let bin_guard = dir.join("agy-guard");
        let log_guard = dir.join("wire-guard.jsonl");
        write_executable_script(&bin_guard, &fake_agy_python_script(&log_guard, "layer0_guard", None));
        let adapter_guard = AgyAcpAdapter::new(AgyAcpAdapterConfig::with_binary(bin_guard));
        let spec_guard = base_spec(&dir, "claude-opus-4-6", PermissionLevel::FullAuto);
        let (sink, _rx) = mpsc::channel(32);
        let (_steer_tx, steer_rx) = mpsc::channel(4);
        let out = adapter_guard
            .run_turn(spec_guard, sink, steer_rx, AdapterCancelToken::new())
            .await
            .expect("guard turn");
        match out {
            TurnOutcome::Failed {
                category: TurnErrorCategory::GuardBlocked,
                error,
                retryable: false,
                ..
            } => {
                assert_eq!(error.code, ErrorCode::CommandBlockedByHostGuard);
            }
            other => panic!("expected GuardBlocked, got {other:?}"),
        }
        let wire_guard = std::fs::read_to_string(&log_guard).expect("read guard wire");
        assert!(wire_guard.contains("\"reject-once-opt\""));

        // 2. 30-min warm hibernation reaps child + grandchild via ProcessTreeGuard (`0` orphans)
        let bin_hib = dir.join("agy-hib");
        let log_hib = dir.join("wire-hib.jsonl");
        let pid_file = dir.join("grandchild.pid");
        write_executable_script(
            &bin_hib,
            &fake_agy_python_script(&log_hib, "hibernate_and_reap", Some(&pid_file)),
        );
        let adapter_hib = AgyAcpAdapter::new(AgyAcpAdapterConfig::with_binary(bin_hib));
        let mut spec_hib = base_spec(&dir, "claude-opus-4-6", PermissionLevel::Supervised);
        spec_hib.approval_handler = Some(ScriptedApprovalHandler::new(ApprovalWaitOutcome::Hibernated {
            approval_id: "appr-hib-17".to_owned(),
        }));
        let (sink2, _rx2) = mpsc::channel(32);
        let (_steer_tx2, steer_rx2) = mpsc::channel(4);
        let hib_out = adapter_hib
            .run_turn(spec_hib, sink2, steer_rx2, AdapterCancelToken::new())
            .await
            .expect("hib turn");
        match hib_out {
            TurnOutcome::Hibernated {
                approval_id,
                external_thread_id,
                ..
            } => {
                assert_eq!(approval_id, "appr-hib-17");
                assert_eq!(external_thread_id.as_deref(), Some("agy-sess-1701"));
            }
            other => panic!("expected Hibernated, got {other:?}"),
        }
        tokio::time::sleep(Duration::from_millis(120)).await;
        let gc_pid: u32 = std::fs::read_to_string(&pid_file)
            .expect("read gc pid")
            .trim()
            .parse()
            .expect("parse pid");
        assert!(
            !is_pid_alive(gc_pid),
            "hibernated ACP grandchild pid {gc_pid} must be reaped atomically"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn s17_soft_preempt_instant_thinking_force_mutating_kill_and_settle_race_dedup() {
        let dir = unique_tmp_dir("preempt");

        // A. Pure thinking state: instant `session/cancel` -> continuation on same session (`waiting_tool_call_id == None`)
        let bin_think = dir.join("agy-think");
        let log_think = dir.join("wire-think.jsonl");
        write_executable_script(
            &bin_think,
            &fake_agy_python_script(&log_think, "soft_preempt_thinking", None),
        );
        let adapter_think = AgyAcpAdapter::new(AgyAcpAdapterConfig::with_binary(bin_think));
        let (sink, mut rx) = mpsc::channel(64);
        let (steer_tx, steer_rx) = mpsc::channel(8);
        let spec_t = base_spec(&dir, "claude-opus-4-6", PermissionLevel::FullAuto);
        let handle = tokio::spawn(async move {
            adapter_think
                .run_turn(spec_t, sink, steer_rx, AdapterCancelToken::new())
                .await
        });
        while let Some(ev) = rx.recv().await {
            if matches!(ev, DomainEvent::ThinkingDelta { .. }) {
                steer_tx
                    .send(MidTurnSteerSignal {
                        text: "改用纯 Rust 实现".to_owned(),
                        force_preempt: false,
                    })
                    .await
                    .unwrap();
                break;
            }
        }
        let mut saw_steered_done = false;
        let mut final_msg = String::new();
        while let Some(ev) = rx.recv().await {
            if let DomainEvent::TurnSteered {
                mode: SteerMode::SoftPreempt,
                waiting_tool_call_id: None,
                text,
                ..
            } = &ev
                && text.contains("纯 Rust")
            {
                saw_steered_done = true;
            }
            if let DomainEvent::MessageCompleted { full_text, .. } = ev {
                final_msg = full_text;
            }
        }
        assert!(matches!(handle.await.unwrap().unwrap(), TurnOutcome::Completed { .. }));
        assert!(saw_steered_done);
        assert!(final_msg.contains("改用纯 Rust 实现"));

        // B. Mutating ShellExec in flight: emits `waiting_tool_call_id: Some("shell-mut-42")`,
        //    then `force_preempt: true` kills hung tree via ProcessTreeGuard & resumes via `session/load`!
        let bin_force = dir.join("agy-force");
        let log_force = dir.join("wire-force.jsonl");
        let pid_force = dir.join("force-gc.pid");
        write_executable_script(
            &bin_force,
            &fake_agy_python_script(&log_force, "soft_preempt_mutating_force", Some(&pid_force)),
        );
        let adapter_force = AgyAcpAdapter::new(AgyAcpAdapterConfig::with_binary(bin_force));
        let (sink_f, mut rx_f) = mpsc::channel(64);
        let (steer_tx_f, steer_rx_f) = mpsc::channel(8);
        let spec_f = base_spec(&dir, "claude-opus-4-6", PermissionLevel::FullAuto);
        let handle_f = tokio::spawn(async move {
            adapter_force
                .run_turn(spec_f, sink_f, steer_rx_f, AdapterCancelToken::new())
                .await
        });
        let mut saw_wait_bar = false;
        let mut saw_force_resumed = false;
        while let Some(ev) = rx_f.recv().await {
            if matches!(ev, DomainEvent::ToolCallStarted { ref call_id, .. } if call_id == "shell-mut-42") {
                steer_tx_f
                    .send(MidTurnSteerSignal {
                        text: "REDIRECT_NOW 跳过全量构建".to_owned(),
                        force_preempt: false,
                    })
                    .await
                    .unwrap();
            }
            if let DomainEvent::TurnSteered {
                mode: SteerMode::SoftPreempt,
                waiting_tool_call_id: Some(ref cid),
                ..
            } = ev
                && cid == "shell-mut-42"
            {
                saw_wait_bar = true;
                // User clicks `[立即强断并改向]`
                steer_tx_f
                    .send(MidTurnSteerSignal {
                        text: "REDIRECT_NOW 跳过全量构建".to_owned(),
                        force_preempt: true,
                    })
                    .await
                    .unwrap();
            }
            if let DomainEvent::MessageCompleted { ref full_text, .. } = ev
                && full_text.contains("Force-preempted continuation via session/load")
            {
                saw_force_resumed = true;
            }
        }
        assert!(matches!(handle_f.await.unwrap().unwrap(), TurnOutcome::Completed { .. }));
        assert!(saw_wait_bar);
        assert!(saw_force_resumed);
        let gc_pid: u32 = std::fs::read_to_string(&pid_force)
            .expect("gc pid")
            .trim()
            .parse()
            .unwrap();
        assert!(!is_pid_alive(gc_pid), "force_preempt must kill hung mutating tool grandchild");
        let wire_force = std::fs::read_to_string(&log_force).expect("read force wire");
        assert!(wire_force.contains("\"method\": \"session/load\""));

        // C. Race deduplication (`S-17` §4.2 row 1): tool settles at 180ms & continuation starts,
        //    late `force_preempt: true` arrives right after settlement -> MUST NOT kill continuation!
        let bin_race = dir.join("agy-race");
        let log_race = dir.join("wire-race.jsonl");
        write_executable_script(
            &bin_race,
            &fake_agy_python_script(&log_race, "soft_preempt_settle_race", None),
        );
        let adapter_race = AgyAcpAdapter::new(AgyAcpAdapterConfig::with_binary(bin_race));
        let (sink_r, mut rx_r) = mpsc::channel(64);
        let (steer_tx_r, steer_rx_r) = mpsc::channel(8);
        let spec_r = base_spec(&dir, "claude-opus-4-6", PermissionLevel::FullAuto);
        let handle_r = tokio::spawn(async move {
            adapter_race
                .run_turn(spec_r, sink_r, steer_rx_r, AdapterCancelToken::new())
                .await
        });
        let mut continuation_count = 0usize;
        while let Some(ev) = rx_r.recv().await {
            if matches!(ev, DomainEvent::ToolCallStarted { ref call_id, .. } if call_id == "shell-race-7") {
                steer_tx_r
                    .send(MidTurnSteerSignal {
                        text: "继续补充测试".to_owned(),
                        force_preempt: false,
                    })
                    .await
                    .unwrap();
            }
            if matches!(ev, DomainEvent::ToolCallCompleted { ref call_id, .. } if call_id == "shell-race-7") {
                // Late `[立即强断并改向]` click during `session/cancel` ack window (right as tool settled)!
                let _ = steer_tx_r
                    .send(MidTurnSteerSignal {
                        text: "继续补充测试".to_owned(),
                        force_preempt: true,
                    })
                    .await;
            }
            if matches!(
                ev,
                DomainEvent::TurnSteered {
                    mode: SteerMode::SoftPreempt,
                    waiting_tool_call_id: None,
                    ..
                }
            ) {
                // Late redundant `[立即强断并改向]` click right after tool settled!
                let _ = steer_tx_r
                    .send(MidTurnSteerSignal {
                        text: "继续补充测试".to_owned(),
                        force_preempt: true,
                    })
                    .await;
            }
            if matches!(ev, DomainEvent::MessageDelta { .. }) {
                // Late `[立即强断并改向]` click AFTER continuation already began streaming!
                let _ = steer_tx_r
                    .send(MidTurnSteerSignal {
                        text: "继续补充测试".to_owned(),
                        force_preempt: true,
                    })
                    .await;
            }
            if let DomainEvent::MessageCompleted { ref full_text, .. } = ev
                && full_text.contains("Single clean continuation")
            {
                continuation_count += 1;
            }
        }
        assert!(matches!(handle_r.await.unwrap().unwrap(), TurnOutcome::Completed { .. }));
        assert_eq!(continuation_count, 1, "redundant force_preempt must not duplicate continuation");
        let wire_race = std::fs::read_to_string(&log_race).expect("read race wire");
        assert!(
            !wire_race.contains("\"method\": \"session/load\""),
            "late force_preempt after tool settle must be ignored without respawning"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn s17_auth_expired_and_boot_timeout_return_structured_error_codes_with_redaction() {
        let dir = unique_tmp_dir("auth_boot");

        let bin_auth = dir.join("agy-auth");
        let log_auth = dir.join("wire-auth.jsonl");
        write_executable_script(&bin_auth, &fake_agy_python_script(&log_auth, "auth_expired", None));
        let adapter_auth = AgyAcpAdapter::new(AgyAcpAdapterConfig::with_binary(bin_auth));
        let (sink_a, _rx_a) = mpsc::channel(16);
        let (_stx_a, srx_a) = mpsc::channel(4);
        let out_a = adapter_auth
            .run_turn(
                base_spec(&dir, "claude-opus-4-6", PermissionLevel::FullAuto),
                sink_a,
                srx_a,
                AdapterCancelToken::new(),
            )
            .await
            .expect("auth turn");
        match out_a {
            TurnOutcome::Failed {
                category: TurnErrorCategory::AuthExpired,
                error,
                retryable: true,
                external_thread_id,
            } => {
                assert_eq!(error.code, ErrorCode::HarnessAuthExpired);
                assert_eq!(external_thread_id, None);
                let secret = format!("{}AgySecretLeakToken9988776655", concat!("sk-", "proj-"));
                assert!(!error.summary.contains(&secret));
            }
            other => panic!("expected AuthExpired, got {other:?}"),
        }

        let bin_timeout = dir.join("agy-timeout");
        let log_timeout = dir.join("wire-timeout.jsonl");
        write_executable_script(
            &bin_timeout,
            &fake_agy_python_script(&log_timeout, "boot_timeout", None),
        );
        let adapter_timeout = AgyAcpAdapter::new(
            AgyAcpAdapterConfig::with_binary(bin_timeout).with_boot_timeout(Duration::from_millis(250)),
        );
        let (sink_t, _rx_t) = mpsc::channel(16);
        let (_stx_t, srx_t) = mpsc::channel(4);
        let out_t = adapter_timeout
            .run_turn(
                base_spec(&dir, "claude-opus-4-6", PermissionLevel::FullAuto),
                sink_t,
                srx_t,
                AdapterCancelToken::new(),
            )
            .await
            .expect("timeout turn");
        match out_t {
            TurnOutcome::Failed {
                category: TurnErrorCategory::BootTimeout,
                error,
                retryable: true,
                ..
            } => {
                assert_eq!(error.code, ErrorCode::HarnessBootTimeout);
            }
            other => panic!("expected BootTimeout, got {other:?}"),
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    struct BlockingApprovalHandler;

    impl TurnApprovalHandler for BlockingApprovalHandler {
        fn request_approval<'a>(
            &'a self,
            _request: PendingToolApprovalRequest,
        ) -> Pin<Box<dyn Future<Output = ApprovalWaitOutcome> + Send + 'a>> {
            Box::pin(std::future::pending::<ApprovalWaitOutcome>())
        }
    }

    #[tokio::test]
    async fn agy_acp_cancel_aborts_pending_permission_wait_and_mock_s17_scenarios_work() {
        let dir = unique_tmp_dir("cancel_perm_and_mock");
        let bin = dir.join("agy-perm-cancel");
        let log = dir.join("wire-perm-cancel.jsonl");
        let pid_file = dir.join("grandchild-cancel.pid");
        write_executable_script(
            &bin,
            &fake_agy_python_script(&log, "hibernate_and_reap", Some(&pid_file)),
        );
        let adapter = AgyAcpAdapter::new(AgyAcpAdapterConfig::with_binary(bin));
        let mut spec = base_spec(&dir, "claude-opus-4-6", PermissionLevel::Supervised);
        spec.approval_handler = Some(Arc::new(BlockingApprovalHandler));

        let cancel = AdapterCancelToken::new();
        let cancel_clone = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(180)).await;
            cancel_clone.cancel();
        });

        let started = std::time::Instant::now();
        let (sink, _rx) = mpsc::channel(16);
        let (_stx, srx) = mpsc::channel(4);
        let outcome = adapter
            .run_turn(spec, sink, srx, cancel)
            .await
            .expect("cancelled reverse permission wait");
        assert!(
            matches!(outcome, TurnOutcome::Interrupted { .. }),
            "expected Interrupted on cancel during permission wait, got {outcome:?}"
        );
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "cancel must abort pending reverse permission promptly"
        );

        // Verify all 3 S-17 deterministic scenarios in ScriptedMockHarness
        let mock = cc_adapters::ScriptedMockHarness::new(
            HarnessKind::Agy,
            cc_adapters::MockScenarioId::AgyAcpHappyAndImage,
        )
        .with_step_delay(Duration::from_millis(20));
        let (s1, mut r1) = mpsc::channel(32);
        let (_tx1, rx1) = mpsc::channel(4);
        let out1 = mock
            .run_turn(
                base_spec(&dir, "claude-opus-4-6", PermissionLevel::Supervised),
                s1,
                rx1,
                AdapterCancelToken::new(),
            )
            .await
            .expect("mock s17 happy");
        assert!(matches!(out1, TurnOutcome::Completed { .. }));
        let mut evs1 = Vec::new();
        while let Ok(e) = r1.try_recv() {
            evs1.push(e);
        }
        assert!(evs1.iter().any(|e| matches!(e, DomainEvent::ToolCallStarted { category: ToolCategory::ReadOnly, .. })));

        mock.set_scenario(cc_adapters::MockScenarioId::SoftPreemptWaitAndForce);
        let (s2, mut r2) = mpsc::channel(32);
        let (tx2, rx2) = mpsc::channel(4);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(40)).await;
            let _ = tx2.send(MidTurnSteerSignal { text: "切到单测".to_owned(), force_preempt: false }).await;
            tokio::time::sleep(Duration::from_millis(30)).await;
            let _ = tx2.send(MidTurnSteerSignal { text: "切到单测".to_owned(), force_preempt: true }).await;
        });
        let out2 = mock
            .run_turn(
                base_spec(&dir, "claude-opus-4-6", PermissionLevel::FullAuto),
                s2,
                rx2,
                AdapterCancelToken::new(),
            )
            .await
            .expect("mock s17 soft preempt");
        assert!(matches!(out2, TurnOutcome::Completed { .. }));
        let mut evs2 = Vec::new();
        while let Ok(e) = r2.try_recv() {
            evs2.push(e);
        }
        assert!(evs2.iter().any(|e| matches!(e, DomainEvent::TurnSteered { waiting_tool_call_id: Some(_), .. })));
        assert!(evs2.iter().any(|e| matches!(e, DomainEvent::TurnSteered { waiting_tool_call_id: None, .. })));

        mock.set_scenario(cc_adapters::MockScenarioId::AuthExpiredPtyReloginResume);
        let (s3, _r3) = mpsc::channel(16);
        let (_tx3, rx3) = mpsc::channel(4);
        let out3 = mock
            .run_turn(
                base_spec(&dir, "claude-opus-4-6", PermissionLevel::FullAuto),
                s3,
                rx3,
                AdapterCancelToken::new(),
            )
            .await
            .expect("mock s17 auth expired");
        let saved_ext = match out3 {
            TurnOutcome::Failed {
                category: TurnErrorCategory::AuthExpired,
                external_thread_id,
                ..
            } => external_thread_id,
            other => panic!("expected AuthExpired, got {other:?}"),
        };
        assert_eq!(saved_ext.as_deref(), Some("agy-mock-sess-auth"));

        let mut resumed_spec = base_spec(&dir, "claude-opus-4-6", PermissionLevel::FullAuto);
        resumed_spec.external_thread_id = saved_ext;
        let (s4, _r4) = mpsc::channel(16);
        let (_tx4, rx4) = mpsc::channel(4);
        let out4 = mock
            .run_turn(resumed_spec, s4, rx4, AdapterCancelToken::new())
            .await
            .expect("mock s17 auth resumed");
        assert!(matches!(out4, TurnOutcome::Completed { .. }));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
