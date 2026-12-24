#![cfg(unix)]

use cc_adapters::{
    AdapterCancelToken, ApprovalWaitOutcome, CodexAdapter, CodexAdapterConfig,
    DesignImageGenerator, DesignImageRequest, HarnessAdapter, MidTurnSteerSignal,
    PendingToolApprovalRequest, TurnApprovalHandler, TurnImageAttachment, TurnOutcome, TurnSpec,
    build_deterministic_mock_png, encode_powershell_utf16le_base64,
};
use cc_protocol::{
    DomainEvent, EffortLevel, ErrorCode, ExecutorTriple, HarnessKind, PermissionLevel, QuotaHealth,
    RoleSlot, SessionTrustRule, SteerMode, ToolCategory, TurnErrorCategory,
};
use std::collections::VecDeque;
use std::future::Future;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{Notify, mpsc};

fn temp_dir_unique(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "cc_s18_codex_{label}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn write_fake_codex(dir: &Path, script: &str) -> PathBuf {
    let path = dir.join("codex");
    std::fs::write(&path, script).expect("write fake codex");
    let mut perms = std::fs::metadata(&path).expect("meta").permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&path, perms).expect("chmod +x");
    path
}

fn base_spec(worktree: &Path, model_id: &str, effort: EffortLevel) -> TurnSpec {
    TurnSpec {
        host_id: "host-s18-test".to_owned(),
        task_id: "task-s18-1".to_owned(),
        session_id: "sess-s18-1".to_owned(),
        turn_seq: 1,
        role: RoleSlot::Implementer,
        triple: ExecutorTriple {
            harness: HarnessKind::Codex,
            model_id: model_id.to_owned(),
            effort,
        },
        channel_id: "default".to_owned(),
        permission_level: PermissionLevel::Supervised,
        worktree_path: worktree.to_path_buf(),
        prompt: "implement feature".to_owned(),
        mentions: Vec::new(),
        asset_hashes: Vec::new(),
        expanded_context: None,
        image_attachments: Vec::new(),
        external_thread_id: None,
        project_safe_commands: vec!["cargo test".to_owned()],
        session_trust_rules: Vec::new(),
        approval_handler: None,
        mcp_stdio: None,
    }
}

struct ScriptedApprovalHandler {
    decisions: Mutex<VecDeque<ApprovalWaitOutcome>>,
    observed: Mutex<Vec<PendingToolApprovalRequest>>,
    on_request: Option<Arc<Notify>>,
    hold_forever: bool,
}

impl ScriptedApprovalHandler {
    fn new(decisions: Vec<ApprovalWaitOutcome>) -> Arc<Self> {
        Arc::new(Self {
            decisions: Mutex::new(decisions.into()),
            observed: Mutex::new(Vec::new()),
            on_request: None,
            hold_forever: false,
        })
    }

    fn holding(on_request: Arc<Notify>) -> Arc<Self> {
        Arc::new(Self {
            decisions: Mutex::new(VecDeque::new()),
            observed: Mutex::new(Vec::new()),
            on_request: Some(on_request),
            hold_forever: true,
        })
    }

    fn observed(&self) -> Vec<PendingToolApprovalRequest> {
        self.observed.lock().expect("lock").clone()
    }
}

impl TurnApprovalHandler for ScriptedApprovalHandler {
    fn request_approval<'a>(
        &'a self,
        req: PendingToolApprovalRequest,
    ) -> Pin<Box<dyn Future<Output = ApprovalWaitOutcome> + Send + 'a>> {
        Box::pin(async move {
            self.observed.lock().expect("lock").push(req);
            if let Some(ref notify) = self.on_request {
                notify.notify_waiters();
            }
            if self.hold_forever {
                std::future::pending::<()>().await;
            }
            self.decisions
                .lock()
                .expect("lock")
                .pop_front()
                .unwrap_or(ApprovalWaitOutcome::Rejected {
                    reason: "default reject".to_owned(),
                })
        })
    }
}

const FAKE_CODEX_PY: &str = r#"#!/usr/bin/env python3
import json
import os
import sys
import time

if len(sys.argv) >= 2 and sys.argv[1] == "--version":
    print("codex-cli 0.171.0")
    sys.exit(0)

wire_log = os.environ.get("CODEX_WIRE_LOG")
mode = os.environ.get("CODEX_FAKE_MODE", "happy")
secret_sample = os.environ.get("CODEX_FAKE_SECRET", "")
pwsh_cmd = os.environ.get("CODEX_FAKE_DANGEROUS_CMD", "shutdown -h now")

def log_wire(obj):
    if wire_log:
        with open(wire_log, "a", encoding="utf-8") as f:
            f.write(json.dumps(obj) + "\n")

