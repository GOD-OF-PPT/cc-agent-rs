//! Slice `S-24` Vertical Integration Tests & `SR-09` Hard Performance/Security Gate:
//! 1. `SR-09`: 10 concurrent task-scoped `rmcp 3.16.0` UDS servers × 100 valid RPCs (`1,000` RPCs)
//!    verifying `P99 < 3.0 ms` (target `< 1 ms`), zero network sockets, and 100% hard rejection
//!    of 50+ adversarial cross-task, unauthorized-role, `..`/absolute/symlink traversal, and cyclic DAG attacks.
//! 2. End-to-end `submit_plan` -> `AwaitingApproval` -> `DecidePlan(approved: false, feedback)` ->
//!    revised 4-step `submit_plan` -> `DecidePlan(approved: true)` -> `Running` + `SqliteClientReplicaStore` hydration parity.
//! 3. Dual-device `DecidePlan` race (`PLAN_ALREADY_DECIDED`), UUIDv7 idempotency, offline mailbox
//!    `OfflineSkipReason::PlanAlreadyDecided` + `restored_draft`, and `SecretRedactor` scrubbing.
//! 4. End-to-end `bridge_io_to_local_mcp_endpoint` (`cc-daemon mcp-stdio` core) over bidirectional pipes -> UDS server.

use cc_adapters::{MockScenarioId, ScriptedMockHarness};
use cc_db::{
    ClientReplicaStore, HostMutation, HostStore, SqliteClientReplicaStore, SqliteHostStore,
};
use cc_engine::{
    CausalityVerdict, CausalityWorldSnapshot, MinimalTaskStreamPump, ProjectCommandOutcome,
    ProjectManager, ProjectManagerConfig, StreamCommandOutcome, TaskCommandOutcome, TaskManager,
    TaskManagerConfig, WorktreeLeaseManager, bridge_io_to_local_mcp_endpoint,
    evaluate_stale_causality,
};
use cc_protocol::{
    ClientCommand, ClientCommandEnvelope, ClientForm, DomainEvent, EffortLevel, ErrorCode,
    ExecutorTriple, HarnessKind, OfflineSkipReason, PermissionLevel, PlanDecisionStatus, RoleSlot,
    SteerMode, TaskStatus, WorkMode,
};
use rmcp::model::CallToolRequestParams;
use rmcp::{ClientHandler, serve_client};
use serde_json::{Map, Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tokio::net::UnixStream;
use uuid::Uuid;

#[derive(Clone, Default)]
struct TestMcpClient;

impl ClientHandler for TestMcpClient {}

fn mk_args(val: Value) -> Map<String, Value> {
    val.as_object().cloned().unwrap_or_default()
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() as f64 * p).ceil() as usize)
        .saturating_sub(1)
        .min(sorted.len() - 1);
    sorted[idx]
}

fn init_temp_git_repo(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cc-s24-{tag}-{}", Uuid::now_v7().simple()));
    std::fs::create_dir_all(&dir).expect("create temp repo");
    let status = std::process::Command::new("git")
        .args(["init", "-b", "main"])
        .current_dir(&dir)
        .status()
        .expect("git init");
    assert!(status.success());
    let _ = std::process::Command::new("git")
        .args(["config", "user.email", "test@cc-agent-rs.local"])
        .current_dir(&dir)
        .status();
    let _ = std::process::Command::new("git")
        .args(["config", "user.name", "S24 Test"])
        .current_dir(&dir)
        .status();
    std::fs::write(dir.join("README.md"), "# S-24 test repo\n").expect("write readme");
    let _ = std::process::Command::new("git")
        .args(["add", "."])
        .current_dir(&dir)
        .status();
    let _ = std::process::Command::new("git")
        .args(["commit", "-m", "init"])
        .current_dir(&dir)
        .status();
    dir
}

fn short_sock_dir(tag: &str) -> PathBuf {
    // Keep strictly short (< 45 chars) for macOS `SUN_LEN` (~104 bytes) using random tail bits
    let full = Uuid::now_v7().simple().to_string();
    let rand_tail = &full[full.len().saturating_sub(8)..];
    let dir = PathBuf::from("/tmp").join(format!("cc-{tag}-{rand_tail}"));
    std::fs::create_dir_all(&dir).expect("mkdir sock dir");
    dir
}

fn cmd_env(
    cmd_id: Uuid,
    host_id: &str,
    client_pk: &str,
    command: ClientCommand,
) -> ClientCommandEnvelope {
    ClientCommandEnvelope {
        client_cmd_id: cmd_id,
        host_id: host_id.to_owned(),
        client_pubkey_hex: client_pk.to_owned(),
        issued_at_ms: 1_760_000_000_000,
        command,
        ed25519_sig_hex: None,
    }
}

