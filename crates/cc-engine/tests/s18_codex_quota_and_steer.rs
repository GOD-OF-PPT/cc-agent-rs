#![cfg(unix)]

use cc_adapters::{
    AgyAcpAdapter, ClaudeAdapter, CodexAdapter, CodexAdapterConfig, DoctorProbeConfig,
    HostDoctorProber, MultiHarnessAdapter, TRUST_KIND_FILE_EDIT,
};
use cc_crypto::SecretRedactor;
use cc_db::{
    ClientReplicaStore, HostMutation, HostStore, SqliteClientReplicaStore, SqliteHostStore,
};
use cc_engine::{MinimalTaskStreamPump, list_scoped_slash_commands};
use cc_protocol::{
    ApprovalResolution, ClientCommand, ClientCommandEnvelope, DomainEvent, EffortLevel,
    ExecutorTriple, HarnessKind, PermissionLevel, QuotaHealth, RoleSlot, SteerMode, TaskDetail,
    TaskStatus, WorkMode,
};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

fn temp_dir_unique(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "cc_s18_engine_{label}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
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
            .expect("git");
        assert!(out.status.success(), "git {:?} failed", args);
    };
    run(&["init", "-b", "main"]);
    run(&["config", "user.email", "s18@example.test"]);
    run(&["config", "user.name", "S18 Test"]);
    std::fs::write(dir.join("README.md"), "# S-18 Codex Engine Test\n").expect("write readme");
    run(&["add", "."]);
    run(&["commit", "-m", "init"]);
}

fn write_exec(path: &Path, body: &str) {
    std::fs::write(path, body).expect("write exec");
    let mut perms = std::fs::metadata(path).expect("meta").permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(path, perms).expect("chmod");
}

const FAKE_CODEX_ENGINE_PY: &str = r#"#!/usr/bin/env python3
import json
import os
import sys

auth_file = os.environ.get("CODEX_AUTH_OK_FILE", "")
wire_log = os.environ.get("CODEX_WIRE_LOG", "")
steer_gate = os.environ.get("CODEX_STEER_MODE_FILE", "")

def log_wire(obj):
    if wire_log:
        with open(wire_log, "a", encoding="utf-8") as f:
            f.write(json.dumps(obj) + "\n")

def emit(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

if len(sys.argv) >= 2 and sys.argv[1] == "--version":
    print("codex-cli 0.171.0")
    sys.exit(0)

if len(sys.argv) >= 2 and sys.argv[1] in ("login", "auth", "whoami"):
    if auth_file and os.path.exists(auth_file):
        print("Logged in via ChatGPT subscription")
        sys.exit(0)
    print("not logged in", file=sys.stderr)
    sys.exit(1)

thread_id = "thread-codex-engine-77"
turn_id = "turn-codex-engine-1"

while True:
    line = sys.stdin.readline()
    if not line:
        break
    msg = json.loads(line)
    log_wire(msg)
    method = msg.get("method")
    req_id = msg.get("id")
    params = msg.get("params") or {}

    if method == "initialize":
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
                    }
                ]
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

        if auth_file and not os.path.exists(auth_file):
            emit({"jsonrpc": "2.0", "method": "turn/completed", "params": {"threadId": thread_id, "turn": {"id": turn_id, "status": "failed", "error": {"message": "Unauthorized", "codexErrorInfo": "unauthorized"}}}})
            continue

        emit({"jsonrpc": "2.0", "method": "account/rateLimits/updated", "params": {"rateLimits": {"primary": {"usedPercent": 82.5, "resetsAt": 1760011111}}}})

        if steer_gate and os.path.exists(steer_gate):
            emit({"jsonrpc": "2.0", "method": "item/reasoning/summaryTextDelta", "params": {"delta": "思考中，等待实时引导…\n"}})
            nxt_line = sys.stdin.readline()
            if nxt_line:
                nxt = json.loads(nxt_line)
                log_wire(nxt)
                if nxt.get("method") == "turn/steer":
                    emit({"jsonrpc": "2.0", "id": nxt.get("id"), "result": {"turnId": turn_id}})
                    steered = nxt["params"]["input"][0]["text"]
                    emit({"jsonrpc": "2.0", "method": "item/completed", "params": {"item": {"type": "agentMessage", "id": "m-s", "text": f"Steered ok: {steered}"}}})
            emit({"jsonrpc": "2.0", "method": "turn/completed", "params": {"threadId": thread_id, "turn": {"id": turn_id, "status": "completed"}}})
        else:
            emit({"jsonrpc": "2.0", "method": "item/completed", "params": {"item": {"type": "agentMessage", "id": "m-ok", "text": "Resumed Codex turn completed cleanly"}}})
            emit({"jsonrpc": "2.0", "method": "turn/completed", "params": {"threadId": thread_id, "turn": {"id": turn_id, "status": "completed"}}})