def emit(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

def read_msg():
    line = sys.stdin.readline()
    if not line:
        return None
    obj = json.loads(line)
    log_wire(obj)
    return obj

thread_id = "thread-codex-s18-001"
turn_id = "turn-codex-s18-001"

while True:
    msg = read_msg()
    if msg is None:
        break
    method = msg.get("method")
    req_id = msg.get("id")
    params = msg.get("params") or {}

    if method == "initialize":
        if mode == "boot_timeout":
            time.sleep(10)
            sys.exit(0)
        emit({"jsonrpc": "2.0", "id": req_id, "result": {"userAgent": "codex-fake/0.171"}})
    elif method == "initialized":
        continue
    elif method == "model/list":
        emit({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "data": [
                    {
                        "id": "gpt-6.2-sol",
                        "model": "gpt-6.2-sol",
                        "displayName": "GPT-6.2 Sol",
                        "hidden": False,
                        "supportedReasoningEfforts": [
                            {"reasoningEffort": "low", "description": "low"},
                            {"reasoningEffort": "medium", "description": "med"},
                            {"reasoningEffort": "high", "description": "high"},
                            {"reasoningEffort": "xhigh", "description": "xhigh"}
                        ],
                        "inputModalities": ["text", "image"]
                    },
                    {
                        "id": "o3",
                        "model": "o3",
                        "displayName": "o3",
                        "hidden": False,
                        "supportedReasoningEfforts": [
                            {"reasoningEffort": "low", "description": "low"},
                            {"reasoningEffort": "medium", "description": "med"},
                            {"reasoningEffort": "high", "description": "high"}
                        ],
                        "inputModalities": ["text", "image"]
                    }
                ],
                "nextCursor": None
            }
        })
    elif method == "account/rateLimits/read":
        emit({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "ordinaryUsageAllowed": True,
                "rateLimits": {
                    "limitId": "codex",
                    "limitName": "Codex",
                    "normalModelSlug": None,
                    "primary": {"usedPercent": 85.0, "windowDurationMins": 300, "resetsAt": 1760007200},
                    "secondary": {"usedPercent": 42.0, "windowDurationMins": 10080, "resetsAt": 1760500000},
                    "spendControlReached": False,
                    "rateLimitReachedType": None
                }
            }
        })
    elif method == "thread/start":
        emit({"jsonrpc": "2.0", "id": req_id, "result": {"thread": {"id": thread_id}}})
    elif method == "thread/resume":
        thread_id = params.get("threadId", thread_id)
        emit({"jsonrpc": "2.0", "id": req_id, "result": {"thread": {"id": thread_id}}})
    elif method == "turn/start":
        emit({"jsonrpc": "2.0", "id": req_id, "result": {"turn": {"id": turn_id, "status": "inProgress"}}})
        emit({"jsonrpc": "2.0", "method": "turn/started", "params": {"threadId": thread_id, "turn": {"id": turn_id, "status": "inProgress"}}})

        if mode == "happy":
            emit({"jsonrpc": "2.0", "method": "item/reasoning/summaryTextDelta", "params": {"delta": "分析任务目标并检查工作区\n"}})
            emit({"jsonrpc": "2.0", "method": "item/completed", "params": {"item": {"type": "reasoning", "id": "rs-1", "summary": [], "content": []}}})
            # Read-only shell command
            emit({"jsonrpc": "2.0", "method": "item/started", "params": {"item": {"type": "commandExecution", "id": "cmd-ro", "command": "git status --short", "commandActions": [{"type": "read"}]}}})
            emit({"jsonrpc": "2.0", "method": "item/commandExecution/outputDelta", "params": {"itemId": "cmd-ro", "delta": "M src/lib.rs\n" + ("X" * 3000)}} )
            emit({"jsonrpc": "2.0", "method": "item/completed", "params": {"item": {"type": "commandExecution", "id": "cmd-ro", "status": "completed", "exitCode": 0, "durationMs": 45}}})
            # File change item
            emit({"jsonrpc": "2.0", "method": "item/started", "params": {"item": {"type": "fileChange", "id": "fc-1", "changes": [{"path": "src/codex_demo.rs", "diff": "+pub fn ok() {}\n-pub fn old() {}\n"}]}}})
            emit({"jsonrpc": "2.0", "method": "item/completed", "params": {"item": {"type": "fileChange", "id": "fc-1", "status": "completed", "changes": [{"path": "src/codex_demo.rs", "diff": "+pub fn ok() {}\n+pub fn two() {}\n-pub fn old() {}\n"}]}}})
            # Token usage + quota telemetry
            emit({"jsonrpc": "2.0", "method": "thread/tokenUsage/updated", "params": {"threadId": thread_id, "turnId": turn_id, "tokenUsage": {"total": {"totalTokens": 4000, "inputTokens": 3000, "outputTokens": 1000}, "last": {"totalTokens": 4000, "inputTokens": 3000, "outputTokens": 1000}, "modelContextWindow": 200000}}})
            emit({"jsonrpc": "2.0", "method": "account/rateLimits/updated", "params": {"rateLimits": {"primary": {"usedPercent": 72.0, "resetsAt": 1760003600}, "secondary": None, "spendControlReached": False}}})
            emit({"jsonrpc": "2.0", "method": "item/agentMessage/delta", "params": {"delta": f"已按要求完成，脱敏样本：{secret_sample}"}})
            emit({"jsonrpc": "2.0", "method": "item/completed", "params": {"item": {"type": "agentMessage", "id": "msg-1", "text": f"已按要求完成，脱敏样本：{secret_sample}"}}})
            emit({"jsonrpc": "2.0", "method": "turn/completed", "params": {"threadId": thread_id, "turn": {"id": turn_id, "status": "completed"}}})
        elif mode == "layer0_block":
            emit({"jsonrpc": "2.0", "method": "item/started", "params": {"item": {"type": "commandExecution", "id": "cmd-danger", "command": pwsh_cmd, "cwd": params.get("cwd")}}})
            emit({"jsonrpc": "2.0", "id": 9001, "method": "item/commandExecution/requestApproval", "params": {"itemId": "cmd-danger", "command": pwsh_cmd, "cwd": params.get("cwd")}})
            reply = read_msg()
            log_wire({"observed_approval_reply": reply})
            emit({"jsonrpc": "2.0", "method": "turn/completed", "params": {"threadId": thread_id, "turn": {"id": turn_id, "status": "completed"}}})
        elif mode == "layer0_omitted_cmd_cached":
            emit({"jsonrpc": "2.0", "method": "item/started", "params": {"item": {"type": "commandExecution", "id": "cmd-omit-cached", "command": pwsh_cmd, "cwd": params.get("cwd")}}})
            # Approval omits `command` — adapter MUST recover it from `item/started` cache and block!
            emit({"jsonrpc": "2.0", "id": 9002, "method": "item/commandExecution/requestApproval", "params": {"itemId": "cmd-omit-cached", "cwd": params.get("cwd")}})
            reply = read_msg()
            log_wire({"observed_approval_reply": reply})
            emit({"jsonrpc": "2.0", "method": "turn/completed", "params": {"threadId": thread_id, "turn": {"id": turn_id, "status": "completed"}}})
        elif mode == "layer0_omitted_cmd_missing":
            # Approval omits `command` AND there is no cached command — FullAuto MUST fail-closed (decline)!
            emit({"jsonrpc": "2.0", "id": 9003, "method": "item/commandExecution/requestApproval", "params": {"itemId": "cmd-omit-none", "cwd": params.get("cwd")}})
            reply = read_msg()
            log_wire({"observed_approval_reply": reply})
            emit({"jsonrpc": "2.0", "method": "turn/completed", "params": {"threadId": thread_id, "turn": {"id": turn_id, "status": "completed"}}})
        elif mode == "non_delta_reasoning":
            emit({"jsonrpc": "2.0", "method": "item/started", "params": {"item": {"type": "reasoning", "id": "rs-nodelta"}}})
            emit({"jsonrpc": "2.0", "method": "item/completed", "params": {"item": {"type": "reasoning", "id": "rs-nodelta", "summary": ["直接汇总的推理结论"]}}})
            emit({"jsonrpc": "2.0", "method": "item/completed", "params": {"item": {"type": "agentMessage", "id": "msg-nd", "text": "完成"}}})
            emit({"jsonrpc": "2.0", "method": "turn/completed", "params": {"threadId": thread_id, "turn": {"id": turn_id, "status": "completed"}}})
        elif mode == "approvals":
            # 1. Safe whitelisted command -> auto accept without prompting
            emit({"jsonrpc": "2.0", "id": 101, "method": "item/commandExecution/requestApproval", "params": {"itemId": "cmd-safe", "command": "cargo test -p cc-protocol", "cwd": params.get("cwd")}})
            r1 = read_msg()
            log_wire({"approval_r1": r1})
            # 2. Mutating command -> escalated -> AllowSession -> acceptForSession
            emit({"jsonrpc": "2.0", "id": 102, "method": "item/commandExecution/requestApproval", "params": {"itemId": "cmd-build", "command": "cargo build --release", "cwd": params.get("cwd")}})
            r2 = read_msg()
            log_wire({"approval_r2": r2})
            # 3. Another command -> escalated -> Reject -> decline
            emit({"jsonrpc": "2.0", "id": 103, "method": "item/commandExecution/requestApproval", "params": {"itemId": "cmd-push", "command": "git push origin main", "cwd": params.get("cwd")}})
            r3 = read_msg()
            log_wire({"approval_r3": r3})
            # 4. Sensitive fileChange (.env.local) -> escalated -> Hibernated
            emit({"jsonrpc": "2.0", "method": "item/started", "params": {"item": {"type": "fileChange", "id": "fc-env", "changes": [{"path": ".env.local", "diff": "+SECRET=1\n"}]}}})
            emit({"jsonrpc": "2.0", "id": 104, "method": "item/fileChange/requestApproval", "params": {"itemId": "fc-env", "reason": "edit env"}})
            r4 = read_msg()
            log_wire({"approval_r4": r4})
        elif mode == "cancel_during_approval":
            emit({"jsonrpc": "2.0", "id": 201, "method": "item/commandExecution/requestApproval", "params": {"itemId": "cmd-hold", "command": "cargo build --workspace", "cwd": params.get("cwd")}})
            # Wait for turn/interrupt or EOF
            nxt = read_msg()
            log_wire({"after_cancel": nxt})
        elif mode == "steer":
            emit({"jsonrpc": "2.0", "method": "item/reasoning/summaryTextDelta", "params": {"delta": "等待运行中实时引导…\n"}})
            # Wait for turn/steer
            steer_msg = read_msg()
            if steer_msg and steer_msg.get("method") == "turn/steer":
                emit({"jsonrpc": "2.0", "id": steer_msg.get("id"), "result": {"turnId": turn_id}})
                steered_text = steer_msg["params"]["input"][0]["text"]
                emit({"jsonrpc": "2.0", "method": "item/agentMessage/delta", "params": {"delta": f"已采纳实时引导：{steered_text}"}})
                emit({"jsonrpc": "2.0", "method": "item/completed", "params": {"item": {"type": "agentMessage", "id": "msg-steer", "text": f"已采纳实时引导：{steered_text}"}}})
                emit({"jsonrpc": "2.0", "method": "turn/completed", "params": {"threadId": thread_id, "turn": {"id": turn_id, "status": "completed"}}})
        elif mode == "rate_limit":
            emit({"jsonrpc": "2.0", "method": "account/rateLimits/updated", "params": {"rateLimits": {"primary": {"usedPercent": 85.0, "resetsAt": 1760007200}}}})
            emit({"jsonrpc": "2.0", "method": "turn/completed", "params": {"threadId": thread_id, "turn": {"id": turn_id, "status": "failed", "error": {"message": "Rate limit reached", "codexErrorInfo": "rateLimitExceeded"}}}})
        elif mode == "transient_503":
            emit({"jsonrpc": "2.0", "method": "turn/completed", "params": {"threadId": thread_id, "turn": {"id": turn_id, "status": "failed", "error": {"message": "Upstream HTTP 503", "codexErrorInfo": {"httpConnectionFailed": {"httpStatusCode": 503}}}}}})
        elif mode == "auth_expired":
            emit({"jsonrpc": "2.0", "method": "turn/completed", "params": {"threadId": thread_id, "turn": {"id": turn_id, "status": "failed", "error": {"message": "Session token expired", "codexErrorInfo": "unauthorized"}}}})
        elif mode == "handoff":
            # Try a mutating tool first -> adapter MUST decline fail-closed!
            emit({"jsonrpc": "2.0", "id": 301, "method": "item/commandExecution/requestApproval", "params": {"itemId": "cmd-mut", "command": "rm -rf target", "cwd": params.get("cwd")}})
            r = read_msg()
            log_wire({"handoff_approval": r})
            emit({"jsonrpc": "2.0", "method": "item/completed", "params": {"item": {"type": "agentMessage", "id": "msg-ho", "text": f"VERBATIM HANDOFF: auth module complete, token={secret_sample}"}}})
            emit({"jsonrpc": "2.0", "method": "turn/completed", "params": {"threadId": thread_id, "turn": {"id": turn_id, "status": "completed"}}})
