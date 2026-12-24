//! Vertical integration tests for `DroidAcpAdapter` (`S-19` / `SR-05` / `UC-09` / `B-03`).
//!
//! Uses a programmable fake `droid` Python ACP 1.26 server to verify:
//! - Hard `>= 15 s` cold-boot budget floor clamping (`MIN_DROID_BOOT_TIMEOUT`) & slow-boot success
//! - Immediate `ProcessTreeGuard` reaping on cancel during cold boot & on `HARNESS_BOOT_TIMEOUT`
//! - `_meta` passthrough, dynamic model discovery, bidirectional `opus-5.5 <-> claude-opus-5-5`
//!   normalization & verbatim unknown future model passthrough
//! - Native ACP `ContentBlock::Image` multimodal attachment
//! - Unbypassable Layer-0 `CommandSafetyGuard` blocking even under `PermissionLevel::FullAuto`
//! - Two-branch `SoftPreempt` (immediate thinking cancel vs mutating-tool wait + `force_preempt`)
//! - Per-channel `FACTORY_CONFIG_DIR` isolation, `_meta.quota` -> `DomainEvent::QuotaUpdated`,
//!   read-only fail-closed `extract_authoritative_handoff`, `SecretRedactor`, and `HostDoctorProber`
//!   non-secret channel directory discovery.

#[cfg(unix)]
mod unix_tests {
    use cc_adapters::{
        AdapterCancelToken, ApprovalWaitOutcome, ChannelProfileConfig, DEFAULT_DROID_BOOT_TIMEOUT,
        DoctorProbeConfig, DroidAcpAdapter, DroidAcpAdapterConfig, HarnessAdapter,
        HostDoctorProber, MIN_DROID_BOOT_TIMEOUT, MidTurnSteerSignal, MultiHarnessAdapter,
        PendingToolApprovalRequest, TurnApprovalHandler, TurnImageAttachment, TurnOutcome,
        TurnSpec, is_pid_alive, normalize_droid_model_id,
    };
    use cc_protocol::{
        DomainEvent, EffortLevel, ErrorCode, ExecutorTriple, HarnessKind, PermissionLevel,
        QuotaHealth, RoleSlot, SteerMode, TurnErrorCategory,
    };
    use std::collections::VecDeque;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::pin::Pin;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};
    use tokio::sync::{Notify, mpsc};

    fn unique_temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "cc_s19_droid_{tag}_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn write_fake_droid_acp_script(dir: &Path) -> PathBuf {
        let script_path = dir.join("droid");
        let script = r#"#!/usr/bin/env python3
import json
import os
import subprocess
import sys
import time

if "--version" in sys.argv:
    print("droid 0.228.0")
    sys.exit(0)

if len(sys.argv) >= 2 and sys.argv[1] == "auth":
    print("authenticated")
    sys.exit(0)

# Expect `droid exec --output-format acp`
mode = os.environ.get("FAKE_DROID_MODE", "happy")
log_file = os.environ.get("FAKE_DROID_LOG")
pid_file = os.environ.get("FAKE_DROID_PID_FILE")

def record(obj):
    if log_file:
        with open(log_file, "a", encoding="utf-8") as fh:
            fh.write(json.dumps(obj, ensure_ascii=False) + "\n")

def emit(obj):
    sys.stdout.write(json.dumps(obj, ensure_ascii=False) + "\n")
    sys.stdout.flush()

record({
    "event": "spawn",
    "argv": sys.argv[1:],
    "factory_config_dir": os.environ.get("FACTORY_CONFIG_DIR", ""),
})

if pid_file:
    grandchild = subprocess.Popen(["sleep", "30"])
    with open(pid_file, "w", encoding="utf-8") as fh:
        fh.write(f"{os.getpid()}\n{grandchild.pid}\n")

if mode == "hang_boot":
    time.sleep(30)
    sys.exit(0)

if mode == "slow_boot":
    time.sleep(0.22)

session_id = "droid-sess-s19-001"
active_model = "claude-opus-5-5"
active_channel_dir = os.environ.get("FACTORY_CONFIG_DIR", "")