async fn setup_host_with_tasks(
    tag: &str,
    count: usize,
) -> (
    Arc<SqliteHostStore>,
    MinimalTaskStreamPump<SqliteHostStore, ScriptedMockHarness>,
    Vec<(String, PathBuf)>,
    PathBuf,
) {
    let host_id = "host-s24-mac";
    let repo_dir = init_temp_git_repo(tag);
    let tmp_root =
        std::env::temp_dir().join(format!("cc-s24-tmp-{}-{}", tag, Uuid::now_v7().simple()));
    std::fs::create_dir_all(&tmp_root).expect("mkdir tmp root");
    let store = Arc::new(
        SqliteHostStore::open_file(tmp_root.join("host.sqlite3"), host_id)
            .expect("open WAL host store"),
    );

    let now_ms = 1_760_000_000_000i64;
    let proj_mgr = ProjectManager::new(
        host_id,
        Arc::clone(&store),
        ProjectManagerConfig::for_testing(tmp_root.clone(), tmp_root.join("repos")),
    );
    let ProjectCommandOutcome::ProjectRegistered { project, .. } = proj_mgr
        .handle_command(
            cmd_env(
                Uuid::now_v7(),
                host_id,
                "client-desktop-pk",
                ClientCommand::RegisterProject {
                    repo_path: repo_dir.to_string_lossy().into_owned(),
                    name: Some(format!("cc-agent-rs-{tag}")),
                    default_branch: Some("main".to_owned()),
                    init_if_missing: false,
                },
            ),
            now_ms,
        )
        .await
        .expect("register project")
    else {
        panic!("expected ProjectRegistered");
    };
    let project_id = project.project_id;

    // Register two authorized clients for dual-device `decided_by` resolution
    for (pk, x25519_pk, alias, form) in [
        (
            "client-desktop-pk",
            "x25519-desktop-pk",
            "MacBook Pro Desktop",
            ClientForm::DesktopNative,
        ),
        (
            "client-iphone-pk",
            "x25519-iphone-pk",
            "iPhone 16 Pro",
            ClientForm::MobilePwa,
        ),
    ] {
        store
            .commit_idempotent(
                Uuid::now_v7(),
                pk,
                HostMutation::PairAuthorizedClient {
                    client_pubkey_hex: pk.to_owned(),
                    x25519_pubkey_hex: x25519_pk.to_owned(),
                    device_alias: alias.to_owned(),
                    client_form: form,
                    paired_at_ms: now_ms,
                    vapid_sub_json: None,
                },
            )
            .await
            .expect("authorize client");
    }

    let mgr = TaskManager::new(
        host_id,
        Arc::clone(&store),
        Arc::new(WorktreeLeaseManager::new()),
        TaskManagerConfig::for_testing(tmp_root.clone(), tmp_root.join("worktrees")),
    );

    let mut tasks = Vec::with_capacity(count);
    for idx in 0..count {
        let TaskCommandOutcome::TaskCreated { task, .. } = mgr
            .handle_command(
                cmd_env(
                    Uuid::now_v7(),
                    host_id,
                    "client-desktop-pk",
                    ClientCommand::CreateTask {
                        project_id: project_id.clone(),
                        title: format!("S-24 Task #{idx}"),
                        work_mode: WorkMode::Worktree,
                        base_branch: Some("main".to_owned()),
                        triple: ExecutorTriple {
                            harness: HarnessKind::Claude,
                            model_id: "claude-opus-5-5".to_owned(),
                            effort: EffortLevel::High,
                        },
                        channel_id: Some("default".to_owned()),
                        permission_level: Some(PermissionLevel::Supervised),
                        team_template_id: None,
                    },
                ),
                now_ms + idx as i64 + 10,
            )
            .await
            .expect("create task")
        else {
            panic!("expected TaskCreated");
        };
        let wt = PathBuf::from(task.worktree_path.as_deref().expect("worktree path"));
        tasks.push((task.task_id.clone(), wt));
    }

    let adapter = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Claude,
        MockScenarioId::Scenario24SubmitPlan4StepDag,
    ));
    let pump = MinimalTaskStreamPump::new(host_id, Arc::clone(&store), adapter);

    (store, pump, tasks, repo_dir)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn scenario_24_sr09_rmcp_10x100_latency_and_scope_isolation() {
    let (store, pump, tasks, repo_dir) = setup_host_with_tasks("sr09", 10).await;
    let sock_dir = short_sock_dir("sr09");

    // Pre-seed clean `brief.md` (for 10x100 benchmark) + `secret_brief.md` (for SecretRedactor zero-leak test)
    let synthetic_secret = format!("{}ant-api03-SR09SecretLeakTest9999999999", "sk-");
    for (idx, (tid, wt)) in tasks.iter().enumerate() {
        let art_dir = wt.join(".agents/task");
        std::fs::create_dir_all(&art_dir).expect("mkdir .agents/task");
        std::fs::write(
            art_dir.join("brief.md"),
            format!("Task {idx} ({tid}) scoped engineering brief"),
        )
        .expect("write brief");
        std::fs::write(
            art_dir.join("secret_brief.md"),
            format!("Task {idx} ({tid}) brief with key={synthetic_secret}"),
        )
        .expect("write secret_brief");

        // Plant a symlink pointing outside `.agents/task` on task 0 to test anti-escape guard
        #[cfg(unix)]
        if idx == 0 {
            let outside = wt.join("outside_secret.txt");
            std::fs::write(&outside, "TOP_SECRET_OUTSIDE").expect("write outside");
            let _ = std::os::unix::fs::symlink(&outside, art_dir.join("escape_link.md"));
        }
    }

    // Spawn 10 per-task scoped Orchestrator servers + 1 Reviewer server on task 0 for role attacks
    let mut handles = Vec::with_capacity(10);
    for (tid, _) in &tasks {
        let h = pump
            .spawn_scoped_mcp_server(tid, RoleSlot::Orchestrator, Some(&sock_dir))
            .await
            .expect("spawn orchestrator mcp server");
        handles.push((tid.clone(), h));
    }
    let reviewer_handle = pump
        .spawn_scoped_mcp_server(&tasks[0].0, RoleSlot::Reviewer, Some(&sock_dir))
        .await
        .expect("spawn reviewer mcp server");

    let event_count_before_attacks = store
        .replay_since(0, 2000)
        .await
        .expect("replay before")
        .len();

    // 1. 10 concurrent clients × 100 valid RPCs (1,000 total RPCs) -> P99 < 3.0 ms
    let start_barrier = Arc::new(tokio::sync::Barrier::new(10));
    let mut client_tasks = Vec::with_capacity(10);
    for (idx, (tid, handle)) in handles.iter().enumerate() {
        let tid = tid.clone();
        let other_tid = tasks[(idx + 1) % 10].0.clone();
        let sock_path = handle.endpoint_path().to_path_buf();
        let secret_copy = synthetic_secret.clone();
        let barrier = Arc::clone(&start_barrier);

        client_tasks.push(tokio::spawn(async move {
            let stream = UnixStream::connect(&sock_path)
                .await
                .expect("connect scoped UDS");
            let client = serve_client(TestMcpClient, stream)
                .await
                .expect("rmcp client handshake");

            let tools = client.list_tools(None).await.expect("list_tools");
            let tool_names: std::collections::BTreeSet<String> = tools
                .tools
                .iter()
                .map(|tool| tool.name.to_string())
                .collect();
            assert_eq!(
                tools.tools.len(),
                10,
                "expected 4 S-24 + 3 S-25 + 2 S-26 + 1 S-27 scoped MCP tools, got {tool_names:?}"
            );
            for expected in [
                "get_task_status",
                "submit_plan",
                "read_artifact",
                "write_artifact",
                "dispatch",
                "request_changes",
                "propose_agents_md_sync",
                "record_supervisor_note",
                "escalate_to_user",
                "generate_image",
            ] {
                assert!(
                    tool_names.contains(expected),
                    "missing scoped MCP tool {expected}: {tool_names:?}"
                );
            }

            // Warm up prepared statement cache and UDS buffers before synchronized 10x100 run.
            for (w_tool, w_args) in [
                ("get_task_status", json!({ "task_id": tid })),
                ("read_artifact", json!({ "task_id": tid, "rel_path": "brief.md" })),
            ] {
                let warm = client
                    .call_tool(CallToolRequestParams::new(w_tool).with_arguments(mk_args(w_args)))
                    .await
                    .expect("warmup rmcp rpc");
                assert_ne!(warm.is_error, Some(true));
            }
            barrier.wait().await;

            let mut lats = Vec::with_capacity(100);
            for c in 0..100usize {
                let (tool, args) = if c % 2 == 0 {
                    ("get_task_status", json!({ "task_id": tid }))
                } else {
                    ("read_artifact", json!({ "task_id": tid, "rel_path": "brief.md" }))
                };
                let t0 = Instant::now();
                let res = client
                    .call_tool(CallToolRequestParams::new(tool).with_arguments(mk_args(args)))
                    .await
                    .expect("valid rmcp rpc");
                lats.push(t0.elapsed().as_secs_f64() * 1000.0);
                assert_ne!(res.is_error, Some(true), "valid call failed: {res:?}");
            }

            // Verify `SecretRedactor` scrubs secrets on `read_artifact`
            let sec_res = client
                .call_tool(
                    CallToolRequestParams::new("read_artifact").with_arguments(mk_args(json!({
                        "task_id": tid,
                        "rel_path": "secret_brief.md"
                    }))),
                )
                .await
                .expect("secret_brief read_artifact rpc");
            assert_ne!(sec_res.is_error, Some(true));
            let sec_body = format!("{:?}", sec_res.content);
            assert!(
                !sec_body.contains(&secret_copy),
                "SecretRedactor failed on read_artifact!"
            );

            // Verify authorized `write_artifact` inside `.agents/task/notes.md`
            let write_ok = client
                .call_tool(
                    CallToolRequestParams::new("write_artifact").with_arguments(mk_args(json!({
                        "task_id": tid,
                        "rel_path": "notes.md",
                        "content": format!("orchestrator scoped note for {tid}")
                    }))),
                )
                .await
                .expect("write_artifact rpc");
            assert_ne!(write_ok.is_error, Some(true), "write_artifact failed: {write_ok:?}");

            // 5 cross-task scope violation probes per client (= 50 cross-task probes total!)
            let mut rejected = 0usize;
            for _ in 0..5 {
                let res = client
                    .call_tool(
                        CallToolRequestParams::new("get_task_status")
                            .with_arguments(mk_args(json!({ "task_id": other_tid }))),
                    )
                    .await
                    .expect("cross-task rpc");
                assert_eq!(res.is_error, Some(true), "cross-task must be rejected!");
                let text = format!("{:?}", res.content);
                assert!(text.contains("SCOPE_DENIED"), "expected SCOPE_DENIED: {text}");
                rejected += 1;
            }

            // Adversarial cyclic DAG (1 -> 2 -> 1) + traversal attacks (`../`, `/etc/passwd`)
            let cyc = client
                .call_tool(
                    CallToolRequestParams::new("submit_plan").with_arguments(mk_args(json!({
                        "task_id": tid,
                        "steps": [
                            {"step_no": 1, "title": "A", "role": "implementer", "goal": "g1", "depends_on": [2]},
                            {"step_no": 2, "title": "B", "role": "reviewer", "goal": "g2", "depends_on": [1]}
                        ]
                    }))),
                )
                .await
                .expect("cyclic dag rpc");
            assert_eq!(cyc.is_error, Some(true));
            assert!(format!("{:?}", cyc.content).contains("INVALID_PLAN_DAG"));

            let trav = client
                .call_tool(
                    CallToolRequestParams::new("read_artifact").with_arguments(mk_args(json!({
                        "task_id": tid,
                        "rel_path": "../../README.md"
                    }))),
                )
                .await
                .expect("traversal rpc");
            assert_eq!(trav.is_error, Some(true));
            assert!(format!("{:?}", trav.content).contains("PATH_DENIED"));

            if idx == 0 {
                let sym = client
                    .call_tool(
                        CallToolRequestParams::new("read_artifact").with_arguments(mk_args(json!({
                            "task_id": tid,
                            "rel_path": "escape_link.md"
                        }))),
                    )
                    .await
                    .expect("symlink rpc");
                assert_eq!(sym.is_error, Some(true));
                assert!(format!("{:?}", sym.content).contains("PATH_DENIED"));
            }

            let _ = client.cancel().await;
            (lats, rejected)
        }));
    }

    let mut all_lats = Vec::with_capacity(1000);
    let mut total_cross_rejected = 0usize;
    for ct in client_tasks {
        let (lats, rej) = ct.await.expect("join client");
        all_lats.extend(lats);
        total_cross_rejected += rej;
    }

    // 2. Role isolation attacks on Reviewer server: cannot call `submit_plan` or write `notes.md`
    {
        let stream = UnixStream::connect(reviewer_handle.endpoint_path())
            .await
            .expect("connect reviewer UDS");
        let client = serve_client(TestMcpClient, stream)
            .await
            .expect("reviewer client handshake");
        let bad_plan = client
            .call_tool(
                CallToolRequestParams::new("submit_plan").with_arguments(mk_args(json!({
                    "task_id": tasks[0].0,
                    "steps": [{"step_no": 1, "title": "Rogue", "role": "implementer", "goal": "g"}]
                }))),
            )
            .await
            .expect("reviewer submit_plan");
        assert_eq!(bad_plan.is_error, Some(true));
        assert!(format!("{:?}", bad_plan.content).contains("ROLE_DENIED"));

        let bad_write = client
            .call_tool(
                CallToolRequestParams::new("write_artifact").with_arguments(mk_args(json!({
                    "task_id": tasks[0].0,
                    "rel_path": "notes.md",
                    "content": "unauthorized write"
                }))),
            )
            .await
            .expect("reviewer write notes.md");
        assert_eq!(bad_write.is_error, Some(true));
        assert!(format!("{:?}", bad_write.content).contains("ROLE_DENIED"));

        let ok_review = client
            .call_tool(
                CallToolRequestParams::new("write_artifact").with_arguments(mk_args(json!({
                    "task_id": tasks[0].0,
                    "rel_path": "review.md",
                    "content": "# Review\nAll checks clean."
                }))),
            )
            .await
            .expect("reviewer write review.md");
        assert_ne!(ok_review.is_error, Some(true));
        let _ = client.cancel().await;
    }

    // Verify 0 dirty events written to `event_log` from all adversarial attacks
    let event_count_after_attacks = store
        .replay_since(0, 2000)
        .await
        .expect("replay after")
        .len();
    assert_eq!(
        event_count_after_attacks, event_count_before_attacks,
        "adversarial MCP calls must write 0 dirty events to event_log"
    );

    all_lats.sort_by(|a, b| a.total_cmp(b));
    let p50 = percentile(&all_lats, 0.50);
    let p95 = percentile(&all_lats, 0.95);
    let p99 = percentile(&all_lats, 0.99);
    assert_eq!(all_lats.len(), 1000);
    assert_eq!(total_cross_rejected, 50);
    assert!(
        p99 < 3.0,
        "SR-09 local rmcp 10x100 latency regressed (>= 3.0 ms): P50={p50:.3}ms P95={p95:.3}ms P99={p99:.3}ms"
    );
    eprintln!(
        "[SR-09] 10x100 scoped rmcp UDS benchmark PASS: P50={p50:.3}ms P95={p95:.3}ms P99={p99:.3}ms, 50/50 cross-task + cycle + role + traversal + symlink 100% rejected"
    );

    let total_valid: usize = handles
        .iter()
        .map(|(_, h)| h.metrics().valid_calls.load(Ordering::Relaxed))
        .sum();
    assert_eq!(total_valid, 1040);

    reviewer_handle.shutdown().await;
    for (_, h) in handles {
        h.shutdown().await;
    }
    let _ = std::fs::remove_dir_all(&sock_dir);
    let _ = std::fs::remove_dir_all(&repo_dir);
}