"#;

#[tokio::test]
async fn s18_codex_quota_persistence_live_steer_auth_resume_and_slash_isolation() {
    let tmp = temp_dir_unique("full");
    let bin_dir = tmp.join("bin");
    let home_dir = tmp.join("home");
    let repo_dir = tmp.join("repo");
    std::fs::create_dir_all(&bin_dir).expect("bin");
    std::fs::create_dir_all(&home_dir).expect("home");
    std::fs::create_dir_all(&repo_dir).expect("repo");
    init_git_repo(&repo_dir);

    // 1. Slash command isolation: `.codex/commands` visible for Codex, `.claude/commands` & `.agy/commands` hidden!
    std::fs::create_dir_all(repo_dir.join(".codex/commands")).expect("codex cmds");
    std::fs::create_dir_all(repo_dir.join(".claude/commands")).expect("claude cmds");
    std::fs::create_dir_all(repo_dir.join(".agy/commands")).expect("agy cmds");
    std::fs::write(
        repo_dir.join(".codex/commands/codex-lint.md"),
        "---\ndescription: Run Codex lint\n---\n",
    )
    .expect("codex cmd");
    std::fs::write(
        repo_dir.join(".claude/commands/claude-only.md"),
        "---\ndescription: Claude only\n---\n",
    )
    .expect("claude cmd");
    std::fs::write(
        repo_dir.join(".agy/commands/agy-only.md"),
        "---\ndescription: AGY only\n---\n",
    )
    .expect("agy cmd");
    let redactor = SecretRedactor::new();
    let codex_slashes = list_scoped_slash_commands(&repo_dir, HarnessKind::Codex, &redactor);
    assert!(codex_slashes.iter().any(|c| c.name == "/codex-lint"));
    assert!(!codex_slashes.iter().any(|c| c.name == "/claude-only"));
    assert!(!codex_slashes.iter().any(|c| c.name == "/agy-only"));

    let auth_ok_file = tmp.join("auth_ok");
    let steer_gate_file = tmp.join("steer_gate");
    let wire_log = tmp.join("wire.jsonl");
    let codex_bin = bin_dir.join("codex");
    write_exec(&codex_bin, FAKE_CODEX_ENGINE_PY);

    // Create auth_ok for Doctor probe & steer turn
    std::fs::write(&auth_ok_file, "ok").expect("auth ok");
    std::fs::write(&steer_gate_file, "on").expect("steer on");

    // 2. HostDoctorProber discovers Codex models cleanly
    let wrapper_bin_dir = tmp.join("doctor_bin");
    std::fs::create_dir_all(&wrapper_bin_dir).expect("doctor bin");
    let wrapper = wrapper_bin_dir.join("codex");
    write_exec(
        &wrapper,
        &format!(
            "#!/bin/sh\nCODEX_AUTH_OK_FILE=\"{}\" CODEX_WIRE_LOG=\"{}\" exec \"{}\" \"$@\"\n",
            auth_ok_file.display(),
            wire_log.display(),
            codex_bin.display()
        ),
    );
    let prober = Arc::new(HostDoctorProber::new(
        DoctorProbeConfig::isolated(vec![wrapper_bin_dir], home_dir.clone())
            .with_service_probe(|| true),
    ));
    let report = prober
        .probe_report("host-s18", 1_760_000_000_000)
        .await
        .expect("doctor report");
    assert!(
        report
            .discovered_models
            .iter()
            .any(|m| m.harness == HarnessKind::Codex && m.canonical_id == "gpt-6.2-sol"),
        "expected Codex gpt-6.2-sol in discovered_models: {:?}",
        report.discovered_models
    );

    // 3. MinimalTaskStreamPump + MultiHarnessAdapter(CodexAdapter) + SqliteHostStore + SqliteClientReplicaStore
    let store = Arc::new(SqliteHostStore::open_in_memory("host-s18").expect("host store"));
    let replica = SqliteClientReplicaStore::open_in_memory().expect("replica");

    let triple = ExecutorTriple {
        harness: HarnessKind::Codex,
        model_id: "gpt-6.2-sol".to_owned(),
        effort: EffortLevel::Xhigh,
    };
    let _ = store
        .commit_idempotent(
            Uuid::now_v7(),
            "client-pub",
            HostMutation::RegisterProject {
                project_id: "proj-s18".to_owned(),
                name: "s18-repo".to_owned(),
                repo_path: repo_dir.to_string_lossy().into_owned(),
                github_repo: None,
                default_branch: "main".to_owned(),
                fallback_chain: Vec::new(),
                created_at_ms: 1_760_000_000_000,
                event: DomainEvent::TaskStatusChanged {
                    status: TaskStatus::Queued,
                    reason: None,
                },
            },
        )
        .await
        .expect("register project");

    let _ = store
        .commit_idempotent(
            Uuid::now_v7(),
            "client-pub",
            HostMutation::CreateTask {
                task_id: "task-codex-1".to_owned(),
                project_id: "proj-s18".to_owned(),
                title: "Codex S-18 verification".to_owned(),
                work_mode: WorkMode::MainDir,
                branch_name: Some("main".to_owned()),
                base_branch: Some("main".to_owned()),
                worktree_path: Some(repo_dir.to_string_lossy().into_owned()),
                status: TaskStatus::Queued,
                permission_level: PermissionLevel::Supervised,
                default_triple: triple.clone(),
                channel_id: None,
                team_template_json: None,
                created_at_ms: 1_760_000_000_001,
                event: DomainEvent::TaskCreated {
                    task: TaskDetail {
                        host_id: "host-s18".to_owned(),
                        task_id: "task-codex-1".to_owned(),
                        project_id: "proj-s18".to_owned(),
                        title: "Codex S-18 verification".to_owned(),
                        work_mode: WorkMode::MainDir,
                        status: TaskStatus::Queued,
                        last_turn_seq: 0,
                        permission_level: PermissionLevel::Supervised,
                        default_triple: triple.clone(),
                        channel_id: None,
                        disposal_policy: cc_protocol::DisposalPolicy::CreatePr,
                        branch_name: Some("main".to_owned()),
                        base_branch: Some("main".to_owned()),
                        worktree_path: Some(repo_dir.to_string_lossy().into_owned()),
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

    let codex_adapter = CodexAdapter::new(CodexAdapterConfig::with_binary(codex_bin).with_extra_env(vec![
        ("CODEX_AUTH_OK_FILE".to_owned(), auth_ok_file.to_string_lossy().into_owned()),
        ("CODEX_STEER_MODE_FILE".to_owned(), steer_gate_file.to_string_lossy().into_owned()),
        ("CODEX_WIRE_LOG".to_owned(), wire_log.to_string_lossy().into_owned()),
    ]));
    let multi = Arc::new(
        MultiHarnessAdapter::new(
            ClaudeAdapter::system_default(),
            AgyAcpAdapter::system_default(),
        )
        .with_codex(codex_adapter),
    );
    let pump = MinimalTaskStreamPump::new("host-s18", Arc::clone(&store), multi)
        .with_default_triple(triple)
        .with_doctor_prober(prober);
    let mut bcast = pump.subscribe();

    // SendTurn #1 -> waits for live SteerTurn, emits QuotaUpdated(82.5% Warning) & completes
    let send_env = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: "host-s18".to_owned(),
        client_pubkey_hex: "client-pub".to_owned(),
        issued_at_ms: 1_760_000_001_000,
        command: ClientCommand::SendTurn {
            task_id: "task-codex-1".to_owned(),
            prompt: "Run Codex S-18 turn 1".to_owned(),
            mentions: Vec::new(),
            asset_hashes: Vec::new(),
            expected_last_turn_seq: None,
        },
        ed25519_sig_hex: None,
    };
    pump.handle_command(send_env, 1_760_000_001_000)
        .await
        .expect("send turn 1");

    // Wait for ThinkingDelta, then inject live NativeLive SteerTurn
    let mut saw_steered = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let mut sent_steer = false;
    while tokio::time::Instant::now() < deadline {
        let env = tokio::time::timeout(Duration::from_secs(2), bcast.recv())
            .await
            .expect("recv timeout")
            .expect("bcast");
        match env.event {
            DomainEvent::ThinkingDelta { .. } if !sent_steer => {
                sent_steer = true;
                pump.handle_command(
                    ClientCommandEnvelope {
                        client_cmd_id: Uuid::now_v7(),
                        host_id: "host-s18".to_owned(),
                        client_pubkey_hex: "client-pub".to_owned(),
                        issued_at_ms: 1_760_000_001_500,
                        command: ClientCommand::SteerTurn {
                            task_id: "task-codex-1".to_owned(),
                            text: "保持纯 Rust 零 unsafe".to_owned(),
                            force_preempt: false,
                        },
                        ed25519_sig_hex: None,
                    },
                    1_760_000_001_500,
                )
                .await
                .expect("steer turn");
            }
            DomainEvent::TurnSteered {
                mode: SteerMode::NativeLive,
                ..
            } => {
                saw_steered = true;
            }
            DomainEvent::TurnCompleted { turn_seq: 1, .. } => break,
            _ => {}
        }
    }
    assert!(saw_steered, "expected live NativeLive TurnSteered event");

    // Verify QuotaUpdated persisted atomically in BOTH HostStore and ClientReplicaStore!
    let host_quotas = store.list_quota_snapshots().await.expect("host quotas");
    assert_eq!(host_quotas.len(), 1);
    assert_eq!(host_quotas[0].harness, HarnessKind::Codex);
    assert_eq!(host_quotas[0].health, QuotaHealth::Warning);
    assert!((host_quotas[0].usage_pct - 82.5).abs() < 0.01);
    assert_eq!(host_quotas[0].resets_at_ms, Some(1_760_011_111_000));

    let replayed = store.replay_since(0, 200).await.expect("replay");
    replica
        .apply_replica_batch("host-s18", replayed)
        .await
        .expect("apply replica");
    let rep_quotas = replica.list_quotas("host-s18").await.expect("rep quotas");
    assert_eq!(rep_quotas.len(), 1);
    assert_eq!(rep_quotas[0].harness, HarnessKind::Codex);
    assert_eq!(rep_quotas[0].health, QuotaHealth::Warning);

    // 4. AuthExpired -> PausedStandby -> Relogin -> ResumeSuspendedTurn via `thread/resume`
    let _ = std::fs::remove_file(&steer_gate_file);
    let _ = std::fs::remove_file(&auth_ok_file);

    pump.handle_command(
        ClientCommandEnvelope {
            client_cmd_id: Uuid::now_v7(),
            host_id: "host-s18".to_owned(),
            client_pubkey_hex: "client-pub".to_owned(),
            issued_at_ms: 1_760_000_002_000,
            command: ClientCommand::SendTurn {
                task_id: "task-codex-1".to_owned(),
                prompt: "Run Codex turn 2 after token expired".to_owned(),
                mentions: Vec::new(),
                asset_hashes: Vec::new(),
                expected_last_turn_seq: Some(1),
            },
            ed25519_sig_hex: None,
        },
        1_760_000_002_000,
    )
    .await
    .expect("send turn 2");

    loop {
        let env = tokio::time::timeout(Duration::from_secs(3), bcast.recv())
            .await
            .expect("wait auth failed")
            .expect("bcast");
        if matches!(
            env.event,
            DomainEvent::TurnFailed {
                category: cc_protocol::TurnErrorCategory::AuthExpired,
                ..
            }
        ) {
            break;
        }
    }

    // Confirm session persisted `paused_standby` and retained `external_thread_id`
    let sess = store
        .get_active_session("task-codex-1", RoleSlot::Implementer)
        .await
        .expect("get session")
        .expect("session");
    assert_eq!(sess.status, "paused_standby");
    assert_eq!(
        sess.external_thread_id.as_deref(),
        Some("thread-codex-engine-77")
    );

    // Simulate user completing `codex login` in terminal, then clicking ResumeSuspendedTurn
    std::fs::write(&auth_ok_file, "ok").expect("relogin");
    pump.handle_command(
        ClientCommandEnvelope {
            client_cmd_id: Uuid::now_v7(),
            host_id: "host-s18".to_owned(),
            client_pubkey_hex: "client-pub".to_owned(),
            issued_at_ms: 1_760_000_003_000,
            command: ClientCommand::ResumeSuspendedTurn {
                task_id: "task-codex-1".to_owned(),
            },
            ed25519_sig_hex: None,
        },
        1_760_000_003_000,
    )
    .await
    .expect("resume suspended codex turn");

    loop {
        let env = tokio::time::timeout(Duration::from_secs(3), bcast.recv())
            .await
            .expect("wait resume completed")
            .expect("bcast");
        if matches!(env.event, DomainEvent::TurnCompleted { turn_seq: 3, .. }) {
            break;
        }
    }

    let wire = std::fs::read_to_string(&wire_log).expect("wire log");
    assert!(wire.contains("\"method\": \"thread/resume\""));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn s18_codex_file_change_allow_session_through_real_approval_manager() {
    let tmp = temp_dir_unique("file_change_trust");
    let repo = tmp.join("repo");
    std::fs::create_dir_all(&repo).expect("repo");
    init_git_repo(&repo);

    let bin_dir = tmp.join("bin");
    std::fs::create_dir_all(&bin_dir).expect("bin_dir");
    let wire_log = tmp.join("wire_fc_trust.jsonl");

    let fake_codex = bin_dir.join("codex");
    let script = r#"#!/usr/bin/env python3
import json, os, sys

if len(sys.argv) > 1 and sys.argv[1] == "--version":
    print("codex-cli 0.171.0")
    sys.exit(0)

wire_log = os.environ.get("CODEX_WIRE_LOG", "")
def log_wire(obj):
    if wire_log:
        with open(wire_log, "a", encoding="utf-8") as f:
            f.write(json.dumps(obj, ensure_ascii=False) + "\n")

def emit(obj):
    sys.stdout.write(json.dumps(obj, ensure_ascii=False) + "\n")
    sys.stdout.flush()

def read_msg():
    line = sys.stdin.readline()
    if not line:
        return None
    msg = json.loads(line)
    log_wire(msg)
    return msg

while True:
    msg = read_msg()
    if msg is None:
        break
    method = msg.get("method")
    req_id = msg.get("id")
    if method == "initialize":
        emit({"jsonrpc": "2.0", "id": req_id, "result": {"userAgent": "codex-fake/0.171"}})
    elif method == "initialized":
        continue
    elif method == "thread/start":
        emit({"jsonrpc": "2.0", "id": req_id, "result": {"thread": {"id": "thread-fc-trust-1"}}})
    elif method == "turn/start":
        emit({"jsonrpc": "2.0", "id": req_id, "result": {"turn": {"id": "turn-fc-1", "status": "inProgress"}}})
        emit({"jsonrpc": "2.0", "method": "turn/started", "params": {"threadId": "thread-fc-trust-1", "turn": {"id": "turn-fc-1", "status": "inProgress"}}})

        # 1. Regular worktree fileChange -> escalated -> AllowSession -> acceptForSession
        emit({"jsonrpc": "2.0", "method": "item/started", "params": {"item": {"type": "fileChange", "id": "fc-1", "changes": [{"path": "src/lib.rs", "diff": "+pub fn a() {}\n"}]}}})
        emit({"jsonrpc": "2.0", "id": 501, "method": "item/fileChange/requestApproval", "params": {"itemId": "fc-1", "reason": "update lib"}})
        r1 = read_msg()
        log_wire({"fc_reply_1": r1})

        # 2. Second regular worktree fileChange -> auto-allowed via live session trust -> accept
        emit({"jsonrpc": "2.0", "method": "item/started", "params": {"item": {"type": "fileChange", "id": "fc-2", "changes": [{"path": "src/main.rs", "diff": "+fn main() {}\n"}]}}})
        emit({"jsonrpc": "2.0", "id": 502, "method": "item/fileChange/requestApproval", "params": {"itemId": "fc-2", "reason": "update main"}})
        r2 = read_msg()
        log_wire({"fc_reply_2": r2})

        # 3. Mixed regular + sensitive (.env.local) -> MUST escalate & fail-closed on AllowSession (never acceptForSession)
        emit({"jsonrpc": "2.0", "method": "item/started", "params": {"item": {"type": "fileChange", "id": "fc-3", "changes": [{"path": "src/a.rs", "diff": "+// ok\n"}, {"path": ".env.local", "diff": "+KEY=1\n"}]}}})
        emit({"jsonrpc": "2.0", "id": 503, "method": "item/fileChange/requestApproval", "params": {"itemId": "fc-3", "reason": "mixed edit"}})
        r3 = read_msg()
        log_wire({"fc_reply_3": r3})

        emit({"jsonrpc": "2.0", "method": "item/completed", "params": {"item": {"type": "agentMessage", "id": "msg-fc", "text": "done"}}})
        emit({"jsonrpc": "2.0", "method": "turn/completed", "params": {"threadId": "thread-fc-trust-1", "turn": {"id": "turn-fc-1", "status": "completed"}}})
"#;
    std::fs::write(&fake_codex, script).expect("write fake codex");
    std::fs::set_permissions(&fake_codex, std::fs::Permissions::from_mode(0o755))
        .expect("chmod fake codex");

    let store = Arc::new(SqliteHostStore::open_in_memory("host-s18-fc").expect("open store"));
    let triple = ExecutorTriple {
        harness: HarnessKind::Codex,
        model_id: "gpt-6.2-sol".to_owned(),
        effort: EffortLevel::High,
    };
    let _ = store
        .commit_idempotent(
            Uuid::now_v7(),
            "client-pub",
            HostMutation::RegisterProject {
                project_id: "proj-fc".to_owned(),
                name: "FC".to_owned(),
                repo_path: repo.to_string_lossy().into_owned(),
                github_repo: None,
                default_branch: "main".to_owned(),
                fallback_chain: Vec::new(),
                created_at_ms: 1_760_000_000_000,
                event: DomainEvent::TaskStatusChanged {
                    status: TaskStatus::Queued,
                    reason: None,
                },
            },
        )
        .await
        .expect("project");

    let _ = store
        .commit_idempotent(
            Uuid::now_v7(),
            "client-pub",
            HostMutation::CreateTask {
                task_id: "task-fc-1".to_owned(),
                project_id: "proj-fc".to_owned(),
                title: "Codex FileEdit AllowSession".to_owned(),
                work_mode: WorkMode::MainDir,
                branch_name: Some("main".to_owned()),
                base_branch: Some("main".to_owned()),
                worktree_path: Some(repo.to_string_lossy().into_owned()),
                status: TaskStatus::Queued,
                permission_level: PermissionLevel::Supervised,
                default_triple: triple.clone(),
                channel_id: None,
                team_template_json: None,
                created_at_ms: 1_760_000_000_100,
                event: DomainEvent::TaskCreated {
                    task: TaskDetail {
                        host_id: "host-s18-fc".to_owned(),
                        task_id: "task-fc-1".to_owned(),
                        project_id: "proj-fc".to_owned(),
                        title: "Codex FileEdit AllowSession".to_owned(),
                        work_mode: WorkMode::MainDir,
                        status: TaskStatus::Queued,
                        last_turn_seq: 0,
                        permission_level: PermissionLevel::Supervised,
                        default_triple: triple.clone(),
                        channel_id: None,
                        disposal_policy: cc_protocol::DisposalPolicy::CreatePr,
                        branch_name: Some("main".to_owned()),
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
                        created_at_ms: 1_760_000_000_100,
                        updated_at_ms: 1_760_000_000_100,
                    },
                },
            },
        )
        .await
        .expect("task");

    let codex_adapter = CodexAdapter::new(
        CodexAdapterConfig::with_binary(fake_codex).with_extra_env(vec![(
            "CODEX_WIRE_LOG".to_owned(),
            wire_log.to_string_lossy().into_owned(),
        )]),
    );
    let multi = Arc::new(
        MultiHarnessAdapter::new(
            ClaudeAdapter::system_default(),
            AgyAcpAdapter::system_default(),
        )
        .with_codex(codex_adapter),
    );
    let pump = MinimalTaskStreamPump::new("host-s18-fc", store.clone(), multi)
        .with_default_triple(triple);
    let mut bcast = pump.subscribe();

    pump.handle_command(
        ClientCommandEnvelope {
            client_cmd_id: Uuid::now_v7(),
            host_id: "host-s18-fc".to_owned(),
            client_pubkey_hex: "client-pub".to_owned(),
            issued_at_ms: 1_760_000_001_000,
            command: ClientCommand::SendTurn {
                task_id: "task-fc-1".to_owned(),
                prompt: "Edit files".to_owned(),
                mentions: Vec::new(),
                asset_hashes: Vec::new(),
                expected_last_turn_seq: None,
            },
            ed25519_sig_hex: None,
        },
        1_760_000_001_000,
    )
    .await
    .expect("send turn");

    let mut approval_prompts = 0usize;
    let mut saw_trust_updated = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        let env = tokio::time::timeout(Duration::from_secs(2), bcast.recv())
            .await
            .expect("recv timeout")
            .expect("bcast");
        match env.event {
            DomainEvent::ApprovalRequested {
                approval_id,
                tool_name,
                session_trust_prefix,
                ..
            } => {
                approval_prompts += 1;
                assert_eq!(tool_name, "FileEdit");
                if approval_prompts == 1 {
                    assert_eq!(session_trust_prefix.as_deref(), Some("工作区常规源码文件"));
                } else {
                    assert_eq!(
                        session_trust_prefix, None,
                        "mixed regular + .env.local MUST forbid session trust"
                    );
                }
                // Intentionally send `AllowSession` for BOTH to prove server-side `derive_server_trust_rule`
                // grants session trust ONLY on regular worktree files and fails closed on `.env.local`!
                pump.handle_command(
                    ClientCommandEnvelope {
                        client_cmd_id: Uuid::now_v7(),
                        host_id: "host-s18-fc".to_owned(),
                        client_pubkey_hex: "client-pub".to_owned(),
                        issued_at_ms: 1_760_000_001_500 + (approval_prompts as i64 * 100),
                        command: ClientCommand::ResolveApproval {
                            approval_id,
                            decision: ApprovalResolution::AllowSession,
                            updated_input_json: None,
                            trust_prefix: Some("工作区常规源码文件".to_owned()),
                        },
                        ed25519_sig_hex: None,
                    },
                    1_760_000_001_500 + (approval_prompts as i64 * 100),
                )
                .await
                .expect("resolve approval");
            }
            DomainEvent::SessionTrustUpdated { rules, .. } => {
                if rules.iter().any(|r| r.kind == TRUST_KIND_FILE_EDIT) {
                    saw_trust_updated = true;
                }
            }
            DomainEvent::TurnCompleted { turn_seq: 1, .. } => break,
            _ => {}
        }
    }

    assert_eq!(
        approval_prompts, 2,
        "2nd regular file edit must auto-allow via session trust; only 1st and 3rd (.env.local) prompt"
    );
    assert!(saw_trust_updated, "expected SessionTrustUpdated for file_edit");

    let wire = std::fs::read_to_string(&wire_log).expect("wire");
    assert!(
        wire.contains("\"fc_reply_1\": {\"jsonrpc\": \"2.0\", \"id\": 501, \"result\": {\"decision\": \"acceptForSession\"}}"),
        "expected acceptForSession on regular fileChange AllowSession, got:\n{wire}"
    );
    assert!(
        wire.contains("\"fc_reply_2\": {\"jsonrpc\": \"2.0\", \"id\": 502, \"result\": {\"decision\": \"accept\"}}"),
        "expected auto-accept on 2nd regular fileChange, got:\n{wire}"
    );
    assert!(
        wire.contains("\"fc_reply_3\": {\"jsonrpc\": \"2.0\", \"id\": 503, \"result\": {\"decision\": \"accept\"}}"),
        "expected fail-closed accept (NOT acceptForSession) on mixed .env.local fileChange, got:\n{wire}"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}
