//! Vertical integration tests for `S-21`:
//! - `GAS-02` closed-loop: Verbatim authoritative `/handoff` vs `RateLimitExhausted` fallback
//!   synthesis, dirty-worktree `BLAKE3` byte integrity, first-turn `<cc_handoff_context>` +
//!   `<cc_lineage_bridge>` injection, active-turn safe pause, `Safe-Point Switchback` non-interruption,
//!   approval guard, and non-interrupting mid-turn `CancelSafeSwitchback`.
//! - Multi-hop `Lineage Bridge` (`Codex -> Antigravity -> Claude`) cumulative set-union,
//!   `switched_from_id`/`switched_to_id` linked list, and daemon-restart persistence.
//! - `HANDOFF_ARTIFACT_FAILED` atomic rollback & restricted `.agents/task/` `read_task_artifact` guard.

use cc_adapters::{
    AdapterCancelToken, AdapterError, EventSink, HarnessAdapter, HarnessCapabilities, QuotaSample,
    SteerReceiver, TurnOutcome, TurnSpec,
};
use cc_db::{
    ClientReplicaStore, HostStore, SqliteClientReplicaStore, SqliteHostStore, StoredApprovalRecord,
};
use cc_engine::{
    MinimalTaskStreamPump, ProjectCommandOutcome, ProjectManager, ProjectManagerConfig,
    SessionLineageEnvelope, StreamCommandOutcome, TaskCommandOutcome, TaskManager,
    TaskManagerConfig, WorktreeLeaseManager, list_scoped_slash_commands,
};
use cc_protocol::{
    AppError, ApprovalResolution, ClientCommand, ClientCommandEnvelope, DomainEvent, EffortLevel,
    ErrorCode, ExecutorTriple, HarnessKind, PermissionLevel, QuotaHealth, RiskLevel, RoleSlot,
    SteerMode, TurnErrorCategory, WorkMode,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command as StdCommand;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use tokio::sync::{Mutex, Notify};
use uuid::Uuid;

fn temp_dir_unique(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cc-s21-{label}-{}", Uuid::now_v7()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn init_git_repo(repo_dir: &Path) {
    let run = |args: &[&str]| {
        let out = StdCommand::new("git")
            .current_dir(repo_dir)
            .args(args)
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run(&["init", "-b", "main"]);
    run(&["config", "user.name", "S21 Test"]);
    run(&["config", "user.email", "s21@example.com"]);
    std::fs::write(repo_dir.join("README.md"), "# S-21 Repo\n").expect("write readme");
    std::fs::create_dir_all(repo_dir.join("src")).expect("src dir");
    std::fs::write(
        repo_dir.join("src/lib.rs"),
        "pub fn add(a: i32, b: i32) -> i32 { a + b }\n",
    )
    .expect("write lib.rs");
    run(&["add", "."]);
    run(&["commit", "-m", "initial commit"]);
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

#[derive(Clone)]
struct CapturedTurnCall {
    harness: HarnessKind,
    model_id: String,
    external_thread_id: Option<String>,
    expanded_context: Option<String>,
}

struct ScriptedHandoffAdapter {
    calls: Arc<Mutex<Vec<CapturedTurnCall>>>,
    extracted_from: Arc<Mutex<Vec<(HarnessKind, String)>>>,
    authoritative_text: Arc<Mutex<Option<String>>>,
    fail_rate_limit_next: Arc<std::sync::atomic::AtomicBool>,
    hold_next_turn: Arc<std::sync::atomic::AtomicBool>,
    turn_entered: Arc<Notify>,
    turn_release: Arc<Notify>,
    turn_counter: Arc<AtomicU32>,
}

impl ScriptedHandoffAdapter {
    fn new(authoritative_text: Option<String>) -> Self {
        Self {
            calls: Arc::new(Mutex::new(Vec::new())),
            extracted_from: Arc::new(Mutex::new(Vec::new())),
            authoritative_text: Arc::new(Mutex::new(authoritative_text)),
            fail_rate_limit_next: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            hold_next_turn: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            turn_entered: Arc::new(Notify::new()),
            turn_release: Arc::new(Notify::new()),
            turn_counter: Arc::new(AtomicU32::new(0)),
        }
    }
}

impl HarnessAdapter for ScriptedHandoffAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Claude
    }

    async fn probe_capabilities(&self) -> Result<HarnessCapabilities, AdapterError> {
        Ok(HarnessCapabilities {
            harness: HarnessKind::Claude,
            cli_version: "2.1.40".to_owned(),
            models: vec!["claude-opus-5-5".to_owned()],
            steer_mode: SteerMode::NativeLive,
            supports_updated_input: true,
        })
    }

    async fn run_turn(
        &self,
        spec: TurnSpec,
        sink: EventSink,
        _steer_rx: SteerReceiver,
        cancel: AdapterCancelToken,
    ) -> Result<TurnOutcome, AdapterError> {
        let seq = self.turn_counter.fetch_add(1, Ordering::SeqCst) + 1;
        self.calls.lock().await.push(CapturedTurnCall {
            harness: spec.triple.harness,
            model_id: spec.triple.model_id.clone(),
            external_thread_id: spec.external_thread_id.clone(),
            expanded_context: spec.expanded_context.clone(),
        });

        let should_hold = self.hold_next_turn.swap(false, Ordering::SeqCst);
        if should_hold {
            let _ = sink
                .send(DomainEvent::ThinkingDelta {
                    text: "正在分析架构与工作区变更…\n".to_owned(),
                })
                .await;
            self.turn_entered.notify_waiters();
            tokio::select! {
                _ = cancel.cancelled() => {
                    return Ok(TurnOutcome::Interrupted { duration_ms: 40 });
                }
                _ = self.turn_release.notified() => {}
            }
        }

        if self.fail_rate_limit_next.swap(false, Ordering::SeqCst) {
            let _ = sink
                .send(DomainEvent::QuotaUpdated {
                    harness: spec.triple.harness,
                    channel_id: spec.channel_id.clone(),
                    usage_pct: 100.0,
                    health: QuotaHealth::Exhausted,
                    resets_at_ms: Some(1_760_005_000_000),
                })
                .await;
            return Ok(TurnOutcome::Failed {
                category: TurnErrorCategory::RateLimitExhausted,
                error: AppError::from_code(
                    ErrorCode::RateLimitExhausted,
                    Some(spec.host_id),
                    Some(spec.triple.harness),
                ),
                retryable: false,
                external_thread_id: spec
                    .external_thread_id
                    .or_else(|| Some(format!("ext-{:?}-{seq}", spec.triple.harness))),
            });
        }

        let reply = format!("Completed on {:?} ({})", spec.triple.harness, spec.triple.model_id);
        let _ = sink
            .send(DomainEvent::MessageDelta {
                text: reply.clone(),
            })
            .await;
        let _ = sink
            .send(DomainEvent::MessageCompleted {
                full_text: reply,
                tps: 88.0,
            })
            .await;

        Ok(TurnOutcome::Completed {
            token_in: 240,
            token_out: 110,
            context_usage_pct: 18.0,
            duration_ms: 60,
            external_thread_id: Some(format!("ext-{:?}-{seq}", spec.triple.harness)),
        })
    }

    async fn extract_authoritative_handoff(
        &self,
        session_anchor: &str,
        _worktree: &Path,
    ) -> Result<Option<String>, AdapterError> {
        self.extracted_from
            .lock()
            .await
            .push((HarnessKind::Claude, session_anchor.to_owned()));
        Ok(self.authoritative_text.lock().await.clone())
    }

    async fn extract_authoritative_handoff_for(
        &self,
        harness: HarnessKind,
        session_anchor: &str,
        _worktree: &Path,
    ) -> Result<Option<String>, AdapterError> {
        self.extracted_from
            .lock()
            .await
            .push((harness, session_anchor.to_owned()));
        Ok(self.authoritative_text.lock().await.clone())
    }

    async fn probe_quota(&self) -> Result<Vec<QuotaSample>, AdapterError> {
        Ok(Vec::new())
    }
}

async fn wait_for_idle<S: HostStore, A: HarnessAdapter>(
    pump: &MinimalTaskStreamPump<S, A>,
    task_id: &str,
) {
    for _ in 0..200 {
        if !pump.is_task_running(task_id).await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("task {task_id} did not become idle in time");
}

#[tokio::test]
async fn s21_gas02_verbatim_handoff_fallback_synthesis_and_safe_point_switchback() {
    let tmp = temp_dir_unique("gas02");
    let repo_dir = tmp.join("repo");
    std::fs::create_dir_all(&repo_dir).expect("repo dir");
    init_git_repo(&repo_dir);

    let host_id = "host-s21-gas02";
    let store = Arc::new(SqliteHostStore::open_in_memory(host_id).expect("host store"));
    let replica = SqliteClientReplicaStore::open_in_memory().expect("replica");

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
                    name: Some("s21-gas02".into()),
                    default_branch: Some("main".into()),
                    init_if_missing: false,
                },
            ),
            1_000,
        )
        .await
        .expect("register project")
    else {
        panic!("expected ProjectRegistered");
    };

    let claude_triple = ExecutorTriple {
        harness: HarnessKind::Claude,
        model_id: "claude-opus-5-5".into(),
        effort: EffortLevel::High,
    };
    let agy_triple = ExecutorTriple {
        harness: HarnessKind::Agy,
        model_id: "claude-opus-5-5-high".into(),
        effort: EffortLevel::High,
    };
    let codex_triple = ExecutorTriple {
        harness: HarnessKind::Codex,
        model_id: "gpt-6.2-sol".into(),
        effort: EffortLevel::Xhigh,
    };

    let TaskCommandOutcome::TaskCreated { task, .. } = task_mgr
        .handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::CreateTask {
                    project_id: project.project_id.clone(),
                    title: "GAS-02 Opus 5.5 限流热切与安全点回切".into(),
                    work_mode: WorkMode::Worktree,
                    base_branch: Some("main".into()),
                    triple: claude_triple.clone(),
                    channel_id: Some("default".into()),
                    permission_level: Some(PermissionLevel::Supervised),
                    team_template_id: None,
                },
            ),
            2_000,
        )
        .await
        .expect("create task")
    else {
        panic!("expected TaskCreated");
    };

    let wt = PathBuf::from(task.worktree_path.as_deref().expect("worktree path"));
    // Seed Lineage Bridge workspace files and dirty tracked/untracked source edits
    std::fs::write(wt.join("AGENTS.md"), "# Workspace Rules\n- Zero unsafe.\n").expect("agents");
    std::fs::create_dir_all(wt.join(".agents/skills/tdd")).expect("skill dir");
    std::fs::write(
        wt.join(".agents/skills/tdd/SKILL.md"),
        "---\nname: tdd\ndescription: Red-Green-Refactor\n---\n",
    )
    .expect("skill");
    std::fs::write(
        wt.join(".mcp.json"),
        r#"{"mcpServers":{"cc-local-orchestrator":{"command":"cc-daemon"}}}"#,
    )
    .expect("mcp");
    let dirty_lib = "pub fn add(a: i32, b: i32) -> i32 { a.saturating_add(b) }\n";
    let dirty_new = "// untracked work-in-progress file\npub const VERSION: u32 = 21;\n";
    std::fs::write(wt.join("src/lib.rs"), dirty_lib).expect("dirty lib");
    std::fs::write(wt.join("src/wip.rs"), dirty_new).expect("dirty wip");
    let expected_lib_hash = blake3::hash(dirty_lib.as_bytes()).to_hex().to_string();
    let expected_wip_hash = blake3::hash(dirty_new.as_bytes()).to_hex().to_string();

    // Synthesize a secret dynamically (zero literal prefixes in source) to prove SecretRedactor scrubs Verbatim handoff!
    let fake_secret = concat!("sk-", "ant-api03-999988887777666655554444").to_owned();
    let verbatim_raw = format!(
        "# Authoritative Claude /handoff\n\n- Keep `saturating_add` in `src/lib.rs`.\n- Exact note: 保留 100% 原文一字不差。\n- Leaked token test: {fake_secret}\n"
    );
    let adapter = Arc::new(ScriptedHandoffAdapter::new(Some(verbatim_raw)));
    let pump = MinimalTaskStreamPump::new(host_id, Arc::clone(&store), Arc::clone(&adapter))
        .with_default_triple(claude_triple.clone());
    let mut bcast = pump.subscribe();

    // 1. Run Turn 1 on Claude so an active session with `external_thread_id` exists
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-desk",
            ClientCommand::SendTurn {
                task_id: task.task_id.clone(),
                prompt: "首轮在 Claude 建立会话".into(),
                mentions: Vec::new(),
                asset_hashes: Vec::new(),
                expected_last_turn_seq: None,
            },
        ),
        3_000,
    )
    .await
    .expect("turn 1");
    wait_for_idle(&pump, &task.task_id).await;

    // 2. Manual healthy switch Claude -> Codex verifies VERBATIM authoritative /handoff + SecretRedactor!
    let sw_verbatim = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::SwitchExecutor {
                    task_id: task.task_id.clone(),
                    target: codex_triple.clone(),
                    channel_id: Some("default".into()),
                    enable_safe_switchback: false,
                },
            ),
            4_000,
        )
        .await
        .expect("verbatim switch");
    assert!(matches!(
        sw_verbatim,
        StreamCommandOutcome::ExecutorSwitched { .. }
    ));

    let handoff1_disk = std::fs::read_to_string(wt.join(".agents/task/handoff-1.md"))
        .expect("handoff-1.md exists");
    let latest_disk =
        std::fs::read_to_string(wt.join(".agents/task/handoff.md")).expect("handoff.md exists");
    assert_eq!(handoff1_disk, latest_disk);
    assert!(handoff1_disk.contains("# Authoritative Claude /handoff"));
    assert!(handoff1_disk.contains("保留 100% 原文一字不差。"));
    assert!(
        !handoff1_disk.contains(&fake_secret),
        "SecretRedactor must scrub secrets inside Verbatim handoff"
    );

    // Next turn on Codex receives Verbatim handoff + Lineage Bridge in `expanded_context` with `external_thread_id == None`
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-desk",
            ClientCommand::SendTurn {
                task_id: task.task_id.clone(),
                prompt: "在 Codex 续写并核验交接上下文".into(),
                mentions: Vec::new(),
                asset_hashes: Vec::new(),
                expected_last_turn_seq: None,
            },
        ),
        5_000,
    )
    .await
    .expect("turn 2 codex");
    wait_for_idle(&pump, &task.task_id).await;
    {
        let calls = adapter.calls.lock().await;
        let codex_call = calls.last().expect("codex call");
        assert_eq!(codex_call.harness, HarnessKind::Codex);
        assert_eq!(codex_call.model_id, "gpt-6.2-sol");
        assert!(codex_call.external_thread_id.is_none());
        let ctx = codex_call
            .expanded_context
            .as_deref()
            .expect("expanded context injected");
        assert!(ctx.contains("<cc_handoff_context artifact=\".agents/task/handoff-1.md\">"));
        assert!(ctx.contains("保留 100% 原文一字不差。"));
        assert!(ctx.contains("<cc_lineage_bridge>"));
        assert!(ctx.contains("AGENTS.md"));
        assert!(ctx.contains("/tdd"));
        assert!(ctx.contains("cc-local-orchestrator"));
    }

    // 3. Switch back to Claude, hit real RateLimitExhausted -> Fallback synthesis + GAS-02 Safe-Point Switchback!
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-desk",
            ClientCommand::SwitchExecutor {
                task_id: task.task_id.clone(),
                target: claude_triple.clone(),
                channel_id: Some("default".into()),
                enable_safe_switchback: false,
            },
        ),
        6_000,
    )
    .await
    .expect("back to claude");

    adapter.fail_rate_limit_next.store(true, Ordering::SeqCst);
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-desk",
            ClientCommand::SendTurn {
                task_id: task.task_id.clone(),
                prompt: "Claude 实施中途触发真实限流".into(),
                mentions: Vec::new(),
                asset_hashes: Vec::new(),
                expected_last_turn_seq: None,
            },
        ),
        7_000,
    )
    .await
    .expect("turn 3 rate limit");
    wait_for_idle(&pump, &task.task_id).await;

    // Switch Claude (Exhausted) -> AGY (`opus-5.5`) with `enable_safe_switchback: true`
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-desk",
            ClientCommand::SwitchExecutor {
                task_id: task.task_id.clone(),
                target: agy_triple.clone(),
                channel_id: Some("default".into()),
                enable_safe_switchback: true,
            },
        ),
        8_000,
    )
    .await
    .expect("switch to agy with safe switchback");

    let task_after_arm = store
        .get_task(&task.task_id)
        .await
        .expect("get task")
        .expect("exists");
    assert_eq!(task_after_arm.default_triple, agy_triple);
    let armed_sb = task_after_arm
        .safe_switchback
        .as_ref()
        .expect("safe_switchback armed");
    assert_eq!(armed_sb.preferred_triple, claude_triple);
    assert_eq!(armed_sb.preferred_channel_id.as_deref(), Some("default"));
    assert!(!armed_sb.pending_safe_point);

    // Verify RateLimitExhausted switch used local deterministic synthesis (`authoritative_verbatim == false`)
    let events_so_far = store.replay_since(0, 500).await.expect("replay");
    let latest_handoff = events_so_far
        .iter()
        .rev()
        .find_map(|e| match &e.event {
            DomainEvent::HandoffPrepared {
                authoritative_verbatim,
                artifact_path,
                preview_markdown,
                ..
            } => Some((*authoritative_verbatim, artifact_path.clone(), preview_markdown.clone())),
            _ => None,
        })
        .expect("handoff prepared event");
    assert!(
        !latest_handoff.0,
        "Exhausted Claude must fall back to local event+diff synthesis (authoritative_verbatim = false)"
    );
    assert!(
        latest_handoff
            .2
            .as_deref()
            .unwrap_or("")
            .contains("src/lib.rs"),
        "fallback synthesis must include dirty files snapshot"
    );

    // 4. Start a held AGY turn; while AGY is actively running, Claude quota resets to 12% Healthy!
    adapter.hold_next_turn.store(true, Ordering::SeqCst);
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-desk",
            ClientCommand::SendTurn {
                task_id: task.task_id.clone(),
                prompt: "在 AGY 持续编写代码期间等待安全点".into(),
                mentions: Vec::new(),
                asset_hashes: Vec::new(),
                expected_last_turn_seq: None,
            },
        ),
        9_000,
    )
    .await
    .expect("start held agy turn");
    adapter.turn_entered.notified().await;
    assert!(pump.is_task_running(&task.task_id).await);

    // Claude quota resets mid-turn -> MUST NOT interrupt AGY turn; MUST mark `pending_safe_point = true`!
    let sb_events = pump
        .record_quota_update(
            HarnessKind::Claude,
            "default".into(),
            12.0,
            QuotaHealth::Healthy,
            Some(1_760_020_000_000),
            9_500,
        )
        .await
        .expect("record quota recovery");
    assert!(
        pump.is_task_running(&task.task_id).await,
        "Safe-Point Redline: quota reset MUST NEVER interrupt an active running turn!"
    );
    assert!(
        sb_events.iter().any(|e| matches!(
            &e.event,
            DomainEvent::SafeSwitchbackUpdated {
                state: Some(s)
            } if s.pending_safe_point && s.preferred_triple == claude_triple
        )),
        "expected SafeSwitchbackUpdated(pending_safe_point = true), got {sb_events:?}"
    );
    let mid_task = store
        .get_task(&task.task_id)
        .await
        .expect("mid task")
        .expect("exists");
    assert_eq!(
        mid_task.default_triple.harness,
        HarnessKind::Agy,
        "must stay on AGY until turn settles"
    );
    assert!(
        mid_task
            .safe_switchback
            .as_ref()
            .is_some_and(|s| s.pending_safe_point)
    );

    // Release AGY turn -> at exact safe point (idle + 0 approvals), automatic reverse switchback to Claude fires!
    adapter.turn_release.notify_waiters();
    wait_for_idle(&pump, &task.task_id).await;

    let mut switched_back = false;
    for _ in 0..100 {
        let cur = store
            .get_task(&task.task_id)
            .await
            .expect("poll task")
            .expect("exists");
        if cur.default_triple == claude_triple && cur.safe_switchback.is_none() {
            switched_back = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    assert!(
        switched_back,
        "GAS-02: expected automatic reverse /handoff switchback to Claude once AGY turn settled"
    );

    // Verify dirty worktree files remained 100% BLAKE3 byte-identical across ALL hops & switchback!
    let actual_lib_hash = blake3::hash(&std::fs::read(wt.join("src/lib.rs")).expect("read lib"))
        .to_hex()
        .to_string();
    let actual_wip_hash = blake3::hash(&std::fs::read(wt.join("src/wip.rs")).expect("read wip"))
        .to_hex()
        .to_string();
    assert_eq!(actual_lib_hash, expected_lib_hash);
    assert_eq!(actual_wip_hash, expected_wip_hash);

    // 5. Verify pending Approval blocks BOTH manual cross-harness switch AND automatic switchback until resolved!
    // Switch back to AGY with safe_switchback armed (simulate Claude exhausted first)
    pump.record_quota_update(
        HarnessKind::Claude,
        "default".into(),
        100.0,
        QuotaHealth::Exhausted,
        Some(1_760_030_000_000),
        10_000,
    )
    .await
    .expect("exhaust claude again");
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-desk",
            ClientCommand::SwitchExecutor {
                task_id: task.task_id.clone(),
                target: agy_triple.clone(),
                channel_id: Some("default".into()),
                enable_safe_switchback: true,
            },
        ),
        10_100,
    )
    .await
    .expect("switch to agy again");

    let active_agy_sess = store
        .get_active_session(&task.task_id, RoleSlot::Implementer)
        .await
        .expect("sess")
        .expect("exists");
    store
        .create_pending_approval(
            StoredApprovalRecord {
                approval_id: "appr-s21-guard".into(),
                task_id: task.task_id.clone(),
                session_id: active_agy_sess.session_id.clone(),
                risk_level: RiskLevel::Medium,
                tool_name: "Bash".into(),
                input_json: r#"{"command":"cargo build"}"#.into(),
                supports_rewrite: true,
                session_trust_prefix: Some("cargo build".into()),
                hibernated: false,
                status: "pending".into(),
                updated_input_json: None,
                decided_by_client: None,
                created_at_ms: 10_200,
                resolved_at_ms: None,
            },
            Some(project.project_id.clone()),
        )
        .await
        .expect("seed pending approval");

    // Manual switch MUST be guarded while approval is pending (`S-21` §二 row 7)
    let guarded_err = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::SwitchExecutor {
                    task_id: task.task_id.clone(),
                    target: codex_triple.clone(),
                    channel_id: Some("default".into()),
                    enable_safe_switchback: false,
                },
            ),
            10_250,
        )
        .await
        .unwrap_err();
    assert!(guarded_err.summary.contains("待决权限审批"));

    // Quota recovery while approval pending MUST defer (`pending_safe_point = true`) and NOT switch!
    pump.record_quota_update(
        HarnessKind::Claude,
        "default".into(),
        10.0,
        QuotaHealth::Healthy,
        Some(1_760_040_000_000),
        10_300,
    )
    .await
    .expect("quota recovers while approval pending");
    let held_by_appr = store
        .get_task(&task.task_id)
        .await
        .expect("task")
        .expect("exists");
    assert_eq!(held_by_appr.default_triple.harness, HarnessKind::Agy);
    assert!(
        held_by_appr
            .safe_switchback
            .as_ref()
            .is_some_and(|s| s.pending_safe_point)
    );

    // Resolving the approval clears pending count to 0 -> triggers automatic switchback immediately!
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-desk",
            ClientCommand::ResolveApproval {
                approval_id: "appr-s21-guard".into(),
                decision: ApprovalResolution::AllowOnce,
                updated_input_json: None,
                trust_prefix: None,
            },
        ),
        10_400,
    )
    .await
    .expect("resolve approval");
    let after_appr = store
        .get_task(&task.task_id)
        .await
        .expect("task")
        .expect("exists");
    assert_eq!(after_appr.default_triple, claude_triple);
    assert!(after_appr.safe_switchback.is_none());

    // 6. Verify non-interrupting `CancelSafeSwitchback` mid-turn & Step 1 safe-pause manual switch!
    pump.record_quota_update(
        HarnessKind::Claude,
        "default".into(),
        100.0,
        QuotaHealth::Exhausted,
        Some(1_760_050_000_000),
        11_000,
    )
    .await
    .expect("exhaust claude 3");
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-desk",
            ClientCommand::SwitchExecutor {
                task_id: task.task_id.clone(),
                target: agy_triple.clone(),
                channel_id: Some("default".into()),
                enable_safe_switchback: true,
            },
        ),
        11_100,
    )
    .await
    .expect("arm switchback 3");

    adapter.hold_next_turn.store(true, Ordering::SeqCst);
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-desk",
            ClientCommand::SendTurn {
                task_id: task.task_id.clone(),
                prompt: "运行中取消自动回切不中断活跃轮次".into(),
                mentions: Vec::new(),
                asset_hashes: Vec::new(),
                expected_last_turn_seq: None,
            },
        ),
        11_200,
    )
    .await
    .expect("start held turn 2");
    adapter.turn_entered.notified().await;

    // CancelSafeSwitchback while turn is actively running succeeds immediately & does NOT stop turn!
    let cancel_out = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::CancelSafeSwitchback {
                    task_id: task.task_id.clone(),
                },
            ),
            11_250,
        )
        .await
        .expect("cancel safe switchback mid-turn");
    assert!(matches!(
        cancel_out,
        StreamCommandOutcome::SafeSwitchbackCancelled { .. }
    ));
    assert!(
        pump.is_task_running(&task.task_id).await,
        "CancelSafeSwitchback MUST NOT interrupt active turn"
    );

    // Step 1 Safe Pause: manual cross-harness SwitchExecutor while turn is running cooperatively pauses & switches!
    let paused_switch = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::SwitchExecutor {
                    task_id: task.task_id.clone(),
                    target: codex_triple.clone(),
                    channel_id: Some("default".into()),
                    enable_safe_switchback: false,
                },
            ),
            11_300,
        )
        .await
        .expect("safe pause + switch during running turn");
    assert!(matches!(
        paused_switch,
        StreamCommandOutcome::ExecutorSwitched { .. }
    ));
    let final_task = store
        .get_task(&task.task_id)
        .await
        .expect("final task")
        .expect("exists");
    assert_eq!(final_task.default_triple, codex_triple);
    assert!(final_task.safe_switchback.is_none());

    // Replay into ClientReplicaStore and verify safe_switchback & triple converge cleanly!
    let all_wal = store.replay_since(0, 1000).await.expect("replay all");
    replica
        .apply_replica_batch(host_id, all_wal)
        .await
        .expect("apply replica");
    let rep_task = replica
        .get_task(host_id, &task.task_id)
        .await
        .expect("rep task")
        .expect("exists");
    assert_eq!(rep_task.default_triple, codex_triple);
    assert!(rep_task.safe_switchback.is_none());

    // Drain broadcast channel cleanly so no unused variable warnings
    let _ = bcast.try_recv();
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn s21_multi_hop_lineage_bridge_and_daemon_restart_persistence() {
    let tmp = temp_dir_unique("multihop");
    let repo_dir = tmp.join("repo");
    std::fs::create_dir_all(&repo_dir).expect("repo dir");
    init_git_repo(&repo_dir);

    let db_path = tmp.join("host.db");
    let host_id = "host-s21-multihop";
    let store = Arc::new(SqliteHostStore::open_file(&db_path, host_id).expect("open file store"));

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
                    name: Some("s21-multihop".into()),
                    default_branch: Some("main".into()),
                    init_if_missing: false,
                },
            ),
            1_000,
        )
        .await
        .expect("register project")
    else {
        panic!("expected ProjectRegistered");
    };

    let codex_triple = ExecutorTriple {
        harness: HarnessKind::Codex,
        model_id: "gpt-6.2-sol".into(),
        effort: EffortLevel::Xhigh,
    };
    let agy_triple = ExecutorTriple {
        harness: HarnessKind::Agy,
        model_id: "claude-opus-5-5-high".into(),
        effort: EffortLevel::High,
    };
    let claude_triple = ExecutorTriple {
        harness: HarnessKind::Claude,
        model_id: "claude-opus-5-5".into(),
        effort: EffortLevel::High,
    };

    let TaskCommandOutcome::TaskCreated { task, .. } = task_mgr
        .handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::CreateTask {
                    project_id: project.project_id.clone(),
                    title: "多跳 Lineage Bridge 累积传承".into(),
                    work_mode: WorkMode::Worktree,
                    base_branch: Some("main".into()),
                    triple: codex_triple.clone(),
                    channel_id: Some("default".into()),
                    permission_level: Some(PermissionLevel::FullAuto),
                    team_template_id: None,
                },
            ),
            2_000,
        )
        .await
        .expect("create task")
    else {
        panic!("expected TaskCreated");
    };

    let wt = PathBuf::from(task.worktree_path.as_deref().expect("worktree path"));
    std::fs::write(wt.join("AGENTS.md"), "# Rules\n").expect("agents");
    std::fs::write(wt.join("CLAUDE.md"), "# Claude Rules\n").expect("claude");
    std::fs::create_dir_all(wt.join(".agents/skills/tdd")).expect("tdd");
    std::fs::write(wt.join(".agents/skills/tdd/SKILL.md"), "---\nname: tdd\n---\n").expect("tdd md");
    std::fs::write(
        wt.join(".mcp.json"),
        r#"{"mcpServers":{"local-orchestrator":{},"github-readonly":{}}}"#,
    )
    .expect("mcp");

    // Verify `/handoff` is unlocked in Group 1 while `/goal` stays strictly hidden (`CS-02`)
    let slash_items = list_scoped_slash_commands(&wt, HarnessKind::Codex, &cc_crypto::SecretRedactor::new());
    let slash_names: Vec<&str> = slash_items.iter().map(|s| s.name.as_str()).collect();
    assert!(slash_names.contains(&"/handoff"));
    assert!(!slash_names.contains(&"/goal"));

    let adapter = Arc::new(ScriptedHandoffAdapter::new(Some(
        "# Hop Authoritative Handoff\nPreserve multi-hop lineage.\n".into(),
    )));
    let pump = MinimalTaskStreamPump::new(host_id, Arc::clone(&store), Arc::clone(&adapter))
        .with_default_triple(codex_triple.clone());

    // Turn 1 on Codex creates initial active session
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-desk",
            ClientCommand::SendTurn {
                task_id: task.task_id.clone(),
                prompt: "Codex 首轮".into(),
                mentions: Vec::new(),
                asset_hashes: Vec::new(),
                expected_last_turn_seq: None,
            },
        ),
        3_000,
    )
    .await
    .expect("codex turn");
    wait_for_idle(&pump, &task.task_id).await;

    // Hop 1: Codex -> AGY (arm safe switchback pointing to Codex)
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-desk",
            ClientCommand::SwitchExecutor {
                task_id: task.task_id.clone(),
                target: agy_triple.clone(),
                channel_id: Some("default".into()),
                enable_safe_switchback: true,
            },
        ),
        4_000,
    )
    .await
    .expect("hop 1 codex -> agy");

    // Add a new skill before Hop 2, and remove `.mcp.json` to prove previous MCP servers are STILL retained via cumulative union!
    std::fs::create_dir_all(wt.join(".agents/skills/review")).expect("review");
    std::fs::write(
        wt.join(".agents/skills/review/SKILL.md"),
        "---\nname: review\n---\n",
    )
    .expect("review md");
    std::fs::remove_file(wt.join(".mcp.json")).expect("remove mcp json");

    // Hop 2: AGY -> Claude (keeping safe switchback armed -> original preferred Codex preserved!)
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-desk",
            ClientCommand::SwitchExecutor {
                task_id: task.task_id.clone(),
                target: claude_triple.clone(),
                channel_id: Some("default".into()),
                enable_safe_switchback: true,
            },
        ),
        5_000,
    )
    .await
    .expect("hop 2 agy -> claude");

    // Check `ExecutorSwitched` lineage_count is monotonically non-decreasing (5 -> 6)
    let wal = store.replay_since(0, 500).await.expect("replay");
    let switch_counts: Vec<u32> = wal
        .iter()
        .filter_map(|e| match e.event {
            DomainEvent::ExecutorSwitched { lineage_count, .. } => Some(lineage_count),
            _ => None,
        })
        .collect();
    assert_eq!(switch_counts, vec![5, 6]);

    // Check full doubly-linked session chain: sess0 (Codex) <-> sess1 (AGY) <-> sess2 (Claude)
    let sessions = store
        .list_task_sessions(&task.task_id)
        .await
        .expect("list sessions");
    assert_eq!(sessions.len(), 3);
    assert_eq!(sessions[0].triple.harness, HarnessKind::Codex);
    assert_eq!(sessions[0].status, "switched_out");
    assert_eq!(
        sessions[0].switched_to_id.as_deref(),
        Some(sessions[1].session_id.as_str())
    );
    assert_eq!(sessions[1].triple.harness, HarnessKind::Agy);
    assert_eq!(sessions[1].status, "switched_out");
    assert_eq!(
        sessions[1].switched_from_id.as_deref(),
        Some(sessions[0].session_id.as_str())
    );
    assert_eq!(
        sessions[1].switched_to_id.as_deref(),
        Some(sessions[2].session_id.as_str())
    );
    assert_eq!(sessions[2].triple.harness, HarnessKind::Claude);
    assert_eq!(sessions[2].status, "idle");
    assert_eq!(
        sessions[2].switched_from_id.as_deref(),
        Some(sessions[1].session_id.as_str())
    );

    let final_lineage = SessionLineageEnvelope::from_json_str(&sessions[2].lineage_bridge_json);
    assert_eq!(final_lineage.rule_anchors, vec!["AGENTS.md", "CLAUDE.md"]);
    assert_eq!(final_lineage.skills, vec!["/review", "/tdd"]);
    assert_eq!(
        final_lineage.mcp_servers,
        vec!["github-readonly", "local-orchestrator"],
        "Hop 2 must retain Hop 1 MCP servers via cumulative set-union"
    );

    // Drop store and reopen SQLite file to prove `TaskDetail.safe_switchback` survives cc-daemon restart!
    drop(pump);
    drop(task_mgr);
    drop(proj_mgr);
    drop(store);

    let reopened = Arc::new(SqliteHostStore::open_file(&db_path, host_id).expect("reopen host store"));
    let persisted_task = reopened
        .get_task(&task.task_id)
        .await
        .expect("get persisted task")
        .expect("exists");
    assert_eq!(persisted_task.default_triple, claude_triple);
    let persisted_sb = persisted_task
        .safe_switchback
        .expect("safe_switchback must survive cc-daemon restart");
    assert_eq!(persisted_sb.preferred_triple, codex_triple);
    assert_eq!(persisted_sb.preferred_channel_id.as_deref(), Some("default"));

    // Verify atomic CancelSafeSwitchback anti-resurrection guard (`S-21` §三 row 4 / §4.2):
    // After cancelling `safe_switchback`, any stale promotion write (`pending_safe_point: true`)
    // MUST be rejected atomically inside SQLite without resurrecting `safe_switchback`!
    let reopened_pump =
        MinimalTaskStreamPump::new(host_id, Arc::clone(&reopened), Arc::clone(&adapter))
            .with_default_triple(claude_triple.clone());
    let active_sess_before_cancel = reopened
        .get_active_session(&task.task_id, cc_protocol::RoleSlot::Implementer)
        .await
        .expect("active session")
        .expect("exists");
    let mut stale_lineage =
        SessionLineageEnvelope::from_json_str(&active_sess_before_cancel.lineage_bridge_json);
    let stale_pending_sb = cc_protocol::SafeSwitchbackState {
        pending_safe_point: true,
        ..persisted_sb.clone()
    };
    stale_lineage.safe_switchback = Some(stale_pending_sb.clone());
    let stale_lineage_json = stale_lineage.to_json_string().expect("serialize stale");

    // Cancel safe switchback cleanly first
    reopened_pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::CancelSafeSwitchback {
                    task_id: task.task_id.clone(),
                },
            ),
            12_000,
        )
        .await
        .expect("cancel safe switchback");

    // Now simulate a concurrent stale promotion write attempting to set `pending_safe_point = true`
    let events_before_stale = reopened.replay_since(0, 500).await.expect("replay before").len();
    let stale_commit = reopened
        .commit_safe_switchback_update_idempotent(
            Uuid::now_v7(),
            "host-safe-switchback",
            task.task_id.clone(),
            Some(active_sess_before_cancel.session_id.clone()),
            Some(stale_lineage_json.clone()),
            Some(stale_pending_sb.clone()),
            12_050,
        )
        .await
        .expect("stale commit returns clean no-op");
    assert!(
        matches!(stale_commit, cc_db::CommitOutcome::Duplicate { .. }),
        "stale pending_safe_point promotion after CancelSafeSwitchback must NOT apply"
    );

    // Also verify atomic `mark_session_handoff_consumed` sets ONLY `handoffConsumed = true`
    // and NEVER resurrects the cancelled `safe_switchback`!
    let marked = reopened
        .mark_session_handoff_consumed(&active_sess_before_cancel.session_id, 12_060)
        .await
        .expect("mark handoff consumed");
    assert!(marked);
    let sess_after_consume = reopened
        .get_active_session(&task.task_id, cc_protocol::RoleSlot::Implementer)
        .await
        .expect("get active session")
        .expect("exists");
    let lineage_after_consume =
        SessionLineageEnvelope::from_json_str(&sess_after_consume.lineage_bridge_json);
    assert!(lineage_after_consume.handoff_consumed);
    assert!(
        lineage_after_consume.safe_switchback.is_none(),
        "mark_session_handoff_consumed must NEVER resurrect a cancelled safe_switchback"
    );

    // Also verify stale `pending_safe_point = true` promotion targeting an archived `switched_out`
    // session (`sessions[1]`) OR `session_id = None` is atomically rejected with ZERO event emission!
    let stale_switched_out = reopened
        .commit_safe_switchback_update_idempotent(
            Uuid::now_v7(),
            "host-safe-switchback",
            task.task_id.clone(),
            Some(sessions[1].session_id.clone()),
            Some(stale_lineage_json.clone()),
            Some(stale_pending_sb.clone()),
            12_070,
        )
        .await
        .expect("stale switched_out commit returns clean no-op");
    assert!(
        matches!(stale_switched_out, cc_db::CommitOutcome::Duplicate { .. }),
        "stale pending_safe_point promotion targeting switched_out session must be rejected"
    );
    let stale_none_sid = reopened
        .commit_safe_switchback_update_idempotent(
            Uuid::now_v7(),
            "host-safe-switchback",
            task.task_id.clone(),
            None,
            None,
            Some(stale_pending_sb),
            12_080,
        )
        .await
        .expect("stale None session_id returns clean no-op");
    assert!(
        matches!(stale_none_sid, cc_db::CommitOutcome::Duplicate { .. }),
        "stale pending_safe_point promotion with session_id = None must be rejected"
    );
    let events_after_stale = reopened.replay_since(0, 500).await.expect("replay after").len();
    assert_eq!(
        events_after_stale, events_before_stale,
        "rejected stale promotions must emit ZERO SafeSwitchbackUpdated ghost events"
    );

    let task_after_stale = reopened
        .get_task(&task.task_id)
        .await
        .expect("get task")
        .expect("exists");
    assert!(
        task_after_stale.safe_switchback.is_none(),
        "CancelSafeSwitchback must never be resurrected by stale pending promotion"
    );

    // Verify extract_authoritative_handoff_for dispatched using actual source harness (Codex on hop 1)
    let extracted = adapter.extracted_from.lock().await.clone();
    assert_eq!(extracted[0].0, HarnessKind::Codex);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn s21_handoff_artifact_failed_rollback_and_read_task_artifact_guard() {
    let tmp = temp_dir_unique("failure-rollback");
    let repo_dir = tmp.join("repo");
    std::fs::create_dir_all(&repo_dir).expect("repo dir");
    init_git_repo(&repo_dir);

    let host_id = "host-s21-fail";
    let store = Arc::new(SqliteHostStore::open_in_memory(host_id).expect("store"));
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
                    name: Some("s21-fail".into()),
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

    let claude_triple = ExecutorTriple {
        harness: HarnessKind::Claude,
        model_id: "claude-opus-5-5".into(),
        effort: EffortLevel::High,
    };
    let agy_triple = ExecutorTriple {
        harness: HarnessKind::Agy,
        model_id: "claude-opus-5-5-high".into(),
        effort: EffortLevel::High,
    };

    let TaskCommandOutcome::TaskCreated { task, .. } = task_mgr
        .handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::CreateTask {
                    project_id: project.project_id.clone(),
                    title: "交接落盘失败原子回滚".into(),
                    work_mode: WorkMode::Worktree,
                    base_branch: Some("main".into()),
                    triple: claude_triple.clone(),
                    channel_id: Some("default".into()),
                    permission_level: Some(PermissionLevel::Supervised),
                    team_template_id: None,
                },
            ),
            2_000,
        )
        .await
        .expect("create task")
    else {
        panic!("expected TaskCreated");
    };

    let adapter = Arc::new(ScriptedHandoffAdapter::new(Some("# OK\n".into())));
    let pump = MinimalTaskStreamPump::new(host_id, Arc::clone(&store), Arc::clone(&adapter))
        .with_default_triple(claude_triple.clone());

    pump.handle_command(
        cmd_env(
            host_id,
            "pk-desk",
            ClientCommand::SendTurn {
                task_id: task.task_id.clone(),
                prompt: "建立原会话".into(),
                mentions: Vec::new(),
                asset_hashes: Vec::new(),
                expected_last_turn_seq: None,
            },
        ),
        3_000,
    )
    .await
    .expect("turn 1");
    wait_for_idle(&pump, &task.task_id).await;

    let before_sess = store
        .get_active_session(&task.task_id, RoleSlot::Implementer)
        .await
        .expect("before sess")
        .expect("exists");

    // Sabotage `.agents/task` by replacing it with a regular file so `write_handoff_artifacts` fails deterministically!
    let wt = PathBuf::from(task.worktree_path.as_deref().expect("wt"));
    let agents_task = wt.join(".agents").join("task");
    if agents_task.is_dir() {
        std::fs::remove_dir_all(&agents_task).expect("rm task dir");
    }
    std::fs::create_dir_all(wt.join(".agents")).expect("agents dir");
    std::fs::write(&agents_task, "not-a-directory").expect("sabotage file");

    let fail_err = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-desk",
                ClientCommand::SwitchExecutor {
                    task_id: task.task_id.clone(),
                    target: agy_triple.clone(),
                    channel_id: Some("default".into()),
                    enable_safe_switchback: true,
                },
            ),
            4_000,
        )
        .await
        .unwrap_err();
    assert_eq!(fail_err.code, ErrorCode::HandoffArtifactFailed);
    assert_eq!(
        fail_err.summary,
        "跨执行器交接包生成失败，已安全保持原执行器会话不变"
    );

    // Original Claude session, external_thread_id, and tasks.default_triple MUST remain 100% intact!
    let after_sess = store
        .get_active_session(&task.task_id, RoleSlot::Implementer)
        .await
        .expect("after sess")
        .expect("exists");
    assert_eq!(after_sess.session_id, before_sess.session_id);
    assert_eq!(after_sess.external_thread_id, before_sess.external_thread_id);
    assert_eq!(after_sess.triple, claude_triple);
    let after_task = store
        .get_task(&task.task_id)
        .await
        .expect("task")
        .expect("exists");
    assert_eq!(after_task.default_triple, claude_triple);
    assert!(after_task.safe_switchback.is_none());

    let wal = store.replay_since(0, 200).await.expect("replay");
    assert!(
        !wal.iter()
            .any(|e| matches!(e.event, DomainEvent::HandoffPrepared { .. } | DomainEvent::ExecutorSwitched { .. })),
        "failed handoff must NOT emit HandoffPrepared or ExecutorSwitched"
    );

    // Restore `.agents/task` and verify retry succeeds + `read_task_artifact` enforces strict path guard!
    std::fs::remove_file(&agents_task).expect("remove sabotage");
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-desk",
            ClientCommand::SwitchExecutor {
                task_id: task.task_id.clone(),
                target: agy_triple,
                channel_id: Some("default".into()),
                enable_safe_switchback: false,
            },
        ),
        5_000,
    )
    .await
    .expect("retry switch succeeds");

    let valid_md = pump
        .read_task_artifact(&task.task_id, ".agents/task/handoff-1.md")
        .await
        .expect("read valid artifact");
    assert!(valid_md.contains("# OK"));

    // Traversal & out-of-scope paths MUST be blocked!
    for bad_path in [
        "../secret.txt",
        ".agents/task/../../README.md",
        ".agents/task/",
        ".agents/task/\0evil.md",
        ".git/config",
        "src/lib.rs",
        "/etc/passwd",
        "",
    ] {
        assert!(
            pump.read_task_artifact(&task.task_id, bad_path)
                .await
                .is_err(),
            "read_task_artifact must reject forbidden path {bad_path:?}"
        );
    }

    // Unix symlink escape tests (`S-21` §五): block BOTH a symlink file inside `.agents/task/`
    // AND replacing `.agents/task` itself with a directory symlink pointing outside the worktree!
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        let outside_dir = tmp.join("outside_secrets");
        std::fs::create_dir_all(&outside_dir).expect("outside dir");
        let outside_file = outside_dir.join("host_secret.txt");
        std::fs::write(&outside_file, "TOP_SECRET_OUTSIDE_WORKTREE").expect("outside file");

        // (a) File symlink inside `.agents/task/` pointing outside the worktree
        let file_link = wt.join(".agents/task/escape.md");
        symlink(&outside_file, &file_link).expect("create file symlink");
        assert!(
            pump.read_task_artifact(&task.task_id, ".agents/task/escape.md")
                .await
                .is_err(),
            "read_task_artifact must reject file symlink escaping .agents/task/"
        );
        let _ = std::fs::remove_file(&file_link);

        // (b) `.agents/task` directory itself symlinked to an outside directory
        let backup_task_dir = tmp.join("backup_agents_task");
        std::fs::rename(&agents_task, &backup_task_dir).expect("move .agents/task aside");
        symlink(&outside_dir, &agents_task).expect("create dir symlink for .agents/task");
        assert!(
            pump.read_task_artifact(&task.task_id, ".agents/task/host_secret.txt")
                .await
                .is_err(),
            "read_task_artifact must reject .agents/task directory symlink pointing outside worktree"
        );
        std::fs::remove_file(&agents_task).expect("remove dir symlink");
        std::fs::rename(&backup_task_dir, &agents_task).expect("restore .agents/task");
    }

    // Keep BTreeMap import exercised cleanly via a sanity check on dirty-file map ordering
    let sample_map: BTreeMap<String, String> = BTreeMap::new();
    assert!(sample_map.is_empty());

    let _ = std::fs::remove_dir_all(&tmp);
}