"#;

#[tokio::test]
async fn codex_happy_handshake_effort_clamping_multimodal_redaction_and_truncation() {
    let tmp = temp_dir_unique("happy");
    let worktree = tmp.join("wt");
    std::fs::create_dir_all(worktree.join(".agents/task/assets")).expect("assets dir");
    std::fs::write(worktree.join(".agents/task/assets/input-abc.png"), b"png").expect("png");
    let wire_log = tmp.join("wire.jsonl");
    let bin = write_fake_codex(&tmp, FAKE_CODEX_PY);
    let secret_tok = concat!("sk-", "proj-codexSecretValue9876543210");

    let cfg = CodexAdapterConfig::with_binary(bin)
        .with_max_line_bytes(1024)
        .with_extra_env(vec![
            ("CODEX_WIRE_LOG".to_owned(), wire_log.to_string_lossy().into_owned()),
            ("CODEX_FAKE_MODE".to_owned(), "happy".to_owned()),
            ("CODEX_FAKE_SECRET".to_owned(), secret_tok.to_owned()),
        ]);
    let adapter = CodexAdapter::new(cfg);

    // 1. `probe_capabilities` discovers `model/list` + sets `SteerMode::NativeLive`
    let caps = adapter.probe_capabilities().await.expect("probe_capabilities");
    assert_eq!(caps.harness, HarnessKind::Codex);
    assert_eq!(caps.cli_version, "0.171.0");
    assert_eq!(caps.steer_mode, SteerMode::NativeLive);
    assert!(!caps.supports_updated_input);
    assert!(caps.models.contains(&"gpt-6.2-sol".to_owned()));
    assert!(caps.models.contains(&"o3".to_owned()));

    // 2. Run turn with alias `gpt-6-2-sol` + `EffortLevel::Max` (must clamp to `xhigh`) + image
    let mut spec = base_spec(&worktree, "gpt-6-2-sol", EffortLevel::Max);
    spec.image_attachments.push(TurnImageAttachment {
        blake3_hex: "abc".to_owned(),
        mime: "image/png".to_owned(),
        rel_path: ".agents/task/assets/input-abc.png".to_owned(),
        bytes: b"png".to_vec(),
    });
    let (sink_tx, mut sink_rx) = mpsc::channel(64);
    let (_steer_tx, steer_rx) = mpsc::channel(4);
    let cancel = AdapterCancelToken::new();

    let outcome = adapter
        .run_turn(spec, sink_tx, steer_rx, cancel)
        .await
        .expect("run_turn");

    match outcome {
        TurnOutcome::Completed {
            token_in,
            token_out,
            context_usage_pct,
            external_thread_id,
            ..
        } => {
            assert_eq!(token_in, 3000);
            assert_eq!(token_out, 1000);
            assert!((context_usage_pct - 2.0).abs() < 0.05);
            assert_eq!(external_thread_id.as_deref(), Some("thread-codex-s18-001"));
        }
        other => panic!("expected Completed, got {other:?}"),
    }

    let mut events = Vec::new();
    while let Ok(ev) = sink_rx.try_recv() {
        events.push(ev);
    }

    // Read-only command categorized as ReadOnly & output truncated at 1024 bytes
    assert!(events.iter().any(|e| matches!(
        e,
        DomainEvent::ToolCallStarted { call_id, category: ToolCategory::ReadOnly, .. } if call_id == "cmd-ro"
    )));
    assert!(events.iter().any(|e| matches!(
        e,
        DomainEvent::ToolCallCompleted { call_id, ok: true, output_truncated: true, .. } if call_id == "cmd-ro"
    )));
    assert!(events.iter().any(|e| matches!(
        e,
        DomainEvent::FileEdited { rel_path, additions: 2, deletions: 1 } if rel_path == "src/codex_demo.rs"
    )));
    assert!(events.iter().any(|e| matches!(
        e,
        DomainEvent::QuotaUpdated { harness: HarnessKind::Codex, usage_pct, health: QuotaHealth::Healthy, resets_at_ms: Some(1_760_003_600_000), .. } if (*usage_pct - 72.0).abs() < 0.01
    )));
    let completed_msg = events
        .iter()
        .find_map(|e| match e {
            DomainEvent::MessageCompleted { full_text, .. } => Some(full_text.as_str()),
            _ => None,
        })
        .expect("MessageCompleted");
    assert!(!completed_msg.contains(secret_tok), "secret leaked: {completed_msg}");
    assert!(completed_msg.contains("[REDACTED]"));

    // Verify wire log received `initialized`, normalized model, clamped `xhigh`, `on-request`, and `localImage`
    let wire_raw = std::fs::read_to_string(&wire_log).expect("read wire log");
    assert!(wire_raw.contains("\"method\": \"initialized\""));
    assert!(wire_raw.contains("\"model\": \"gpt-6.2-sol\""));
    assert!(wire_raw.contains("\"effort\": \"xhigh\""));
    assert!(wire_raw.contains("\"approvalPolicy\": \"on-request\""));
    assert!(wire_raw.contains("\"type\": \"localImage\""));
    assert!(wire_raw.contains("input-abc.png"));

    // 3. Second turn targeting `o3` with `EffortLevel::Xhigh` MUST clamp downward to `high`!
    let wire_log_o3 = tmp.join("wire_o3.jsonl");
    let adapter_o3 = CodexAdapter::new(
        CodexAdapterConfig::with_binary(tmp.join("codex")).with_extra_env(vec![
            ("CODEX_WIRE_LOG".to_owned(), wire_log_o3.to_string_lossy().into_owned()),
            ("CODEX_FAKE_MODE".to_owned(), "happy".to_owned()),
        ]),
    );
    let _ = adapter_o3.probe_discovered_models().await.expect("discover");
    let (tx2, _rx2) = mpsc::channel(64);
    let (_stx2, srx2) = mpsc::channel(4);
    let _ = adapter_o3
        .run_turn(base_spec(&worktree, "o3", EffortLevel::Xhigh), tx2, srx2, AdapterCancelToken::new())
        .await
        .expect("o3 turn");
    let wire_o3 = std::fs::read_to_string(&wire_log_o3).expect("read o3 wire");
    assert!(wire_o3.contains("\"model\": \"o3\""));
    assert!(wire_o3.contains("\"effort\": \"high\""));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn codex_bidirectional_approvals_layer0_full_auto_block_hibernation_and_cancel() {
    let tmp = temp_dir_unique("approvals");
    let worktree = tmp.join("wt");
    std::fs::create_dir_all(&worktree).expect("wt");
    let bin = write_fake_codex(&tmp, FAKE_CODEX_PY);

    // A. Layer-0 CommandSafetyGuard MUST block BOTH `shutdown -h now` AND PowerShell UTF-16LE Base64 EVEN in FullAuto!
    let encoded_shutdown = format!(
        "pwsh -EncodedCommand {}",
        encode_powershell_utf16le_base64("Stop-Computer -Force")
    );
    for (label, dangerous_cmd) in [
        ("shutdown_h", "shutdown -h now".to_owned()),
        ("pwsh_b64", encoded_shutdown),
    ] {
        let wire_guard = tmp.join(format!("wire_guard_{label}.jsonl"));
        let adapter_guard =
            CodexAdapter::new(CodexAdapterConfig::with_binary(bin.clone()).with_extra_env(vec![
                (
                    "CODEX_WIRE_LOG".to_owned(),
                    wire_guard.to_string_lossy().into_owned(),
                ),
                ("CODEX_FAKE_MODE".to_owned(), "layer0_block".to_owned()),
                ("CODEX_FAKE_DANGEROUS_CMD".to_owned(), dangerous_cmd),
            ]));
        let mut spec_auto = base_spec(&worktree, "gpt-6.2-sol", EffortLevel::High);
        spec_auto.permission_level = PermissionLevel::FullAuto;
        let (tx, mut rx_guard) = mpsc::channel(32);
        let (_stx, srx) = mpsc::channel(4);
        let guard_out = adapter_guard
            .run_turn(spec_auto, tx, srx, AdapterCancelToken::new())
            .await
            .expect("guard turn");
        match guard_out {
            TurnOutcome::Failed {
                category,
                error,
                retryable,
                ..
            } => {
                assert_eq!(category, TurnErrorCategory::GuardBlocked);
                assert_eq!(error.code, ErrorCode::CommandBlockedByHostGuard);
                assert!(
                    error
                        .summary
                        .contains("系统安全护栏已硬拦截高危系统命令（即使在 full_auto 模式下亦不可执行）")
                );
                assert!(!retryable);
            }
            other => panic!("expected GuardBlocked in FullAuto for {label}, got {other:?}"),
        }
        let guard_wire = std::fs::read_to_string(&wire_guard).expect("guard wire");
        assert!(guard_wire.contains("\"decision\": \"decline\""));
        // Exactly ONE `ToolCallCompleted` emitted for `cmd-danger` (zero duplicate from exit flush!)
        let mut completed_count = 0usize;
        while let Ok(ev) = rx_guard.try_recv() {
            if matches!(ev, DomainEvent::ToolCallCompleted { ref call_id, .. } if call_id == "cmd-danger") {
                completed_count += 1;
            }
        }
        assert_eq!(completed_count, 1, "expected single ToolCallCompleted on Layer-0 block");
    }

    // A2. Fail-closed when `requestApproval` omits `command` in FullAuto (both cached dangerous & totally missing)
    let wire_omit_cached = tmp.join("wire_omit_cached.jsonl");
    let adapter_omit_cached =
        CodexAdapter::new(CodexAdapterConfig::with_binary(bin.clone()).with_extra_env(vec![
            ("CODEX_WIRE_LOG".to_owned(), wire_omit_cached.to_string_lossy().into_owned()),
            ("CODEX_FAKE_MODE".to_owned(), "layer0_omitted_cmd_cached".to_owned()),
            ("CODEX_FAKE_DANGEROUS_CMD".to_owned(), "shutdown -h now".to_owned()),
        ]));
    let mut spec_auto2 = base_spec(&worktree, "gpt-6.2-sol", EffortLevel::High);
    spec_auto2.permission_level = PermissionLevel::FullAuto;
    let (tx_oc, _rx_oc) = mpsc::channel(32);
    let (_stx_oc, srx_oc) = mpsc::channel(4);
    let oc_out = adapter_omit_cached
        .run_turn(spec_auto2, tx_oc, srx_oc, AdapterCancelToken::new())
        .await
        .expect("omitted cached turn");
    assert!(matches!(
        oc_out,
        TurnOutcome::Failed {
            category: TurnErrorCategory::GuardBlocked,
            ..
        }
    ));

    let wire_omit_missing = tmp.join("wire_omit_missing.jsonl");
    let adapter_omit_missing =
        CodexAdapter::new(CodexAdapterConfig::with_binary(bin.clone()).with_extra_env(vec![
            ("CODEX_WIRE_LOG".to_owned(), wire_omit_missing.to_string_lossy().into_owned()),
            ("CODEX_FAKE_MODE".to_owned(), "layer0_omitted_cmd_missing".to_owned()),
        ]));
    let mut spec_auto3 = base_spec(&worktree, "gpt-6.2-sol", EffortLevel::High);
    spec_auto3.permission_level = PermissionLevel::FullAuto;
    let (tx_om, _rx_om) = mpsc::channel(32);
    let (_stx_om, srx_om) = mpsc::channel(4);
    let _ = adapter_omit_missing
        .run_turn(spec_auto3, tx_om, srx_om, AdapterCancelToken::new())
        .await
        .expect("omitted missing turn");
    let om_wire = std::fs::read_to_string(&wire_omit_missing).expect("om wire");
    assert!(
        om_wire.contains("\"decision\": \"decline\""),
        "FullAuto MUST fail-closed (decline) when command payload is omitted"
    );

    // B. Supervised approvals: safe auto-allow, AllowSession -> acceptForSession, Reject -> decline, .env -> Hibernated
    let wire_apr = tmp.join("wire_apr.jsonl");
    let adapter_apr = CodexAdapter::new(CodexAdapterConfig::with_binary(bin.clone()).with_extra_env(vec![
        ("CODEX_WIRE_LOG".to_owned(), wire_apr.to_string_lossy().into_owned()),
        ("CODEX_FAKE_MODE".to_owned(), "approvals".to_owned()),
    ]));
    let handler = ScriptedApprovalHandler::new(vec![
        ApprovalWaitOutcome::Approved {
            updated_input_json: None,
            added_trust_rule: Some(SessionTrustRule {
                rule_id: "r1".to_owned(),
                kind: "shell_prefix".to_owned(),
                pattern: "cargo build".to_owned(),
                created_at_ms: 100,
            }),
        },
        ApprovalWaitOutcome::Rejected {
            reason: "no push".to_owned(),
        },
        ApprovalWaitOutcome::Hibernated {
            approval_id: "apr-hib-s18".to_owned(),
        },
    ]);
    let mut spec_sup = base_spec(&worktree, "gpt-6.2-sol", EffortLevel::High);
    spec_sup.approval_handler = Some(handler.clone());
    let (tx2, _rx2) = mpsc::channel(64);
    let (_stx2, srx2) = mpsc::channel(4);
    let apr_out = adapter_apr
        .run_turn(spec_sup, tx2, srx2, AdapterCancelToken::new())
        .await
        .expect("approval turn");
    match apr_out {
        TurnOutcome::Hibernated {
            approval_id,
            external_thread_id,
            ..
        } => {
            assert_eq!(approval_id, "apr-hib-s18");
            assert_eq!(external_thread_id.as_deref(), Some("thread-codex-s18-001"));
        }
        other => panic!("expected Hibernated, got {other:?}"),
    }

    let observed = handler.observed();
    // Safe `cargo test -p cc-protocol` did NOT escalate -> exactly 3 escalations
    assert_eq!(observed.len(), 3);
    assert!(!observed[0].supports_updated_input);
    assert_eq!(observed[0].session_trust_prefix.as_deref(), Some("cargo build"));
    // High-risk `git push` MUST forbid session trust!
    assert_eq!(observed[1].session_trust_prefix, None);
    // Sensitive `.env.local` file edit MUST forbid session trust!
    assert_eq!(observed[2].session_trust_prefix, None);

    let apr_wire = std::fs::read_to_string(&wire_apr).expect("apr wire");
    assert!(apr_wire.contains("\"approval_r1\": {\"jsonrpc\": \"2.0\", \"id\": 101, \"result\": {\"decision\": \"accept\"}}"));
    assert!(apr_wire.contains("\"approval_r2\": {\"jsonrpc\": \"2.0\", \"id\": 102, \"result\": {\"decision\": \"acceptForSession\"}}"));
    assert!(apr_wire.contains("\"approval_r3\": {\"jsonrpc\": \"2.0\", \"id\": 103, \"result\": {\"decision\": \"decline\"}}"));

    // C. Cancel responsiveness during pending approval wait (`biased; _ = cancel.cancelled()`)
    let wire_cancel = tmp.join("wire_cancel.jsonl");
    let adapter_cancel = CodexAdapter::new(CodexAdapterConfig::with_binary(bin).with_extra_env(vec![
        ("CODEX_WIRE_LOG".to_owned(), wire_cancel.to_string_lossy().into_owned()),
        ("CODEX_FAKE_MODE".to_owned(), "cancel_during_approval".to_owned()),
    ]));
    let notify = Arc::new(Notify::new());
    let hold_handler = ScriptedApprovalHandler::holding(Arc::clone(&notify));
    let mut spec_cancel = base_spec(&worktree, "gpt-6.2-sol", EffortLevel::High);
    spec_cancel.approval_handler = Some(hold_handler);
    let cancel = AdapterCancelToken::new();
    let cancel_bg = cancel.clone();
    tokio::spawn(async move {
        notify.notified().await;
        cancel_bg.cancel();
    });
    let (tx3, _rx3) = mpsc::channel(32);
    let (_stx3, srx3) = mpsc::channel(4);
    let cancel_out = tokio::time::timeout(
        Duration::from_secs(3),
        adapter_cancel.run_turn(spec_cancel, tx3, srx3, cancel),
    )
    .await
    .expect("cancel must return immediately")
    .expect("turn ok");
    assert!(matches!(cancel_out, TurnOutcome::Interrupted { .. }));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn codex_native_live_mid_turn_steer_injects_without_restart() {
    let tmp = temp_dir_unique("steer");
    let worktree = tmp.join("wt");
    std::fs::create_dir_all(&worktree).expect("wt");
    let wire_log = tmp.join("wire_steer.jsonl");
    let bin = write_fake_codex(&tmp, FAKE_CODEX_PY);

    let adapter = CodexAdapter::new(CodexAdapterConfig::with_binary(bin).with_extra_env(vec![
        ("CODEX_WIRE_LOG".to_owned(), wire_log.to_string_lossy().into_owned()),
        ("CODEX_FAKE_MODE".to_owned(), "steer".to_owned()),
    ]));
    let (sink_tx, mut sink_rx) = mpsc::channel(64);
    let (steer_tx, steer_rx) = mpsc::channel(4);
    let cancel = AdapterCancelToken::new();

    let run_handle = tokio::spawn({
        let adapter = adapter.clone();
        let spec = base_spec(&worktree, "gpt-6.2-sol", EffortLevel::High);
        async move { adapter.run_turn(spec, sink_tx, steer_rx, cancel).await }
    });

    // Wait until thinking delta arrives, then send live steer
    let mut events = Vec::new();
    while let Some(ev) = sink_rx.recv().await {
        let is_thinking = matches!(ev, DomainEvent::ThinkingDelta { .. });
        events.push(ev);
        if is_thinking {
            steer_tx
                .send(MidTurnSteerSignal {
                    text: "优先补齐单测断言".to_owned(),
                    force_preempt: false,
                })
                .await
                .expect("send steer");
            break;
        }
    }
    while let Some(ev) = sink_rx.recv().await {
        events.push(ev);
    }

    let outcome = run_handle.await.expect("join").expect("turn ok");
    assert!(matches!(outcome, TurnOutcome::Completed { .. }));
    assert!(events.iter().any(|e| matches!(
        e,
        DomainEvent::TurnSteered {
            mode: SteerMode::NativeLive,
            waiting_tool_call_id: None,
            text,
            ..
        } if text == "优先补齐单测断言"
    )));
    assert!(events.iter().any(|e| matches!(
        e,
        DomainEvent::MessageCompleted { full_text, .. } if full_text.contains("优先补齐单测断言")
    )));

    let wire = std::fs::read_to_string(&wire_log).expect("wire");
    assert!(wire.contains("\"method\": \"turn/steer\""));
    assert!(wire.contains("\"expectedTurnId\": \"turn-codex-s18-001\""));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn codex_quota_probe_error_classification_and_authoritative_handoff() {
    let tmp = temp_dir_unique("errors");
    let worktree = tmp.join("wt");
    std::fs::create_dir_all(&worktree).expect("wt");
    let bin = write_fake_codex(&tmp, FAKE_CODEX_PY);
    let secret_tok = concat!("gh", "p_FakeSecretToken1234567890abcdef1234");

    // 1. Real rate limit -> `RateLimitExhausted` + `QuotaUpdated(Exhausted)`
    let adapter_rl = CodexAdapter::new(CodexAdapterConfig::with_binary(bin.clone()).with_extra_env(vec![
        ("CODEX_FAKE_MODE".to_owned(), "rate_limit".to_owned()),
    ]));
    let (tx_rl, mut rx_rl) = mpsc::channel(32);
    let (_stx, srx) = mpsc::channel(4);
    let rl_out = adapter_rl
        .run_turn(base_spec(&worktree, "gpt-6.2-sol", EffortLevel::High), tx_rl, srx, AdapterCancelToken::new())
        .await
        .expect("rl turn");
    match rl_out {
        TurnOutcome::Failed {
            category,
            error,
            retryable,
            external_thread_id,
        } => {
            assert_eq!(category, TurnErrorCategory::RateLimitExhausted);
            assert_eq!(error.code, ErrorCode::RateLimitExhausted);
            assert!(!retryable);
            assert_eq!(external_thread_id.as_deref(), Some("thread-codex-s18-001"));
        }
        other => panic!("expected RateLimitExhausted, got {other:?}"),
    }
    let mut rl_events = Vec::new();
    while let Ok(ev) = rx_rl.try_recv() {
        rl_events.push(ev);
    }
    assert!(rl_events.iter().any(|e| matches!(
        e,
        DomainEvent::QuotaUpdated { health: QuotaHealth::Warning, .. }
    )));
    assert!(rl_events.iter().any(|e| matches!(
        e,
        DomainEvent::QuotaUpdated { health: QuotaHealth::Exhausted, usage_pct, .. } if (*usage_pct - 100.0).abs() < 0.01
    )));

    // 2. Transient HTTP 503 -> `TransientNetwork` with ZERO `RateLimitExhausted` / `QuotaHealth::Exhausted`
    let adapter_503 = CodexAdapter::new(CodexAdapterConfig::with_binary(bin.clone()).with_extra_env(vec![
        ("CODEX_FAKE_MODE".to_owned(), "transient_503".to_owned()),
    ]));
    let (tx_503, mut rx_503) = mpsc::channel(32);
    let (_stx2, srx2) = mpsc::channel(4);
    let net_out = adapter_503
        .run_turn(base_spec(&worktree, "gpt-6.2-sol", EffortLevel::High), tx_503, srx2, AdapterCancelToken::new())
        .await
        .expect("503 turn");
    match net_out {
        TurnOutcome::Failed {
            category,
            error,
            retryable,
            ..
        } => {
            assert_eq!(category, TurnErrorCategory::TransientNetwork);
            assert_eq!(error.code, ErrorCode::TurnExecutionFailed);
            assert!(retryable);
        }
        other => panic!("expected TransientNetwork, got {other:?}"),
    }
    while let Ok(ev) = rx_503.try_recv() {
        assert!(!matches!(
            ev,
            DomainEvent::QuotaUpdated {
                health: QuotaHealth::Exhausted,
                ..
            }
        ));
    }

    // 3. `unauthorized` -> `AuthExpired` preserving `external_thread_id`
    let adapter_auth = CodexAdapter::new(CodexAdapterConfig::with_binary(bin.clone()).with_extra_env(vec![
        ("CODEX_FAKE_MODE".to_owned(), "auth_expired".to_owned()),
    ]));
    let (tx_auth, _rx_auth) = mpsc::channel(32);
    let (_stx3, srx3) = mpsc::channel(4);
    let auth_out = adapter_auth
        .run_turn(base_spec(&worktree, "gpt-6.2-sol", EffortLevel::High), tx_auth, srx3, AdapterCancelToken::new())
        .await
        .expect("auth turn");
    match auth_out {
        TurnOutcome::Failed {
            category,
            error,
            retryable,
            external_thread_id,
        } => {
            assert_eq!(category, TurnErrorCategory::AuthExpired);
            assert_eq!(error.code, ErrorCode::HarnessAuthExpired);
            assert!(retryable);
            assert_eq!(external_thread_id.as_deref(), Some("thread-codex-s18-001"));
        }
        other => panic!("expected AuthExpired, got {other:?}"),
    }

    // 4. `probe_quota` calls `account/rateLimits/read`
    let quotas = adapter_rl.probe_quota().await.expect("probe_quota");
    assert_eq!(quotas.len(), 1);
    assert_eq!(quotas[0].harness, HarnessKind::Codex);
    assert_eq!(quotas[0].health, QuotaHealth::Warning);
    assert!((quotas[0].usage_pct - 85.0).abs() < 0.01);
    assert_eq!(quotas[0].resets_at_ms, Some(1_760_007_200_000));

    // 5. `extract_authoritative_handoff` uses `thread/resume` read-only, declines tools fail-closed, redacts secrets
    let wire_ho = tmp.join("wire_handoff.jsonl");
    let adapter_ho = CodexAdapter::new(CodexAdapterConfig::with_binary(bin.clone()).with_extra_env(vec![
        ("CODEX_WIRE_LOG".to_owned(), wire_ho.to_string_lossy().into_owned()),
        ("CODEX_FAKE_MODE".to_owned(), "handoff".to_owned()),
        ("CODEX_FAKE_SECRET".to_owned(), secret_tok.to_owned()),
    ]));
    let summary = adapter_ho
        .extract_authoritative_handoff("thread-ho-42", &worktree)
        .await
        .expect("extract handoff")
        .expect("some summary");
    assert!(summary.contains("VERBATIM HANDOFF: auth module complete"));
    assert!(!summary.contains(secret_tok));
    assert!(summary.contains("[REDACTED]"));
    let ho_wire = std::fs::read_to_string(&wire_ho).expect("ho wire");
    assert!(ho_wire.contains("\"method\": \"thread/resume\""));
    assert!(ho_wire.contains("\"sandbox\": \"read-only\""));
    assert!(ho_wire.contains("\"handoff_approval\": {\"jsonrpc\": \"2.0\", \"id\": 301, \"result\": {\"decision\": \"decline\"}}"));

    // 6. `boot_timeout` returns `TurnOutcome::Failed { category: BootTimeout, error: HARNESS_BOOT_TIMEOUT }` + exact summary
    let mut cfg_timeout = CodexAdapterConfig::with_binary(bin.clone()).with_extra_env(vec![
        ("CODEX_FAKE_MODE".to_owned(), "boot_timeout".to_owned()),
    ]);
    cfg_timeout.boot_timeout = Duration::from_millis(250);
    let adapter_timeout = CodexAdapter::new(cfg_timeout);
    let (tx_bt, _rx_bt) = mpsc::channel(16);
    let (_stx_bt, srx_bt) = mpsc::channel(4);
    let mut spec_bt = base_spec(&worktree, "gpt-6.2-sol", EffortLevel::High);
    spec_bt.external_thread_id = Some("thread-preserved-on-boot-timeout".to_owned());
    let bt_out = adapter_timeout
        .run_turn(spec_bt, tx_bt, srx_bt, AdapterCancelToken::new())
        .await
        .expect("boot timeout outcome");
    match bt_out {
        TurnOutcome::Failed {
            category,
            error,
            retryable,
            external_thread_id,
        } => {
            assert_eq!(category, TurnErrorCategory::BootTimeout);
            assert_eq!(error.code, ErrorCode::HarnessBootTimeout);
            assert_eq!(error.summary, "执行器启动超时，本地工作区未受影响");
            assert!(retryable);
            assert_eq!(
                external_thread_id.as_deref(),
                Some("thread-preserved-on-boot-timeout")
            );
        }
        other => panic!("expected TurnOutcome::Failed(BootTimeout), got {other:?}"),
    }

    // 7. Non-delta `reasoning` item/completed summary is still emitted as ThinkingDelta + ThinkingCompleted
    let adapter_nd = CodexAdapter::new(CodexAdapterConfig::with_binary(bin).with_extra_env(vec![
        ("CODEX_FAKE_MODE".to_owned(), "non_delta_reasoning".to_owned()),
    ]));
    let (tx_nd, mut rx_nd) = mpsc::channel(32);
    let (_stx_nd, srx_nd) = mpsc::channel(4);
    let _ = adapter_nd
        .run_turn(base_spec(&worktree, "gpt-6.2-sol", EffortLevel::High), tx_nd, srx_nd, AdapterCancelToken::new())
        .await
        .expect("non-delta reasoning turn");
    let mut saw_thinking_summary = false;
    let mut saw_thinking_done = false;
    while let Ok(ev) = rx_nd.try_recv() {
        match ev {
            DomainEvent::ThinkingDelta { text } if text.contains("直接汇总的推理结论") => {
                saw_thinking_summary = true;
            }
            DomainEvent::ThinkingCompleted { .. } => saw_thinking_done = true,
            _ => {}
        }
    }
    assert!(saw_thinking_summary && saw_thinking_done);

    // 8. S-27 Zero-Key Codex `ImageGenerationThreadItem` capture + AuthExpired fallback error
    let expected_png = build_deterministic_mock_png(1440, 900, b"codex-s27-zero-key");
    let png_b64 = {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.encode(&expected_png)
    };
    let img_bin = tmp.join("fake-codex-img.sh");
    let img_script = format!(
        r#"#!/bin/sh
if [ "$1" = "--version" ]; then echo "codex-cli 0.171.0"; exit 0; fi
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      printf '%s\n' '{{"jsonrpc":"2.0","id":1,"result":{{"serverInfo":{{"name":"codex-app-server"}}}}}}'
      ;;
    *'"method":"thread/start"'*)
      printf '%s\n' '{{"jsonrpc":"2.0","id":2,"result":{{"thread":{{"id":"thread-img-01"}}}}}}'
      ;;
    *'"method":"turn/start"'*)
      printf '%s\n' '{{"jsonrpc":"2.0","id":3,"result":{{"turn":{{"id":"turn-img-01","status":"inProgress"}}}}}}'
      if [ "$CODEX_IMG_MODE" = "auth_expired" ]; then
        printf '%s\n' '{{"jsonrpc":"2.0","method":"turn/completed","params":{{"turn":{{"id":"turn-img-01","status":"failed","error":{{"message":"401 Unauthorized","codexErrorInfo":{{"httpConnectionFailed":{{"httpStatusCode":401}}}}}}}}}}}}'
      else
        printf '%s\n' '{{"jsonrpc":"2.0","method":"item/started","params":{{"item":{{"type":"imageGeneration","id":"img-item-1","revisedPrompt":"Clean dark studio dashboard"}}}}}}'
        printf '%s\n' '{{"jsonrpc":"2.0","method":"item/completed","params":{{"item":{{"type":"imageGeneration","id":"img-item-1","status":"completed","mimeType":"image/png","revisedPrompt":"Clean dark studio dashboard","result":"data:image/png;base64,{png_b64}"}}}}}}'
        printf '%s\n' '{{"jsonrpc":"2.0","method":"turn/completed","params":{{"turn":{{"id":"turn-img-01","status":"completed"}}}}}}'
      fi
      ;;
  esac
done
"#
    );
    std::fs::write(&img_bin, img_script).expect("write fake codex img script");
    std::fs::set_permissions(&img_bin, std::fs::Permissions::from_mode(0o755))
        .expect("chmod fake codex img");

    let img_adapter = CodexAdapter::new(CodexAdapterConfig::with_binary(img_bin.clone()));
    let generated = img_adapter
        .generate_design_image(DesignImageRequest {
            host_id: "host-mac".to_owned(),
            task_id: "task-s27".to_owned(),
            worktree_path: worktree.clone(),
            prompt: "生成暗色线性工坊风格设计稿".to_owned(),
            reference_image: None,
            channel_id: Some("default".to_owned()),
        })
        .await
        .expect("CodexAdapter::generate_design_image must capture ImageGenerationThreadItem PNG");
    assert_eq!(generated.mime, "image/png");
    assert_eq!(generated.bytes, expected_png);
    assert_eq!(
        generated.revised_prompt.as_deref(),
        Some("Clean dark studio dashboard")
    );

    let auth_adapter = CodexAdapter::new(
        CodexAdapterConfig::with_binary(img_bin).with_extra_env(vec![(
            "CODEX_IMG_MODE".to_owned(),
            "auth_expired".to_owned(),
        )]),
    );
    let auth_err = auth_adapter
        .generate_design_image(DesignImageRequest {
            host_id: "host-mac".to_owned(),
            task_id: "task-s27".to_owned(),
            worktree_path: worktree.clone(),
            prompt: "测试未登录降级引导".to_owned(),
            reference_image: None,
            channel_id: None,
        })
        .await
        .expect_err("auth_expired must return structured AppError");
    assert_eq!(auth_err.code, ErrorCode::HarnessAuthExpired);
    assert!(auth_err.summary.contains("参考设计稿"));

    let _ = std::fs::remove_dir_all(&tmp);
}