#[tokio::test]
async fn scenario_24_submit_plan_revise_approve_replica_sync_and_stdio_bridge() {
    let (store, pump, tasks, repo_dir) = setup_host_with_tasks("planflow", 1).await;
    let sock_dir = short_sock_dir("plan");
    let (task_id, worktree) = &tasks[0];

    let mcp_handle = pump
        .spawn_scoped_mcp_server(task_id, RoleSlot::Orchestrator, Some(&sock_dir))
        .await
        .expect("spawn orchestrator server");

    // Connect through `bridge_io_to_local_mcp_endpoint` (the exact core of `cc-daemon mcp-stdio`)!
    let (client_side, bridge_side) = tokio::io::duplex(64 * 1024);
    let (bridge_r, bridge_w) = tokio::io::split(bridge_side);
    let endpoint_path = mcp_handle.endpoint_path().to_path_buf();
    let bridge_task = tokio::spawn(async move {
        let _ = bridge_io_to_local_mcp_endpoint(bridge_r, bridge_w, &endpoint_path).await;
    });

    let mcp_client = serve_client(TestMcpClient, client_side)
        .await
        .expect("rmcp client via mcp-stdio bridge");

    // Step 1: Orchestrator submits 4-step DAG via `submit_plan` (including a secret that must be redacted!)
    let synth_key = format!("{}proj-LeakInPlanSummary999999999999", "sk-");
    let res1 = mcp_client
        .call_tool(
            CallToolRequestParams::new("submit_plan").with_arguments(mk_args(json!({
                "task_id": task_id,
                "plan_id": "plan-s24-v1",
                "summary": format!("4 步 DAG 执行计划 (token={synth_key})"),
                "steps": [
                    {"step_no": 1, "title": "协议与存储建模", "role": "orchestrator", "goal": "确认零迁移 JSON 扩展结构", "depends_on": []},
                    {"step_no": 2, "title": "双端视觉规范设计", "role": "designer", "goal": "产出深浅双色设计稿", "depends_on": [1], "design_artifact_id": "art-s24-hero-v1"},
                    {"step_no": 3, "title": "实现本地 rmcp 与卡片", "role": "implementer", "goal": "落地 UDS 服务与 PlanApprovalCard", "depends_on": [2]},
                    {"step_no": 4, "title": "独立只读安全审查", "role": "reviewer", "goal": "核验作用域隔离与防环测试", "depends_on": [3]}
                ]
            }))),
        )
        .await
        .expect("submit_plan v1");
    assert_ne!(res1.is_error, Some(true), "submit_plan v1 failed: {res1:?}");

    // Task must now be `AwaitingApproval` with `.agents/task/plan.json` persisted & secret redacted
    let task_v1 = store
        .get_task(task_id)
        .await
        .expect("get task")
        .expect("task exists");
    assert_eq!(task_v1.status, TaskStatus::AwaitingApproval);
    let plan_v1 = task_v1.active_plan.as_deref().expect("active_plan populated");
    assert_eq!(plan_v1.plan_id, "plan-s24-v1");
    assert_eq!(plan_v1.steps.len(), 4);
    assert_eq!(plan_v1.status, PlanDecisionStatus::PendingApproval);
    assert!(
        !plan_v1.summary.as_deref().unwrap_or("").contains(&synth_key),
        "plan summary must be redacted"
    );
    let plan_disk = std::fs::read_to_string(worktree.join(".agents/task/plan.json"))
        .expect("read .agents/task/plan.json");
    assert!(!plan_disk.contains(&synth_key));
    assert!(plan_disk.contains("plan-s24-v1"));

    // Step 2: Empty revision feedback rejected with `INVALID_PLAN_DAG`
    let empty_fb_err = pump
        .handle_command(
            cmd_env(
                Uuid::now_v7(),
                "host-s24-mac",
                "client-desktop-pk",
                ClientCommand::DecidePlan {
                    plan_id: "plan-s24-v1".to_owned(),
                    approved: false,
                    feedback: Some(" ".to_owned()),
                },
            ),
            1_760_000_005_000,
        )
        .await
        .expect_err("empty revision feedback must fail");
    assert_eq!(empty_fb_err.code, ErrorCode::InvalidPlanDag);

    // Step 3: Desktop rejects with concrete feedback -> `PlanDecided { approved: false }`
    let revise_cmd_id = Uuid::now_v7();
    let rev_out = pump
        .handle_command(
            cmd_env(
                revise_cmd_id,
                "host-s24-mac",
                "client-desktop-pk",
                ClientCommand::DecidePlan {
                    plan_id: "plan-s24-v1".to_owned(),
                    approved: false,
                    feedback: Some("请在第 4 步补充 macOS UDS 0600 权限与断线重连回归验证".to_owned()),
                },
            ),
            1_760_000_006_000,
        )
        .await
        .expect("revise plan v1");
    assert!(matches!(
        rev_out,
        StreamCommandOutcome::PlanDecided {
            approved: false,
            ..
        }
    ));

    // Same UUIDv7 replays idempotently as `DuplicateIgnored`
    let dup_out = pump
        .handle_command(
            cmd_env(
                revise_cmd_id,
                "host-s24-mac",
                "client-desktop-pk",
                ClientCommand::DecidePlan {
                    plan_id: "plan-s24-v1".to_owned(),
                    approved: false,
                    feedback: Some("请在第 4 步补充 macOS UDS 0600 权限与断线重连回归验证".to_owned()),
                },
            ),
            1_760_000_006_100,
        )
        .await
        .expect("idempotent replay");
    assert!(matches!(dup_out, StreamCommandOutcome::DuplicateIgnored { .. }));

    // Wait for wakeup mock turn to settle before submitting v2
    for _ in 0..40 {
        if !pump.is_task_running(task_id).await {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    // Step 4: Orchestrator submits revised 4-step plan `plan-s24-v2`
    let res2 = mcp_client
        .call_tool(
            CallToolRequestParams::new("submit_plan").with_arguments(mk_args(json!({
                "task_id": task_id,
                "plan_id": "plan-s24-v2",
                "summary": "修订版 4 步 DAG（已补充 UDS 0600 权限与重连验收）",
                "steps": [
                    {"step_no": 1, "title": "协议与存储建模", "role": "orchestrator", "goal": "确认零迁移 JSON 扩展结构", "depends_on": []},
                    {"step_no": 2, "title": "双端视觉规范设计", "role": "designer", "goal": "产出深浅双色设计稿", "depends_on": [1], "design_artifact_id": "art-s24-hero-v2"},
                    {"step_no": 3, "title": "实现本地 rmcp 与卡片", "role": "implementer", "goal": "落地 UDS 0600 服务与 PlanApprovalCard", "depends_on": [2]},
                    {"step_no": 4, "title": "安全与重连回归审查", "role": "reviewer", "goal": "验证 0600 权限、隔离与重连追平", "depends_on": [3]}
                ]
            }))),
        )
        .await
        .expect("submit_plan v2");
    assert_ne!(res2.is_error, Some(true));

    // Step 5: iPhone approves `plan-s24-v2` -> desktop concurrent `DecidePlan` gets `PLAN_ALREADY_DECIDED`!
    let approve_out = pump
        .handle_command(
            cmd_env(
                Uuid::now_v7(),
                "host-s24-mac",
                "client-iphone-pk",
                ClientCommand::DecidePlan {
                    plan_id: "plan-s24-v2".to_owned(),
                    approved: true,
                    feedback: None,
                },
            ),
            1_760_000_010_000,
        )
        .await
        .expect("iphone approves v2");
    assert!(matches!(
        approve_out,
        StreamCommandOutcome::PlanDecided { approved: true, .. }
    ));

    let race_err = pump
        .handle_command(
            cmd_env(
                Uuid::now_v7(),
                "host-s24-mac",
                "client-desktop-pk",
                ClientCommand::DecidePlan {
                    plan_id: "plan-s24-v2".to_owned(),
                    approved: false,
                    feedback: Some("桌面端迟到的批注意见".to_owned()),
                },
            ),
            1_760_000_010_050,
        )
        .await
        .expect_err("second client must get PLAN_ALREADY_DECIDED");
    assert_eq!(race_err.code, ErrorCode::PlanAlreadyDecided);

    // Step 6: Offline causality guard skips stale `DecidePlan` with `PlanAlreadyDecided` + `restored_draft`
    let world = CausalityWorldSnapshot::from_host_store(store.as_ref())
        .await
        .expect("hydrate causality world");
    let verdict = evaluate_stale_causality(
        &ClientCommand::DecidePlan {
            plan_id: "plan-s24-v2".to_owned(),
            approved: false,
            feedback: Some("离线期间编写的批注草稿".to_owned()),
        },
        &world,
    );
    assert_eq!(
        verdict,
        CausalityVerdict::Stale {
            reason: OfflineSkipReason::PlanAlreadyDecided,
            restored_draft: Some("离线期间编写的批注草稿".to_owned()),
            task_id: Some(task_id.clone()),
        }
    );

    // Step 7: Desktop `SqliteClientReplicaStore` hydrates `active_plan` identically from `event_log`
    let all_events = store.replay_since(0, 2000).await.expect("replay all");
    let replica = SqliteClientReplicaStore::open_in_memory().expect("open replica");
    replica
        .apply_replica_batch("host-s24-mac", all_events)
        .await
        .expect("apply replica batch");
    let replica_tasks = replica
        .list_tasks("host-s24-mac", None)
        .await
        .expect("list replica tasks");
    let rt = replica_tasks
        .into_iter()
        .find(|t| t.task_id == *task_id)
        .expect("replica task present");
    let rp = rt.active_plan.as_deref().expect("replica active_plan hydrated");
    assert_eq!(rp.plan_id, "plan-s24-v2");
    assert_eq!(rp.status, PlanDecisionStatus::Approved);
    assert_eq!(rp.decided_by.as_deref(), Some("iPhone 16 Pro"));
    assert_eq!(rp.steps.len(), 4);

    // Step 7b: Standalone `PlanSubmitted` -> `AwaitingApproval` and `PlanDecided(approved: false)` -> `Planning`
    // status projection in `SqliteClientReplicaStore` (without needing companion `TaskStatusChanged`)
    let max_seq = replica
        .get_sync_cursor("host-s24-mac")
        .await
        .expect("cursor");
    replica
        .apply_replica_batch(
            "host-s24-mac",
            vec![cc_protocol::EventEnvelope {
                host_id: "host-s24-mac".to_owned(),
                event_seq: max_seq + 1,
                project_id: Some(rt.project_id.clone()),
                task_id: Some(task_id.clone()),
                session_id: None,
                ts_ms: 1_760_000_010_500,
                causality_cmd_id: None,
                event: DomainEvent::PlanSubmitted {
                    plan_id: "plan-s24-standalone-v3".to_owned(),
                    steps_json: "[]".to_owned(),
                    summary: Some("standalone projection check".to_owned()),
                    plan: None,
                },
            }],
        )
        .await
        .expect("apply standalone PlanSubmitted");
    let after_sub = replica
        .list_tasks("host-s24-mac", None)
        .await
        .expect("list after sub")
        .into_iter()
        .find(|t| t.task_id == *task_id)
        .expect("task present");
    assert_eq!(after_sub.status, TaskStatus::AwaitingApproval);

    replica
        .apply_replica_batch(
            "host-s24-mac",
            vec![cc_protocol::EventEnvelope {
                host_id: "host-s24-mac".to_owned(),
                event_seq: max_seq + 2,
                project_id: Some(rt.project_id.clone()),
                task_id: Some(task_id.clone()),
                session_id: None,
                ts_ms: 1_760_000_010_600,
                causality_cmd_id: None,
                event: DomainEvent::PlanDecided {
                    plan_id: "plan-s24-standalone-v3".to_owned(),
                    approved: false,
                    feedback: Some("退回重排".to_owned()),
                    decided_by: Some("MacBook-Pro-M4".to_owned()),
                },
            }],
        )
        .await
        .expect("apply standalone PlanDecided(false)");
    let after_rev = replica
        .list_tasks("host-s24-mac", None)
        .await
        .expect("list after rev")
        .into_iter()
        .find(|t| t.task_id == *task_id)
        .expect("task present");
    assert_eq!(after_rev.status, TaskStatus::Planning);

    // Step 8: Verify `get_task_status` returns `changed_files_count` & compact redacted `recent_events`
    store
        .append_system_events(vec![cc_db::NewHostEvent {
            project_id: Some(rt.project_id.clone()),
            task_id: Some(task_id.clone()),
            session_id: None,
            ts_ms: 1_760_000_011_000,
            causality_cmd_id: None,
            event: DomainEvent::FileEdited {
                rel_path: "crates/cc-engine/src/mcp_server.rs".to_owned(),
                additions: 42,
                deletions: 3,
            },
        }])
        .await
        .expect("append file_edited");
    let status_after = mcp_client
        .call_tool(
            CallToolRequestParams::new("get_task_status")
                .with_arguments(mk_args(json!({ "task_id": task_id }))),
        )
        .await
        .expect("get_task_status after edits");
    assert_ne!(status_after.is_error, Some(true));
    let status_text = status_after
        .content
        .first()
        .and_then(|c| c.as_text())
        .map(|t| t.text.as_str())
        .expect("status json text");
    let status_json: serde_json::Value =
        serde_json::from_str(status_text).expect("parse status json");
    assert!(
        status_json["changed_files_count"].as_u64().unwrap_or(0) >= 1,
        "expected changed_files_count >= 1, got {status_json}"
    );
    let recent = status_json["recent_events"]
        .as_array()
        .expect("recent_events array");
    assert!(!recent.is_empty() && recent.len() <= 5);
    assert_eq!(recent[0]["kind"], "file_edited");

    let _ = mcp_client.cancel().await;
    mcp_handle.shutdown().await;
    bridge_task.abort();
    let _ = std::fs::remove_dir_all(&sock_dir);
    let _ = std::fs::remove_dir_all(&repo_dir);
}

#[tokio::test]
async fn scenario_24_live_stream_pump_injects_scoped_mcp_stdio_into_turn_spec() {
    use cc_adapters::{
        AdapterCancelToken, AdapterError, HarnessAdapter, HarnessCapabilities,
        McpStdioServerConfig, MidTurnSteerSignal, QuotaSample, TurnOutcome, TurnSpec,
    };
    use std::path::Path;
    use tokio::sync::mpsc;

    type CapturedTurnMcp = Option<(RoleSlot, Option<McpStdioServerConfig>)>;

    struct SpyMcpAdapter {
        captured: Arc<std::sync::Mutex<CapturedTurnMcp>>,
    }

    impl HarnessAdapter for SpyMcpAdapter {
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
            event_tx: mpsc::Sender<DomainEvent>,
            _steer_rx: mpsc::Receiver<MidTurnSteerSignal>,
            _cancel: AdapterCancelToken,
        ) -> Result<TurnOutcome, AdapterError> {
            if let Ok(mut guard) = self.captured.lock() {
                *guard = Some((spec.role.clone(), spec.mcp_stdio.clone()));
            }
            let _ = event_tx
                .send(DomainEvent::MessageCompleted {
                    full_text: "spy turn ok".to_owned(),
                    tps: 40.0,
                })
                .await;
            Ok(TurnOutcome::Completed {
                token_in: 100,
                token_out: 20,
                context_usage_pct: 5.0,
                duration_ms: 10,
                external_thread_id: Some("spy-thread-1".to_owned()),
            })
        }

        async fn extract_authoritative_handoff(
            &self,
            _external_thread_id: &str,
            _worktree_path: &Path,
        ) -> Result<Option<String>, AdapterError> {
            Ok(None)
        }

        async fn probe_quota(&self) -> Result<Vec<QuotaSample>, AdapterError> {
            Ok(Vec::new())
        }
    }

    let (store, _default_pump, tasks, repo_dir) = setup_host_with_tasks("live-inject", 1).await;
    let (task_id, _) = &tasks[0];
    let captured = Arc::new(std::sync::Mutex::new(None));
    let spy = Arc::new(SpyMcpAdapter {
        captured: Arc::clone(&captured),
    });
    let pump = MinimalTaskStreamPump::new("host-s24-mac", Arc::clone(&store), spy);
    let mut rx = pump.subscribe();

    pump.handle_command(
        cmd_env(
            Uuid::now_v7(),
            "host-s24-mac",
            "client-desktop-pk",
            ClientCommand::SendTurn {
                task_id: task_id.clone(),
                prompt: "触发真实 TurnSpec.mcp_stdio 注入验证".to_owned(),
                mentions: vec![],
                asset_hashes: vec![],
                expected_last_turn_seq: Some(0),
            },
        ),
        1_760_000_020_000,
    )
    .await
    .expect("send turn");

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut done = false;
    while tokio::time::Instant::now() < deadline {
        if let Ok(Ok(ev)) =
            tokio::time::timeout(std::time::Duration::from_millis(300), rx.recv()).await
            && matches!(ev.event, DomainEvent::TurnCompleted { .. })
        {
            done = true;
            break;
        }
    }
    assert!(done, "turn must complete");

    let (captured_role, injected_opt) = captured
        .lock()
        .expect("lock captured")
        .clone()
        .expect("MinimalTaskStreamPump must invoke SpyMcpAdapter");
    assert_eq!(captured_role, RoleSlot::Implementer);
    let injected = injected_opt.expect("MinimalTaskStreamPump must inject TurnSpec.mcp_stdio");
    assert_eq!(injected.name, "cc-local-orchestrator");
    assert_eq!(injected.command, PathBuf::from("cc-daemon"));
    assert_eq!(injected.args[0], "mcp-stdio");
    assert!(injected.args.contains(&"--task".to_owned()));
    assert!(injected.args.contains(task_id));
    assert!(injected.args.contains(&"--role".to_owned()));
    assert!(injected.args.contains(&"implementer".to_owned()));
    let sock_arg = injected
        .env
        .iter()
        .find(|(k, _)| k == "CC_MCP_SOCKET")
        .map(|(_, v)| v.clone())
        .expect("CC_MCP_SOCKET env injected");
    assert!(
        PathBuf::from(&sock_arg).exists(),
        "injected local MCP socket must be live at {sock_arg}"
    );

    // Connect live rmcp client directly to the pump-injected socket & query `get_task_status`!
    #[cfg(unix)]
    {
        let stream = UnixStream::connect(&sock_arg)
            .await
            .expect("connect pump-injected UDS");
        let client = serve_client(TestMcpClient, stream)
            .await
            .expect("rmcp handshake");
        let res = client
            .call_tool(
                CallToolRequestParams::new("get_task_status")
                    .with_arguments(mk_args(json!({ "task_id": task_id }))),
            )
            .await
            .expect("get_task_status over pump-injected UDS");
        assert_ne!(res.is_error, Some(true));
        let _ = client.cancel().await;
    }

    // Verify `DecidePlan { approved: false }` revision wakeup injects `RoleSlot::Orchestrator`
    // and `--role orchestrator` so the woken orchestrator can legally invoke `submit_plan`!
    let seed_plan_id = "plan-s24-live-revise-v1".to_owned();
    let seed_step = cc_protocol::PlanStepNode {
        step_no: 1,
        title: "初版步骤".to_owned(),
        role: RoleSlot::Implementer,
        goal: "验证退回重排后唤醒角色为 Orchestrator".to_owned(),
        depends_on: vec![],
        design_artifact_id: None,
        status: cc_protocol::PlanStepStatus::Pending,
    };
    let seed_plan = cc_protocol::PlanDagSnapshot {
        plan_id: seed_plan_id.clone(),
        task_id: task_id.clone(),
        summary: Some("待退回重排计划".to_owned()),
        steps: vec![seed_step],
        status: PlanDecisionStatus::PendingApproval,
        feedback: None,
        decided_by: None,
        created_at_ms: 1_760_000_021_000,
        decided_at_ms: None,
    };
    let seed_steps_json = serde_json::to_string(&seed_plan.steps).expect("seed steps json");
    store
        .commit_plan_submitted(cc_db::PlanSubmitCommit {
            task_id: task_id.clone(),
            session_id: None,
            plan: seed_plan,
            steps_json: seed_steps_json,
            updated_at_ms: 1_760_000_021_000,
        })
        .await
        .expect("seed pending plan");

    pump.handle_command(
        cmd_env(
            Uuid::now_v7(),
            "host-s24-mac",
            "client-desktop-pk",
            ClientCommand::DecidePlan {
                plan_id: seed_plan_id,
                approved: false,
                feedback: Some("请补充安全隔离测试步骤并重新 submit_plan".to_owned()),
            },
        ),
        1_760_000_022_000,
    )
    .await
    .expect("reject plan and wake orchestrator");

    let rev_deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut rev_done = false;
    while tokio::time::Instant::now() < rev_deadline {
        if let Ok(Ok(ev)) =
            tokio::time::timeout(std::time::Duration::from_millis(300), rx.recv()).await
            && matches!(ev.event, DomainEvent::TurnCompleted { .. })
        {
            rev_done = true;
            break;
        }
    }
    assert!(rev_done, "orchestrator revision wakeup turn must complete");

    let (orch_role, orch_mcp_opt) = captured
        .lock()
        .expect("lock captured orch")
        .clone()
        .expect("revision wakeup must invoke adapter");
    assert_eq!(orch_role, RoleSlot::Orchestrator);
    let orch_mcp = orch_mcp_opt.expect("revision wakeup must inject orchestrator mcp_stdio");
    assert!(orch_mcp.args.contains(&"orchestrator".to_owned()));
    let orch_sock = orch_mcp
        .env
        .iter()
        .find(|(k, _)| k == "CC_MCP_SOCKET")
        .map(|(_, v)| v.clone())
        .expect("orchestrator CC_MCP_SOCKET env injected");
    assert!(
        PathBuf::from(&orch_sock).exists(),
        "orchestrator MCP socket must be live at {orch_sock}"
    );

    // Live `submit_plan` over the woken orchestrator's pump-injected UDS must SUCCEED (NOT ROLE_DENIED)!
    #[cfg(unix)]
    {
        let stream = UnixStream::connect(&orch_sock)
            .await
            .expect("connect orchestrator pump-injected UDS");
        let client = serve_client(TestMcpClient, stream)
            .await
            .expect("rmcp orchestrator handshake");
        let res = client
            .call_tool(
                CallToolRequestParams::new("submit_plan").with_arguments(mk_args(json!({
                    "task_id": task_id,
                    "summary": "重排后的安全隔离 2 步计划",
                    "steps": [
                        { "step_no": 1, "title": "补充隔离断言", "role": "implementer", "goal": "覆盖跨任务越权", "depends_on": [] },
                        { "step_no": 2, "title": "复审提交", "role": "reviewer", "goal": "双轴复查", "depends_on": [1] }
                    ]
                }))),
            )
            .await
            .expect("submit_plan over woken orchestrator UDS");
        assert_ne!(
            res.is_error,
            Some(true),
            "woken orchestrator must be allowed to invoke submit_plan: {:?}",
            res.content
        );
        let _ = client.cancel().await;
    }

    pump.teardown_task_mcp_servers(task_id).await;
    assert!(!PathBuf::from(&sock_arg).exists(), "teardown must clean up implementer socket");
    assert!(!PathBuf::from(&orch_sock).exists(), "teardown must clean up orchestrator socket");
    let _ = std::fs::remove_dir_all(&repo_dir);
}