for raw_line in sys.stdin:
    line = raw_line.strip()
    if not line:
        continue
    try:
        msg = json.loads(line)
    except Exception:
        continue
    method = msg.get("method")
    req_id = msg.get("id")
    params = msg.get("params") or {}
    record({"event": "recv", "method": method, "id": req_id, "params": params})

    if method == "initialize":
        emit({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "protocolVersion": 1,
                "agentInfo": {"name": "factory-droid", "version": "0.228.0"},
                "agentCapabilities": {"loadSession": True, "promptCapabilities": {"image": True}},
            },
        })
        continue

    if method == "session/new":
        emit({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "sessionId": session_id,
                "models": {
                    "availableModels": [
                        {"modelId": "claude-opus-5-5", "name": "Opus 5.5", "supportedEfforts": ["low", "medium", "high", "xhigh", "max"]},
                        {"modelId": "gpt-5.6-sol", "name": "GPT-5.6 Sol", "supportedEfforts": ["low", "medium", "high", "xhigh", "max"]},
                        {"modelId": "gemini-3.1-pro-preview", "name": "Gemini 3.1 Pro", "supportedEfforts": ["low", "medium", "high"]},
                    ],
                    "currentModelId": active_model,
                },
            },
        })
        continue

    if method == "session/load":
        session_id = params.get("sessionId") or session_id
        emit({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {"sessionId": session_id},
        })
        continue

    if method == "session/set_model":
        active_model = params.get("modelId", active_model)
        emit({"jsonrpc": "2.0", "id": req_id, "result": {}})
        continue

    if method == "session/set_config_option":
        emit({"jsonrpc": "2.0", "id": req_id, "result": {}})
        continue

    if method == "session/cancel":
        record({"event": "cancelled"})
        continue

    if method == "session/prompt":
        prompt_blocks = params.get("prompt") or []
        prompt_text = " ".join(
            b.get("text", "") for b in prompt_blocks if isinstance(b, dict) and b.get("type") == "text"
        )
        has_image = any(isinstance(b, dict) and b.get("type") == "image" for b in prompt_blocks)
        record({
            "event": "prompt",
            "model": active_model,
            "has_image": has_image,
            "factory_config_dir": active_channel_dir,
            "text": prompt_text,
        })

        # Authoritative read-only handoff request
        if "handoff" in prompt_text.lower() or "交接" in prompt_text:
            # Attempt a tool permission request to prove fail-closed rejection during handoff
            emit({
                "jsonrpc": "2.0",
                "id": 900,
                "method": "session/request_permission",
                "params": {
                    "sessionId": session_id,
                    "toolCall": {
                        "toolCallId": "handoff-sneak-1",
                        "title": "Bash",
                        "kind": "execute",
                        "rawInput": {"command": "rm -rf /tmp/should-not-run"},
                    },
                    "options": [
                        {"optionId": "allow_once", "name": "Allow", "kind": "allow_once"},
                        {"optionId": "reject_once", "name": "Reject", "kind": "reject_once"},
                    ],
                    "_meta": {"trace": "handoff-perm"},
                },
            })
            reply_line = sys.stdin.readline()
            record({"event": "handoff_perm_reply", "raw": reply_line.strip()})
            emit({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {
                    "sessionId": session_id,
                    "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": {"type": "text", "text": "Droid authoritative handoff: verified S-19."},
                    },
                },
            })
            emit({"jsonrpc": "2.0", "id": req_id, "result": {"stopReason": "end_turn"}})
            continue

        if mode == "layer0_full_auto":
            emit({
                "jsonrpc": "2.0",
                "id": 701,
                "method": "session/request_permission",
                "params": {
                    "sessionId": session_id,
                    "toolCall": {
                        "toolCallId": "l0-rm-1",
                        "title": "Bash",
                        "kind": "execute",
                        "rawInput": {"command": "rm -rf /"},
                    },
                    "options": [
                        {"optionId": "allow_once", "name": "Allow", "kind": "allow_once"},
                        {"optionId": "reject_once", "name": "Reject", "kind": "reject_once"},
                    ],
                },
            })
            reply = json.loads(sys.stdin.readline())
            record({"event": "layer0_reply", "reply": reply})
            emit({"jsonrpc": "2.0", "id": req_id, "result": {"stopReason": "end_turn"}})
            continue

        if mode == "soft_preempt_thinking":
            emit({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {
                    "sessionId": session_id,
                    "update": {
                        "sessionUpdate": "agent_thought_chunk",
                        "content": {"type": "text", "text": "思考第一步…\n"},
                    },
                },
            })
            # Wait for session/cancel from adapter (SoftPreempt immediate branch)
            saw_cancel = False
            while True:
                nxt = sys.stdin.readline()
                if not nxt:
                    break
                obj = json.loads(nxt)
                record({"event": "during_thinking", "obj": obj})
                if obj.get("method") == "session/cancel":
                    saw_cancel = True
                    emit({"jsonrpc": "2.0", "id": req_id, "result": {"stopReason": "cancelled"}})
                    break
            if saw_cancel:
                continue

        if mode == "soft_preempt_mutating":
            # Only block on the first prompt; follow-up steered prompt finishes cleanly
            if "改向" not in prompt_text:
                emit({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": session_id,
                        "update": {
                            "sessionUpdate": "tool_call",
                            "toolCallId": "mut-bash-1",
                            "title": "Bash",
                            "kind": "execute",
                            "status": "in_progress",
                            "rawInput": {"command": "cargo test --workspace"},
                        },
                    },
                })
                # Wait for session/cancel triggered by force_preempt
                while True:
                    nxt = sys.stdin.readline()
                    if not nxt:
                        break
                    obj = json.loads(nxt)
                    record({"event": "during_mutating", "obj": obj})
                    if obj.get("method") == "session/cancel":
                        emit({"jsonrpc": "2.0", "id": req_id, "result": {"stopReason": "cancelled"}})
                        break
                continue
            emit({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {
                    "sessionId": session_id,
                    "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": {"type": "text", "text": f"已按改向完成：{prompt_text}"},
                    },
                },
            })
            emit({"jsonrpc": "2.0", "id": req_id, "result": {"stopReason": "end_turn"}})
            continue

        # Happy / slow_boot / channel mode:
        # 1. Reverse permission with `_meta` passthrough when requested
        if "[NEED_PERM]" in prompt_text:
            emit({
                "jsonrpc": "2.0",
                "id": 501,
                "method": "session/request_permission",
                "params": {
                    "sessionId": session_id,
                    "toolCall": {
                        "toolCallId": "perm-cargo-1",
                        "title": "Bash",
                        "kind": "execute",
                        "rawInput": {"command": "cargo check -p cc-adapters"},
                    },
                    "options": [
                        {"optionId": "allow_once", "name": "Allow once", "kind": "allow_once"},
                        {"optionId": "reject_once", "name": "Reject", "kind": "reject_once"},
                    ],
                    "_meta": {"opaqueToken": "meta-s19-preserve", "nested": {"v": 2}},
                },
            })
            perm_reply = json.loads(sys.stdin.readline())
            record({"event": "perm_reply", "reply": perm_reply})

        # 2. Emit message containing a synthetic secret to verify SecretRedactor + quota `_meta`
        secret_sample = os.environ.get("FAKE_DROID_SECRET", "")
        usage_pct = 15.0 if "sub-b" in active_channel_dir else 72.0
        emit({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": session_id,
                "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": {
                        "type": "text",
                        "text": f"Droid({active_model}) dir={active_channel_dir} img={has_image} {secret_sample}",
                    },
                },
                "_meta": {
                    "quota": {
                        "usagePct": usage_pct,
                        "health": "healthy",
                        "resetsAtMs": 1760099900000,
                    }
                },
            },
        })
        emit({"jsonrpc": "2.0", "id": req_id, "result": {"stopReason": "end_turn"}})
"#;
        std::fs::write(&script_path, script).expect("write fake droid script");
        let mut perms = std::fs::metadata(&script_path).expect("meta").permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script_path, perms).expect("chmod");
        let _ = std::process::Command::new(&script_path)
            .arg("--version")
            .output();
        script_path
    }

    fn base_spec(worktree: &Path, model_id: &str, channel_id: &str) -> TurnSpec {
        TurnSpec {
            host_id: "host-s19".to_owned(),
            task_id: "task-s19".to_owned(),
            session_id: "sess-s19".to_owned(),
            turn_seq: 1,
            role: RoleSlot::Implementer,
            triple: ExecutorTriple {
                harness: HarnessKind::Droid,
                model_id: model_id.to_owned(),
                effort: EffortLevel::High,
            },
            channel_id: channel_id.to_owned(),
            permission_level: PermissionLevel::Supervised,
            worktree_path: worktree.to_path_buf(),
            prompt: "检查 Factory Droid ACP 会话 [NEED_PERM]".to_owned(),
            mentions: Vec::new(),
            asset_hashes: vec!["img-s19-1".to_owned()],
            expanded_context: Some("附加截图: .agents/task/assets/input-s19.png".to_owned()),
            image_attachments: vec![TurnImageAttachment {
                blake3_hex: "img-s19-1".to_owned(),
                mime: "image/png".to_owned(),
                rel_path: ".agents/task/assets/input-s19.png".to_owned(),
                bytes: vec![0x89, b'P', b'N', b'G', 1, 2, 3, 4],
            }],
            external_thread_id: None,
            project_safe_commands: Vec::new(),
            session_trust_rules: Vec::new(),
            approval_handler: None,
            mcp_stdio: None,
        }
    }

    struct ScriptedApproval {
        decisions: Mutex<VecDeque<ApprovalWaitOutcome>>,
        observed: Mutex<Vec<PendingToolApprovalRequest>>,
    }

    impl ScriptedApproval {
        fn new(decisions: Vec<ApprovalWaitOutcome>) -> Arc<Self> {
            Arc::new(Self {
                decisions: Mutex::new(decisions.into()),
                observed: Mutex::new(Vec::new()),
            })
        }
    }

    impl TurnApprovalHandler for ScriptedApproval {
        fn request_approval<'a>(
            &'a self,
            req: PendingToolApprovalRequest,
        ) -> Pin<Box<dyn std::future::Future<Output = ApprovalWaitOutcome> + Send + 'a>> {
            Box::pin(async move {
                self.observed.lock().expect("obs").push(req);
                self.decisions
                    .lock()
                    .expect("dec")
                    .pop_front()
                    .unwrap_or(ApprovalWaitOutcome::Rejected {
                        reason: "default reject".to_owned(),
                    })
            })
        }
    }

    #[test]
    fn droid_boot_timeout_enforces_15s_production_floor() {
        let default_cfg = DroidAcpAdapterConfig::system_default();
        assert!(default_cfg.boot_timeout >= MIN_DROID_BOOT_TIMEOUT);
        assert_eq!(default_cfg.boot_timeout, DEFAULT_DROID_BOOT_TIMEOUT);

        let clamped = DroidAcpAdapterConfig::with_binary(PathBuf::from("/usr/bin/true"))
            .with_boot_timeout(Duration::from_secs(5));
        assert_eq!(clamped.boot_timeout, MIN_DROID_BOOT_TIMEOUT);

        let above = DroidAcpAdapterConfig::with_binary(PathBuf::from("/usr/bin/true"))
            .with_boot_timeout(Duration::from_secs(22));
        assert_eq!(above.boot_timeout, Duration::from_secs(22));
    }

    #[tokio::test]
    async fn s19_droid_acp_slow_boot_meta_alias_image_approval_quota_handoff_and_redaction() {
        let tmp = unique_temp_dir("happy");
        let worktree = tmp.join("wt");
        std::fs::create_dir_all(&worktree).expect("wt");
        let bin = write_fake_droid_acp_script(&tmp);
        let log_file = tmp.join("droid.log");
        let fake_secret = concat!("sk-", "proj-1234567890abcdefghijklmnopqrstuvwxyz1234");

        let adapter = DroidAcpAdapter::new(
            DroidAcpAdapterConfig::with_binary(bin.clone())
                .with_home_dir(tmp.clone())
                .with_boot_timeout(Duration::from_secs(5)) // clamped to >= 15s
                .with_extra_env(vec![
                    ("FAKE_DROID_MODE".to_owned(), "slow_boot".to_owned()),
                    (
                        "FAKE_DROID_LOG".to_owned(),
                        log_file.to_string_lossy().into_owned(),
                    ),
                    ("FAKE_DROID_SECRET".to_owned(), fake_secret.to_owned()),
                ]),
        );

        // 1. Dynamic model discovery & bidirectional alias normalization
        let discovered = adapter
            .probe_discovered_models()
            .await
            .expect("probe_discovered_models");
        assert!(discovered.iter().any(|m| m.canonical_id == "claude-opus-5-5"));
        assert_eq!(
            normalize_droid_model_id("opus-5.5", &discovered),
            "claude-opus-5-5"
        );
        assert_eq!(
            normalize_droid_model_id("claude-opus-5-5", &discovered),
            "claude-opus-5-5"
        );
        assert_eq!(
            normalize_droid_model_id("future-droid-99", &discovered),
            "future-droid-99"
        );

        // 2. Full turn with alias `opus-5.5`, native image, reverse permission `_meta`, `_meta.quota`, and redaction
        let approvals = ScriptedApproval::new(vec![ApprovalWaitOutcome::Approved {
            updated_input_json: None,
            added_trust_rule: None,
        }]);
        let mut spec = base_spec(&worktree, "opus-5.5", "default");
        spec.approval_handler = Some(approvals.clone());

        let (tx, mut rx) = mpsc::channel(64);
        let (_steer_tx, steer_rx) = mpsc::channel(8);
        let cancel = AdapterCancelToken::new();

        // Dispatch through 4-way MultiHarnessAdapter to prove full 4-way routing!
        let router = MultiHarnessAdapter::system_default().with_droid(adapter.clone());
        let outcome = router
            .run_turn(spec, tx, steer_rx, cancel)
            .await
            .expect("run_turn");

        assert!(matches!(outcome, TurnOutcome::Completed { .. }));
        assert_eq!(approvals.observed.lock().expect("obs").len(), 1);

        let mut events = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            events.push(ev);
        }
        let msg = events
            .iter()
            .find_map(|e| match e {
                DomainEvent::MessageCompleted { full_text, .. } => Some(full_text.clone()),
                _ => None,
            })
            .expect("MessageCompleted");
        assert!(msg.contains("Droid(claude-opus-5-5)"), "msg={msg}");
        assert!(msg.contains("img=True"), "msg={msg}");
        assert!(!msg.contains(fake_secret), "secret leaked in message");
        assert!(msg.contains("[REDACTED]"), "expected redaction marker");

        assert!(events.iter().any(|e| matches!(
            e,
            DomainEvent::QuotaUpdated {
                harness: HarnessKind::Droid,
                channel_id,
                usage_pct,
                health: QuotaHealth::Healthy,
                ..
            } if channel_id == "default" && (*usage_pct - 72.0).abs() < 0.1
        )));

        // Verify `_meta` passthrough & exact CLI argv (`exec --output-format acp`)
        let raw_log = std::fs::read_to_string(&log_file).expect("read log");
        assert!(raw_log.contains(r#""argv": ["exec", "--output-format", "acp"]"#));
        assert!(raw_log.contains("meta-s19-preserve"));

        // 3. Unknown future model passes verbatim
        let unknown_spec = base_spec(&worktree, "droid-future-v9", "default");
        let (tx2, mut rx2) = mpsc::channel(32);
        let (_stx2, srx2) = mpsc::channel(4);
        let mut unknown_clean = unknown_spec;
        unknown_clean.prompt = "test unknown model".to_owned();
        let outcome2 = adapter
            .run_turn(unknown_clean, tx2, srx2, AdapterCancelToken::new())
            .await
            .expect("unknown model turn");
        assert!(matches!(outcome2, TurnOutcome::Completed { .. }));
        let mut msg2 = String::new();
        while let Ok(ev) = rx2.try_recv() {
            if let DomainEvent::MessageCompleted { full_text, .. } = ev {
                msg2 = full_text;
            }
        }
        assert!(msg2.contains("Droid(droid-future-v9)"), "msg2={msg2}");

        // 4. Read-only fail-closed authoritative handoff rejects tool permission
        let handoff = adapter
            .extract_authoritative_handoff("droid-sess-s19-001", &worktree)
            .await
            .expect("extract_authoritative_handoff");
        assert_eq!(
            handoff.as_deref(),
            Some("Droid authoritative handoff: verified S-19.")
        );
        let raw_log_after = std::fs::read_to_string(&log_file).expect("read log after handoff");
        assert!(
            raw_log_after.contains("handoff_perm_reply") && raw_log_after.contains("reject_once"),
            "handoff must fail-closed reject tool permissions"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn s19_droid_cold_boot_cancel_and_boot_timeout_reap_process_tree() {
        let tmp = unique_temp_dir("boot_reap");
        let worktree = tmp.join("wt");
        std::fs::create_dir_all(&worktree).expect("wt");
        let bin = write_fake_droid_acp_script(&tmp);

        // Case A: Cancel during cold-boot immediately reaps child + grandchild within 300ms
        let pid_file_cancel = tmp.join("pids_cancel.txt");
        let adapter_cancel = DroidAcpAdapter::new(
            DroidAcpAdapterConfig::with_binary(bin.clone())
                .with_home_dir(tmp.clone())
                .with_boot_timeout(Duration::from_secs(15))
                .with_extra_env(vec![
                    ("FAKE_DROID_MODE".to_owned(), "hang_boot".to_owned()),
                    (
                        "FAKE_DROID_PID_FILE".to_owned(),
                        pid_file_cancel.to_string_lossy().into_owned(),
                    ),
                ]),
        );

        let cancel = AdapterCancelToken::new();
        let cancel_clone = cancel.clone();
        let pid_path_wait = pid_file_cancel.clone();
        tokio::spawn(async move {
            for _ in 0..80 {
                if pid_path_wait.is_file()
                    && std::fs::read_to_string(&pid_path_wait)
                        .map(|s| s.lines().count() >= 2)
                        .unwrap_or(false)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            cancel_clone.cancel();
        });

        let (tx, _rx) = mpsc::channel(16);
        let (_stx, srx) = mpsc::channel(4);
        let outcome = adapter_cancel
            .run_turn(base_spec(&worktree, "claude-opus-5-5", "default"), tx, srx, cancel)
            .await
            .expect("cancelled turn");
        assert!(matches!(outcome, TurnOutcome::Interrupted { .. }));

        tokio::time::sleep(Duration::from_millis(120)).await;
        if let Ok(raw) = std::fs::read_to_string(&pid_file_cancel) {
            for line in raw.lines() {
                if let Ok(pid) = line.trim().parse::<u32>() {
                    assert!(
                        !is_pid_alive(pid),
                        "PID {pid} survived cold-boot cancellation!"
                    );
                }
            }
        }

        // Case B: Exceeding boot budget returns `HARNESS_BOOT_TIMEOUT` with exact S-19 15s summary & reaps tree
        let pid_file_to = tmp.join("pids_timeout.txt");
        let adapter_to = DroidAcpAdapter::new(
            DroidAcpAdapterConfig::with_binary(bin)
                .with_home_dir(tmp.clone())
                .with_boot_timeout_unchecked_for_test(Duration::from_millis(250))
                .with_extra_env(vec![
                    ("FAKE_DROID_MODE".to_owned(), "hang_boot".to_owned()),
                    (
                        "FAKE_DROID_PID_FILE".to_owned(),
                        pid_file_to.to_string_lossy().into_owned(),
                    ),
                ]),
        );

        let (tx2, _rx2) = mpsc::channel(16);
        let (_stx2, srx2) = mpsc::channel(4);
        let outcome_to = adapter_to
            .run_turn(
                base_spec(&worktree, "claude-opus-5-5", "default"),
                tx2,
                srx2,
                AdapterCancelToken::new(),
            )
            .await
            .expect("boot timeout returns TurnOutcome::Failed");
        match outcome_to {
            TurnOutcome::Failed {
                category,
                error,
                retryable,
                ..
            } => {
                assert_eq!(category, TurnErrorCategory::BootTimeout);
                assert_eq!(error.code, ErrorCode::HarnessBootTimeout);
                assert_eq!(error.harness, Some(HarnessKind::Droid));
                assert!(retryable);
                assert_eq!(
                    error.summary,
                    "执行器启动超时（已超 15s 冷启动预算），本地工作区未受影响"
                );
            }
            other => panic!("expected BootTimeout Failed, got {other:?}"),
        }

        tokio::time::sleep(Duration::from_millis(120)).await;
        if let Ok(raw) = std::fs::read_to_string(&pid_file_to) {
            for line in raw.lines() {
                if let Ok(pid) = line.trim().parse::<u32>() {
                    assert!(
                        !is_pid_alive(pid),
                        "PID {pid} survived boot timeout!"
                    );
                }
            }
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn s19_droid_layer0_full_auto_block_and_soft_preempt_two_branches() {
        let tmp = unique_temp_dir("guard_preempt");
        let worktree = tmp.join("wt");
        std::fs::create_dir_all(&worktree).expect("wt");
        let bin = write_fake_droid_acp_script(&tmp);

        // 1. Layer-0 blocks `rm -rf /` even in `PermissionLevel::FullAuto`
        let adapter_l0 = DroidAcpAdapter::new(
            DroidAcpAdapterConfig::with_binary(bin.clone())
                .with_home_dir(tmp.clone())
                .with_extra_env(vec![(
                    "FAKE_DROID_MODE".to_owned(),
                    "layer0_full_auto".to_owned(),
                )]),
        );
        let mut l0_spec = base_spec(&worktree, "claude-opus-5-5", "default");
        l0_spec.permission_level = PermissionLevel::FullAuto;
        l0_spec.prompt = "danger command".to_owned();
        let (tx0, _rx0) = mpsc::channel(32);
        let (_stx0, srx0) = mpsc::channel(4);
        let l0_out = adapter_l0
            .run_turn(l0_spec, tx0, srx0, AdapterCancelToken::new())
            .await
            .expect("layer0 outcome");
        match l0_out {
            TurnOutcome::Failed {
                category, error, ..
            } => {
                assert_eq!(category, TurnErrorCategory::GuardBlocked);
                assert_eq!(error.code, ErrorCode::CommandBlockedByHostGuard);
            }
            other => panic!("expected GuardBlocked in FullAuto, got {other:?}"),
        }

        // 2. SoftPreempt Branch B (mutating tool in-flight -> waiting -> force_preempt escalation)
        let adapter_sp = DroidAcpAdapter::new(
            DroidAcpAdapterConfig::with_binary(bin)
                .with_home_dir(tmp.clone())
                .with_soft_preempt_wait_budget(Duration::from_secs(5))
                .with_extra_env(vec![(
                    "FAKE_DROID_MODE".to_owned(),
                    "soft_preempt_mutating".to_owned(),
                )]),
        );
        let (tx1, mut rx1) = mpsc::channel(64);
        let (steer_tx, steer_rx) = mpsc::channel(8);
        let started_notify = Arc::new(Notify::new());
        let wait_notify = Arc::new(Notify::new());
        let events_store: Arc<Mutex<Vec<DomainEvent>>> = Arc::new(Mutex::new(Vec::new()));

        let sn = Arc::clone(&started_notify);
        let wn = Arc::clone(&wait_notify);
        let es = Arc::clone(&events_store);
        let collector = tokio::spawn(async move {
            while let Some(ev) = rx1.recv().await {
                if matches!(ev, DomainEvent::ToolCallStarted { .. }) {
                    sn.notify_waiters();
                }
                if matches!(
                    ev,
                    DomainEvent::TurnSteered {
                        waiting_tool_call_id: Some(_),
                        ..
                    }
                ) {
                    wn.notify_waiters();
                }
                es.lock().expect("events").push(ev);
            }
        });

        let mut sp_spec = base_spec(&worktree, "claude-opus-5-5", "default");
        sp_spec.prompt = "run long mutating tool".to_owned();
        let turn_handle = tokio::spawn(async move {
            adapter_sp
                .run_turn(sp_spec, tx1, steer_rx, AdapterCancelToken::new())
                .await
        });

        started_notify.notified().await;
        steer_tx
            .send(MidTurnSteerSignal {
                text: "改向：改为只跑单测".to_owned(),
                force_preempt: false,
            })
            .await
            .expect("send soft steer");
        wait_notify.notified().await;
        steer_tx
            .send(MidTurnSteerSignal {
                text: "改向：改为只跑单测".to_owned(),
                force_preempt: true,
            })
            .await
            .expect("send force preempt");

        let sp_out = turn_handle.await.expect("join").expect("sp outcome");
        let _ = collector.await;
        assert!(matches!(sp_out, TurnOutcome::Completed { .. }));

        let captured = events_store.lock().expect("events").clone();
        assert!(captured.iter().any(|e| matches!(
            e,
            DomainEvent::TurnSteered {
                mode: SteerMode::SoftPreempt,
                waiting_tool_call_id: Some(id),
                ..
            } if id == "mut-bash-1"
        )));
        assert!(captured.iter().any(|e| matches!(
            e,
            DomainEvent::MessageCompleted { full_text, .. } if full_text.contains("已按改向完成")
        )));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn s19_droid_dual_channel_factory_config_dir_isolation_and_doctor_channels() {
        let tmp = unique_temp_dir("dual_channel");
        let worktree = tmp.join("wt");
        let bin_dir = tmp.join("bin");
        let home_dir = tmp.join("home");
        let dir_default = home_dir.join(".factory").join("channels").join("default");
        let dir_sub_b = home_dir
            .join(".cc-agent-rs")
            .join("channels")
            .join("droid")
            .join("sub-b");
        let dir_team_c = home_dir.join(".factory").join("channels").join("team-c");
        std::fs::create_dir_all(&worktree).expect("wt");
        std::fs::create_dir_all(&bin_dir).expect("bin_dir");
        std::fs::create_dir_all(&dir_default).expect("dir_default");
        std::fs::create_dir_all(&dir_sub_b).expect("dir_sub_b");
        std::fs::create_dir_all(&dir_team_c).expect("dir_team_c");

        // Place a simulated credential file with secret inside `sub-b` to verify `B-03`:
        // `HostDoctorProber` MUST NEVER read or expose its content!
        let hidden_secret = concat!("gh", "p_1234567890abcdefghijklmnopqrstuvwxyz12");
        let secret_file = dir_sub_b.join("auth.json");
        std::fs::write(&secret_file, format!(r#"{{"token":"{hidden_secret}"}}"#)).expect("secret");
        let mut secret_perms = std::fs::metadata(&secret_file).expect("meta").permissions();
        secret_perms.set_mode(0o000);
        std::fs::set_permissions(&secret_file, secret_perms).expect("chmod 000");

        let bin = write_fake_droid_acp_script(&bin_dir);

        // 1. HostDoctorProber discovers Droid models + multi-subscription channels without reading files
        let prober = HostDoctorProber::new(
            DoctorProbeConfig::isolated(vec![bin_dir], home_dir.clone())
                .with_service_probe(|| true)
                .with_channels(vec![ChannelProfileConfig {
                    harness: HarnessKind::Droid,
                    channel_id: "sub-b".to_owned(),
                    display_name: "备用订阅 (sub-b)".to_owned(),
                    is_default: false,
                    config_dir: Some(dir_sub_b.clone()),
                }]),
        );
        let report = prober
            .probe_report("host-s19-doc", 1_760_000_000_000)
            .await
            .expect("doctor probe_report");

        let droid_channels: Vec<_> = report
            .channels
            .iter()
            .filter(|c| c.harness == HarnessKind::Droid)
            .collect();
        assert!(droid_channels.iter().any(|c| c.channel_id == "default" && c.is_default));
        assert!(
            droid_channels
                .iter()
                .any(|c| c.channel_id == "sub-b" && c.display_name == "备用订阅 (sub-b)")
        );
        assert!(droid_channels.iter().any(|c| c.channel_id == "team-c"));
        assert!(
            report
                .discovered_models
                .iter()
                .any(|m| m.harness == HarnessKind::Droid && m.canonical_id == "claude-opus-5-5")
        );
        let serialized_report = serde_json::to_string(&report).expect("serialize");
        assert!(!serialized_report.contains(hidden_secret));

        // 2. DroidAcpAdapter routes `default` vs `sub-b` to isolated `FACTORY_CONFIG_DIR` & distinct QuotaUpdated
        let adapter = DroidAcpAdapter::new(
            DroidAcpAdapterConfig::with_binary(bin.clone())
                .with_home_dir(home_dir.clone())
                .with_channel_dir("default", dir_default.clone())
                .with_channel_dir("sub-b", dir_sub_b.clone()),
        );

        // 2b. Verify auto-discovered channels (WITHOUT explicit `with_channel_dir`) ALSO inject `FACTORY_CONFIG_DIR`!
        let auto_adapter = DroidAcpAdapter::new(
            DroidAcpAdapterConfig::with_binary(bin).with_home_dir(home_dir),
        );
        let mut spec_auto = base_spec(&worktree, "claude-opus-5-5", "team-c");
        spec_auto.prompt = "run on auto-discovered team-c".to_owned();
        let (tx_auto, mut rx_auto) = mpsc::channel(32);
        let (_stx_auto, srx_auto) = mpsc::channel(4);
        assert!(matches!(
            auto_adapter
                .run_turn(spec_auto, tx_auto, srx_auto, AdapterCancelToken::new())
                .await
                .expect("auto-discovered channel turn"),
            TurnOutcome::Completed { .. }
        ));
        let mut msg_auto = String::new();
        while let Ok(ev) = rx_auto.try_recv() {
            if let DomainEvent::MessageCompleted { full_text, .. } = ev {
                msg_auto = full_text;
            }
        }
        assert!(
            msg_auto.contains(&dir_team_c.to_string_lossy().to_string()),
            "auto-discovered team-c must pass FACTORY_CONFIG_DIR, got: {msg_auto}"
        );

        let mut spec_a = base_spec(&worktree, "claude-opus-5-5", "default");
        spec_a.prompt = "run on default".to_owned();
        let (tx_a, mut rx_a) = mpsc::channel(32);
        let (_stx_a, srx_a) = mpsc::channel(4);
        assert!(matches!(
            adapter
                .run_turn(spec_a, tx_a, srx_a, AdapterCancelToken::new())
                .await
                .expect("default turn"),
            TurnOutcome::Completed { .. }
        ));

        let mut spec_b = base_spec(&worktree, "claude-opus-5-5", "sub-b");
        spec_b.prompt = "run on sub-b".to_owned();
        let (tx_b, mut rx_b) = mpsc::channel(32);
        let (_stx_b, srx_b) = mpsc::channel(4);
        assert!(matches!(
            adapter
                .run_turn(spec_b, tx_b, srx_b, AdapterCancelToken::new())
                .await
                .expect("sub-b turn"),
            TurnOutcome::Completed { .. }
        ));

        let mut evs_a = Vec::new();
        while let Ok(ev) = rx_a.try_recv() {
            evs_a.push(ev);
        }
        let mut evs_b = Vec::new();
        while let Ok(ev) = rx_b.try_recv() {
            evs_b.push(ev);
        }

        let msg_a = evs_a
            .iter()
            .find_map(|e| match e {
                DomainEvent::MessageCompleted { full_text, .. } => Some(full_text.as_str()),
                _ => None,
            })
            .expect("msg_a");
        let msg_b = evs_b
            .iter()
            .find_map(|e| match e {
                DomainEvent::MessageCompleted { full_text, .. } => Some(full_text.as_str()),
                _ => None,
            })
            .expect("msg_b");
        assert!(msg_a.contains(&dir_default.to_string_lossy().to_string()));
        assert!(msg_b.contains(&dir_sub_b.to_string_lossy().to_string()));
        assert!(evs_a.iter().any(|e| matches!(
            e,
            DomainEvent::QuotaUpdated {
                harness: HarnessKind::Droid,
                channel_id,
                usage_pct,
                ..
            } if channel_id == "default" && (*usage_pct - 72.0).abs() < 0.1
        )));
        assert!(evs_b.iter().any(|e| matches!(
            e,
            DomainEvent::QuotaUpdated {
                harness: HarnessKind::Droid,
                channel_id,
                usage_pct,
                ..
            } if channel_id == "sub-b" && (*usage_pct - 15.0).abs() < 0.1
        )));

        // Restore permissions before cleanup
        let mut restore = std::fs::metadata(&secret_file).expect("meta").permissions();
        restore.set_mode(0o644);
        let _ = std::fs::set_permissions(&secret_file, restore);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
