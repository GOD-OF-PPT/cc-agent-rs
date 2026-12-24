//! Vertical integration tests for `S-25` (`UC-13` / `FD-5` / `FD-7` / `B-01`):
//! 1. Decoupled 5-role Team Template CRUD + immutable builtin guard + writable Reviewer/Supervisor rejection,
//!    non-blocking `rmcp` `dispatch`, single-worktree `1 ExclusiveWriter + N SharedReader` FIFO queuing &
//!    parallel execution, quota-exhausted role fallback, and 0-resident-process `Orchestrator` Single-Flight wakeup.
//! 2. Hard `ReadOnly` lock on `Reviewer` even when parent task is `FullAuto`, `.agents/task/review.md`
//!    redacted write, and `request_changes` auto-routing rework to `Implementer`.
//! 3. `propose_agents_md_sync` Unified Diff card (zero disk write pre-approval), `AGENTS_MD_BASELINE_CONFLICT`
//!    on external drift, dual-device concurrent approval calm convergence + `LineageBridge` `"AGENTS.md"` refresh,
//!    and offline `AgentsMdSyncAlreadyDecided` / `TaskTerminal` skip.

use cc_adapters::{MockScenarioId, ScriptedMockHarness};
use cc_crypto::SecretRedactor;
use cc_db::{HostMutation, HostStore, SqliteHostStore};
use cc_engine::{
    CausalityVerdict, CausalityWorldSnapshot, MinimalTaskStreamPump, SessionLineageEnvelope,
    StreamCommandOutcome, TaskCommandOutcome, TaskManager, TaskManagerConfig, WorktreeLeaseManager,
    evaluate_stale_causality, read_task_artifact_markdown,
};
use cc_protocol::{
    BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID, ClientCommand, ClientCommandEnvelope, ClientForm,
    DomainEvent, EffortLevel, ErrorCode, ExecutorTriple, HarnessKind, OfflineSkipReason,
    PermissionLevel, PlanDecisionStatus, PlanStepStatus, ProjectSummary, QuotaHealth, RoleSlot,
    RoleSlotBinding, TaskStatus, TeamTemplateDto, WorkMode, builtin_team_templates,
};
use rmcp::model::CallToolRequestParams;
use rmcp::service::{RoleClient, RunningService};
use rmcp::serve_client;
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::process::Command;
use uuid::Uuid;

async fn init_temp_git_repo(prefix: &str) -> (PathBuf, PathBuf) {
    let base = std::env::temp_dir().join(format!("cc-{prefix}-{}", Uuid::now_v7().simple()));
    let repo = base.join("repo");
    let wt_root = base.join("worktrees");
    std::fs::create_dir_all(&repo).expect("mkdir repo");
    std::fs::create_dir_all(&wt_root).expect("mkdir wt");

    let run = |args: &[&str]| {
        let repo_c = repo.clone();
        let args_v: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
        async move {
            let out = Command::new("git")
                .current_dir(&repo_c)
                .args(&args_v)
                .output()
                .await
                .expect("run git");
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args_v,
                String::from_utf8_lossy(&out.stderr)
            );
        }
    };

    run(&["init", "-b", "main"]).await;
    run(&["config", "user.email", "test@cc-agent-rs.local"]).await;
    run(&["config", "user.name", "CC Test"]).await;
    std::fs::write(repo.join("README.md"), "# S-25 Team Dispatch\n").expect("write readme");
    std::fs::write(repo.join("AGENTS.md"), "# Repo Rules\n- Keep CI green.\n")
        .expect("write AGENTS.md");
    run(&["add", "."]).await;
    run(&["commit", "-m", "initial commit"]).await;

    (base, repo)
}

async fn setup_store_and_project(
    host_id: &str,
    repo: &Path,
    wt_root: &Path,
) -> (Arc<SqliteHostStore>, TaskManager<SqliteHostStore>, String) {
    let store = Arc::new(
        SqliteHostStore::open_file(wt_root.join("host.sqlite3"), host_id)
            .expect("open WAL host store"),
    );
    let now_ms = 1_760_000_000_000i64;
    let project_id = "proj-s25".to_owned();
    let project = ProjectSummary {
        project_id: project_id.clone(),
        name: "S25 Demo Repo".to_owned(),
        repo_path: repo.to_string_lossy().into_owned(),
        github_repo: Some("GOD-OF-PPT/cc-agent-rs".to_owned()),
        default_branch: "main".to_owned(),
        safe_commands: vec!["cargo test".to_owned()],
        deploy_command: None,
        max_concurrent: 3,
        fallback_chain: Vec::new(),
        created_at_ms: now_ms,
    };
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "pk-desktop",
            HostMutation::RegisterProject {
                project_id: project.project_id.clone(),
                name: project.name.clone(),
                repo_path: project.repo_path.clone(),
                github_repo: project.github_repo.clone(),
                default_branch: project.default_branch.clone(),
                fallback_chain: project.fallback_chain.clone(),
                created_at_ms: project.created_at_ms,
                event: DomainEvent::ProjectRegistered { project },
            },
        )
        .await
        .expect("register project");

    // Register Desktop & Mobile authorized clients for human-readable `decided_by`
    for (pk, alias, form) in [
        ("pk-desktop", "Mac Studio 桌面端", ClientForm::DesktopNative),
        ("pk-ios", "iPhone 16 Pro PWA", ClientForm::MobilePwa),
    ] {
        store
            .commit_idempotent(
                Uuid::now_v7(),
                pk,
                HostMutation::PairAuthorizedClient {
                    client_pubkey_hex: pk.to_owned(),
                    x25519_pubkey_hex: format!("x25519-{pk}"),
                    device_alias: alias.to_owned(),
                    client_form: form,
                    paired_at_ms: now_ms,
                    vapid_sub_json: None,
                },
            )
            .await
            .expect("authorize client");
    }

    let leases = Arc::new(WorktreeLeaseManager::new());
    let tm = TaskManager::new(
        host_id,
        Arc::clone(&store),
        leases,
        TaskManagerConfig::for_testing(wt_root.to_path_buf(), wt_root.to_path_buf()),
    );
    (store, tm, project_id)
}

fn cmd_env(host_id: &str, pk: &str, command: ClientCommand) -> ClientCommandEnvelope {
    ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: host_id.to_owned(),
        client_pubkey_hex: pk.to_owned(),
        ed25519_sig_hex: Some("00".repeat(64)),
        issued_at_ms: 1_760_000_010_000,
        command,
    }
}

#[cfg(unix)]
async fn connect_uds_mcp_client(path: &Path) -> RunningService<RoleClient, ()> {
    let stream = tokio::net::UnixStream::connect(path)
        .await
        .expect("connect mcp UDS");
    serve_client((), stream).await.expect("serve mcp client")
}

#[cfg(unix)]
async fn call_mcp_tool(
    client: &RunningService<RoleClient, ()>,
    name: &str,
    args: Value,
) -> (bool, String) {
    let map: Map<String, Value> = args.as_object().cloned().unwrap_or_default();
    let res = client
        .call_tool(CallToolRequestParams::new(name.to_owned()).with_arguments(map))
        .await
        .expect("mcp call_tool rpc");
    let is_err = res.is_error.unwrap_or(false);
    let text = res
        .content
        .iter()
        .filter_map(|c| c.as_text().map(|t| t.text.clone()))
        .collect::<Vec<_>>()
        .join("\n");
    (is_err, text)
}

fn custom_heterogeneous_template() -> TeamTemplateDto {
    TeamTemplateDto {
        template_id: "tpl-s25-custom-5role".to_owned(),
        name: "S25 异构多角色协同模板".to_owned(),
        is_builtin: false,
        updated_at_ms: 1_760_000_000_100,
        bindings: vec![
            RoleSlotBinding {
                role: RoleSlot::Orchestrator,
                primary_triple: ExecutorTriple {
                    harness: HarnessKind::Claude,
                    model_id: "claude-opus-4-6".to_owned(),
                    effort: EffortLevel::High,
                },
                channel_id: Some("default".to_owned()),
                fallback_triples: vec![ExecutorTriple {
                    harness: HarnessKind::Codex,
                    model_id: "gpt-5.4".to_owned(),
                    effort: EffortLevel::High,
                }],
                permission_level: PermissionLevel::Supervised,
            },
            RoleSlotBinding {
                role: RoleSlot::Designer,
                primary_triple: ExecutorTriple {
                    harness: HarnessKind::Agy,
                    model_id: "gemini-3.1-pro-preview".to_owned(),
                    effort: EffortLevel::High,
                },
                channel_id: None,
                fallback_triples: Vec::new(),
                permission_level: PermissionLevel::Supervised,
            },
            RoleSlotBinding {
                role: RoleSlot::Implementer,
                primary_triple: ExecutorTriple {
                    harness: HarnessKind::Codex,
                    model_id: "gpt-5.4".to_owned(),
                    effort: EffortLevel::Max, // Should clamp to Xhigh on Codex!
                },
                channel_id: Some("sub-work".to_owned()),
                fallback_triples: vec![ExecutorTriple {
                    harness: HarnessKind::Droid,
                    model_id: "droid-sonnet-4-6".to_owned(),
                    effort: EffortLevel::High,
                }],
                permission_level: PermissionLevel::Supervised,
            },
            RoleSlotBinding {
                role: RoleSlot::Reviewer,
                primary_triple: ExecutorTriple {
                    harness: HarnessKind::Claude, // Same harness as Orchestrator -> isolated session!
                    model_id: "claude-sonnet-4-6".to_owned(),
                    effort: EffortLevel::High,
                },
                channel_id: Some("default".to_owned()),
                fallback_triples: vec![ExecutorTriple {
                    harness: HarnessKind::Droid,
                    model_id: "droid-opus-4-6".to_owned(),
                    effort: EffortLevel::High,
                }],
                permission_level: PermissionLevel::ReadOnly,
            },
            RoleSlotBinding {
                role: RoleSlot::Supervisor,
                primary_triple: ExecutorTriple {
                    harness: HarnessKind::Droid,
                    model_id: "droid-haiku-4-5".to_owned(),
                    effort: EffortLevel::Low,
                },
                channel_id: None,
                fallback_triples: Vec::new(),
                permission_level: PermissionLevel::ReadOnly,
            },
        ],
    }
}

#[cfg(unix)]
#[tokio::test]
async fn scenario_25_five_role_decoupled_dispatch_and_write_lease() {
    let host_id = "host-s25-01";
    let (base, repo) = init_temp_git_repo("s25-dispatch").await;
    let wt_root = base.join("worktrees");
    let (store, tm, project_id) = setup_store_and_project(host_id, &repo, &wt_root).await;

    let adapter = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Claude,
        MockScenarioId::Scenario25FiveRoleDecoupledDispatchAndWriteLease,
    ));
    let pump = MinimalTaskStreamPump::new(host_id, Arc::clone(&store), Arc::clone(&adapter))
        .with_leases(Arc::clone(tm.leases()));

    // 1. Verify built-in flagship template seeded with zero schema migration
    let initial_templates = pump.list_team_templates().await.expect("list templates");
    assert_eq!(initial_templates.len(), 1);
    assert_eq!(
        initial_templates[0].template_id,
        BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID
    );
    assert!(initial_templates[0].is_builtin);

    // 2. Deleting built-in template is rejected with BUILTIN_TEMPLATE_IMMUTABLE
    let del_builtin_err = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-desktop",
                ClientCommand::DeleteTeamTemplate {
                    template_id: BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID.to_owned(),
                },
            ),
            1_760_000_001_000,
        )
        .await
        .expect_err("builtin delete must fail");
    assert_eq!(del_builtin_err.code, ErrorCode::BuiltinTemplateImmutable);

    // 3. Reject template attempting to grant write permission to Reviewer
    let mut bad_tpl = custom_heterogeneous_template();
    bad_tpl.template_id = "tpl-bad-rev".to_owned();
    if let Some(rev) = bad_tpl
        .bindings
        .iter_mut()
        .find(|b| b.role == RoleSlot::Reviewer)
    {
        rev.permission_level = PermissionLevel::FullAuto;
    }
    let bad_err = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-desktop",
                ClientCommand::UpsertTeamTemplate { template: bad_tpl },
            ),
            1_760_000_001_100,
        )
        .await
        .expect_err("writable reviewer must fail");
    assert_eq!(bad_err.code, ErrorCode::InvalidTeamTemplate);

    // 4. Create valid custom heterogeneous 5-role template
    let tpl = custom_heterogeneous_template();
    let upserted = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-desktop",
                ClientCommand::UpsertTeamTemplate {
                    template: tpl.clone(),
                },
            ),
            1_760_000_001_200,
        )
        .await
        .expect("upsert custom template");
    assert!(matches!(
        upserted,
        StreamCommandOutcome::TeamTemplateUpserted { ref templates, .. } if templates.len() == 2
    ));

    // 5. Create team task bound to custom template -> enters `TaskStatus::Planning` with 5-role snapshot
    let created = tm
        .handle_command(
            cmd_env(
                host_id,
                "pk-desktop",
                ClientCommand::CreateTask {
                    project_id: project_id.clone(),
                    title: "S-25 Multi-Role Dispatch Task".to_owned(),
                    work_mode: WorkMode::Worktree,
                    base_branch: Some("main".to_owned()),
                    triple: ExecutorTriple {
                        harness: HarnessKind::Codex,
                        model_id: "gpt-5.4".to_owned(),
                        effort: EffortLevel::High,
                    },
                    channel_id: None,
                    permission_level: Some(PermissionLevel::Supervised),
                    team_template_id: Some(tpl.template_id.clone()),
                },
            ),
            1_760_000_002_000,
        )
        .await
        .expect("create team task");
    let task = match created {
        TaskCommandOutcome::TaskCreated { task, .. } => *task,
        other => panic!("unexpected outcome: {other:?}"),
    };
    assert_eq!(task.status, TaskStatus::Planning);
    let initial_topo = task.team_topology.as_ref().expect("team_topology populated");
    assert_eq!(initial_topo.roles.len(), 5);
    // Codex effort Max clamped to Xhigh on Implementer
    let impl_role = initial_topo
        .roles
        .iter()
        .find(|r| r.role == RoleSlot::Implementer)
        .expect("implementer role");
    assert_eq!(impl_role.resolved_triple.effort, EffortLevel::Xhigh);
    assert!(!impl_role.active_process);

    // 6. Deleting custom template later MUST NOT break the already-snapshotted task
    let del_ok = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-desktop",
                ClientCommand::DeleteTeamTemplate {
                    template_id: tpl.template_id.clone(),
                },
            ),
            1_760_000_002_500,
        )
        .await
        .expect("delete custom template");
    assert!(matches!(
        del_ok,
        StreamCommandOutcome::TeamTemplateDeleted { ref templates, .. } if templates.len() == 1
    ));
    assert!(
        store
            .get_task(&task.task_id)
            .await
            .expect("get task")
            .expect("exists")
            .team_topology
            .is_some()
    );

    // 7. Initial user turn routes to Orchestrator, persists its external_thread_id, then exits to 0 resident processes
    pump.handle_command(
        cmd_env(
            host_id,
            "pk-desktop",
            ClientCommand::SendTurn {
                task_id: task.task_id.clone(),
                prompt: "规划并派发核心模块实施与只读审查".to_owned(),
                mentions: Vec::new(),
                asset_hashes: Vec::new(),
                expected_last_turn_seq: None,
            },
        ),
        1_760_000_003_000,
    )
    .await
    .expect("orchestrator initial turn");

    for _ in 0..80 {
        if !pump.is_task_running(&task.task_id).await
            && pump
                .active_role_process_count(&task.task_id, &RoleSlot::Orchestrator)
                .await
                == 0
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(
        pump.active_role_process_count(&task.task_id, &RoleSlot::Orchestrator)
            .await,
        0,
        "Orchestrator must hold 0 resident processes when idle"
    );
    let orch_session = store
        .get_active_session(&task.task_id, RoleSlot::Orchestrator)
        .await
        .expect("get orch session")
        .expect("orch session persisted");
    assert_eq!(
        orch_session.external_thread_id.as_deref(),
        Some("s25-orchestrator-thread")
    );

    // 8. Spawn real local UDS rmcp servers for Orchestrator & Implementer to verify role/scope guards
    // and concurrent non-blocking 1 ExclusiveWriter + N SharedReader dispatch!
    let orch_mcp = pump
        .spawn_scoped_mcp_server(&task.task_id, RoleSlot::Orchestrator, None)
        .await
        .expect("spawn orch mcp");
    let impl_mcp = pump
        .spawn_scoped_mcp_server(&task.task_id, RoleSlot::Implementer, None)
        .await
        .expect("spawn impl mcp");
    let orch_client = connect_uds_mcp_client(orch_mcp.endpoint_path()).await;
    let impl_client = connect_uds_mcp_client(impl_mcp.endpoint_path()).await;

    // 8a. Unauthorized role & cross-task scope rejections
    let (denied_role, role_msg) = call_mcp_tool(
        &impl_client,
        "dispatch",
        json!({
            "task_id": task.task_id,
            "role": "reviewer",
            "instruction": "unauthorized dispatch"
        }),
    )
    .await;
    assert!(denied_role && role_msg.contains("ROLE_DENIED"), "{role_msg}");

    let (denied_scope, scope_msg) = call_mcp_tool(
        &orch_client,
        "dispatch",
        json!({
            "task_id": "task-other-hijack",
            "role": "implementer",
            "instruction": "cross-task hijack"
        }),
    )
    .await;
    assert!(
        denied_scope && scope_msg.contains("SCOPE_DENIED"),
        "{scope_msg}"
    );

    // 8b. Exhaust Claude default quota -> Reviewer dispatch MUST automatically fall back to Droid!
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "host-quota",
            HostMutation::AppendEvent {
                project_id: None,
                task_id: None,
                session_id: None,
                ts_ms: 1_760_000_004_000,
                event: DomainEvent::QuotaUpdated {
                    harness: HarnessKind::Claude,
                    channel_id: "default".to_owned(),
                    usage_pct: 100.0,
                    health: QuotaHealth::Exhausted,
                    resets_at_ms: Some(i64::MAX / 2),
                },
            },
        )
        .await
        .expect("seed exhausted quota");

    // 8c. Orchestrator dispatches 3 Implementer write steps (2, 3, 5) + 1 Reviewer read step (4) back-to-back!
    let (e1, r1) = call_mcp_tool(
        &orch_client,
        "dispatch",
        json!({
            "task_id": task.task_id,
            "role": "implementer",
            "instruction": "Implement step-2 core write path",
            "step_no": 2
        }),
    )
    .await;
    assert!(!e1, "dispatch step-2 failed: {r1}");
    let d1: Value = serde_json::from_str(&r1).expect("parse d1");
    assert_eq!(d1["lease_kind"], "exclusive_writer");
    assert_eq!(d1["waiting_write_lease"], false);
    assert_eq!(d1["status"], "running");

    let (e2, r2) = call_mcp_tool(
        &orch_client,
        "dispatch",
        json!({
            "task_id": task.task_id,
            "role": "implementer",
            "instruction": "Implement step-3 serialized follow-up write",
            "step_no": 3
        }),
    )
    .await;
    assert!(!e2, "dispatch step-3 failed: {r2}");
    let d2: Value = serde_json::from_str(&r2).expect("parse d2");
    assert_eq!(d2["lease_kind"], "exclusive_writer");
    assert_eq!(
        d2["waiting_write_lease"], true,
        "second concurrent writer MUST queue in WaitingWriteLease"
    );
    assert_eq!(d2["status"], "waiting_write_lease");

    let (e2b, r2b) = call_mcp_tool(
        &orch_client,
        "dispatch",
        json!({
            "task_id": task.task_id,
            "role": "implementer",
            "instruction": "Implement step-5 third FIFO queued write",
            "step_no": 5
        }),
    )
    .await;
    assert!(!e2b, "dispatch step-5 failed: {r2b}");
    let d2b: Value = serde_json::from_str(&r2b).expect("parse d2b");
    assert_eq!(d2b["lease_kind"], "exclusive_writer");
    assert_eq!(
        d2b["waiting_write_lease"], true,
        "third concurrent writer MUST also queue strictly FIFO in WaitingWriteLease"
    );
    assert_eq!(d2b["status"], "waiting_write_lease");

    let (e3, r3) = call_mcp_tool(
        &orch_client,
        "dispatch",
        json!({
            "task_id": task.task_id,
            "role": "reviewer",
            "instruction": "Parallel read-only audit of current diff",
            "step_no": 4
        }),
    )
    .await;
    assert!(!e3, "dispatch reviewer failed: {r3}");
    let d3: Value = serde_json::from_str(&r3).expect("parse d3");
    assert_eq!(d3["lease_kind"], "shared_reader");
    assert_eq!(
        d3["waiting_write_lease"], false,
        "SharedReader Reviewer MUST run truly in parallel without waiting for ExclusiveWriter"
    );
    assert_eq!(d3["status"], "running");
    assert_eq!(
        d3["resolved_triple"]["harness"], "droid",
        "Exhausted Claude primary MUST transparently fall back to healthy Droid triple"
    );

    // Wait for all 4 subtasks + coalesced Orchestrator stateless wakeup to settle cleanly
    for _ in 0..200 {
        let t = store
            .get_task(&task.task_id)
            .await
            .expect("get task")
            .expect("exists");
        let all_done = t.team_topology.as_ref().is_some_and(|top| {
            top.subtasks.len() == 4
                && top
                    .subtasks
                    .iter()
                    .all(|s| s.status == PlanStepStatus::Completed)
        });
        if all_done
            && pump
                .active_role_process_count(&task.task_id, &RoleSlot::Orchestrator)
                .await
                == 0
            && pump.orchestrator_wakeup_count(&task.task_id).await >= 1
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }

    let final_task = store
        .get_task(&task.task_id)
        .await
        .expect("get final task")
        .expect("exists");
    let final_topo = final_task.team_topology.expect("topology present");
    assert_eq!(final_topo.subtasks.len(), 4);
    assert!(
        final_topo
            .subtasks
            .iter()
            .all(|s| s.status == PlanStepStatus::Completed),
        "all 4 dispatched subtasks must settle to Completed: {:?}",
        final_topo.subtasks
    );
    // Verify strict FIFO execution order (`2 -> 3 -> 5`) across the 3 ExclusiveWriter subtasks
    let all_events = store.replay_since(0, 500).await.expect("replay events");
    let mut writer_running_order: Vec<u32> = Vec::new();
    for env in &all_events {
        if let DomainEvent::TeamTopologyUpdated { topology } = &env.event {
            for sub in &topology.subtasks {
                if sub.role == RoleSlot::Implementer
                    && sub.status == PlanStepStatus::Running
                    && let Some(step_no) = sub.step_no
                    && !writer_running_order.contains(&step_no)
                {
                    writer_running_order.push(step_no);
                }
            }
        }
    }
    assert_eq!(
        writer_running_order,
        vec![2, 3, 5],
        "3 concurrent ExclusiveWriter subtasks MUST acquire lease in strict FIFO dispatch order"
    );
    assert!(
        pump.orchestrator_wakeup_count(&task.task_id).await >= 1,
        "Orchestrator must have woken statelessly upon subtask completion"
    );
    assert_eq!(
        pump.active_role_process_count(&task.task_id, &RoleSlot::Orchestrator)
            .await,
        0,
        "Orchestrator must return to 0 resident idle processes after wakeup"
    );

    // Verify isolated per-role Managed Sessions exist separately
    let sessions = store
        .list_task_sessions(&task.task_id)
        .await
        .expect("list sessions");
    assert!(sessions.iter().any(|s| s.role_slot == RoleSlot::Orchestrator));
    assert!(sessions.iter().any(|s| s.role_slot == RoleSlot::Implementer));
    assert!(sessions.iter().any(|s| s.role_slot == RoleSlot::Reviewer));

    // Verify get_task_status exposes subtask counts via compact MCP projection
    let (st_err, st_json) = call_mcp_tool(
        &orch_client,
        "get_task_status",
        json!({ "task_id": task.task_id }),
    )
    .await;
    assert!(!st_err, "{st_json}");
    let st_val: Value = serde_json::from_str(&st_json).expect("parse status");
    assert_eq!(st_val["subtasks_total"], 4);
    assert_eq!(st_val["subtasks_completed"], 4);

    drop(orch_client);
    drop(impl_client);
    orch_mcp.shutdown().await;
    impl_mcp.shutdown().await;
    let _ = std::fs::remove_dir_all(&base);
}

#[cfg(unix)]
#[tokio::test]
async fn scenario_25_reviewer_request_changes_and_readonly_lock() {
    let host_id = "host-s25-02";
    let (base, repo) = init_temp_git_repo("s25-reviewer").await;
    let wt_root = base.join("worktrees");
    let (store, tm, project_id) = setup_store_and_project(host_id, &repo, &wt_root).await;

    let adapter = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Claude,
        MockScenarioId::Scenario25ReviewerRequestChangesAndReadonlyLock,
    ));
    let pump = MinimalTaskStreamPump::new(host_id, Arc::clone(&store), Arc::clone(&adapter))
        .with_leases(Arc::clone(tm.leases()));

    // Create a FullAuto team task — Reviewer MUST STILL BE HARD-LOCKED ReadOnly!
    let created = tm
        .handle_command(
            cmd_env(
                host_id,
                "pk-desktop",
                ClientCommand::CreateTask {
                    project_id,
                    title: "S-25 FullAuto Hard ReadOnly Reviewer Test".to_owned(),
                    work_mode: WorkMode::Worktree,
                    base_branch: Some("main".to_owned()),
                    triple: ExecutorTriple {
                        harness: HarnessKind::Codex,
                        model_id: "gpt-5.4".to_owned(),
                        effort: EffortLevel::High,
                    },
                    channel_id: None,
                    permission_level: Some(PermissionLevel::FullAuto),
                    team_template_id: Some(BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID.to_owned()),
                },
            ),
            1_760_000_010_000,
        )
        .await
        .expect("create full_auto team task");
    let task = match created {
        TaskCommandOutcome::TaskCreated { task, .. } => *task,
        other => panic!("unexpected: {other:?}"),
    };
    let topo = task.team_topology.as_ref().expect("topology");
    for locked_role in [RoleSlot::Reviewer, RoleSlot::Supervisor] {
        let row = topo
            .roles
            .iter()
            .find(|r| r.role == locked_role)
            .expect("role row");
        assert_eq!(
            row.permission_level,
            PermissionLevel::ReadOnly,
            "{locked_role:?} must stay ReadOnly even when parent task is FullAuto"
        );
    }

    let orch_mcp = pump
        .spawn_scoped_mcp_server(&task.task_id, RoleSlot::Orchestrator, None)
        .await
        .expect("orch mcp");
    let rev_mcp = pump
        .spawn_scoped_mcp_server(&task.task_id, RoleSlot::Reviewer, None)
        .await
        .expect("rev mcp");
    let orch_client = connect_uds_mcp_client(orch_mcp.endpoint_path()).await;
    let rev_client = connect_uds_mcp_client(rev_mcp.endpoint_path()).await;

    // 1. Dispatch Reviewer (mock scenario attempts `write_file src/main.rs` -> MUST be rejected with ROLE_READONLY_LOCKED)
    let (e_rev, r_rev) = call_mcp_tool(
        &orch_client,
        "dispatch",
        json!({
            "task_id": task.task_id,
            "role": "reviewer",
            "instruction": "Review source changes under FullAuto parent",
            "step_no": 1
        }),
    )
    .await;
    assert!(!e_rev, "{r_rev}");

    for _ in 0..80 {
        let events = store.replay_since(0, 200).await.expect("replay");
        if events.iter().any(|ev| {
            matches!(
                &ev.event,
                DomainEvent::MessageCompleted { full_text, .. }
                if full_text.contains("ROLE_READONLY_LOCKED")
            )
        }) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    let events = store.replay_since(0, 200).await.expect("replay");
    assert!(
        events.iter().any(|ev| matches!(
            &ev.event,
            DomainEvent::MessageCompleted { full_text, .. }
            if full_text.contains("ROLE_READONLY_LOCKED")
        )),
        "Reviewer write attempt on FullAuto task MUST be blocked by ReadOnlyEnforcingApprovalHandler"
    );

    // 2. Reviewer calls `request_changes` (including a synthetic secret to verify redaction before `.agents/task/review.md`)
    let fake_token = concat!("gh", "p_0123456789abcdef0123456789abcdef0123").to_owned();
    let (e_rc, r_rc) = call_mcp_tool(
        &rev_client,
        "request_changes",
        json!({
            "task_id": task.task_id,
            "summary": format!("发现 2 项边界缺陷并清理泄露 token {fake_token}"),
            "issues": ["补齐写租约排队单测", "修复错误分支文案"],
            "step_no": 2
        }),
    )
    .await;
    assert!(!e_rc, "request_changes failed: {r_rc}");
    let rc_val: Value = serde_json::from_str(&r_rc).expect("parse rc");
    assert_eq!(rc_val["rework_count"], 1);
    assert_eq!(rc_val["review_artifact_path"], ".agents/task/review.md");

    // Verify `PlanStepStatus::ChangesRequested` transition was committed & emitted before rework
    let cr_events = store.replay_since(0, 500).await.expect("replay");
    assert!(
        cr_events.iter().any(|ev| matches!(
            &ev.event,
            DomainEvent::TeamTopologyUpdated { topology }
            if topology.subtasks.iter().any(|s| {
                s.role == RoleSlot::Implementer
                    && s.status == PlanStepStatus::ChangesRequested
                    && s.rework_count == 1
            })
        )),
        "request_changes MUST commit & emit PlanStepStatus::ChangesRequested transition"
    );

    // 3. Verify `.agents/task/review.md` was written redacted and Implementer rework runs to completion
    let wt_path = PathBuf::from(task.worktree_path.as_deref().expect("wt path"));
    let redactor = SecretRedactor::new();
    let review_md = read_task_artifact_markdown(&wt_path, ".agents/task/review.md", &redactor, None)
        .expect("read review.md");
    assert!(review_md.contains("补齐写租约排队单测"));
    assert!(
        !review_md.contains(&fake_token),
        "raw secret token MUST be redacted in .agents/task/review.md"
    );

    for _ in 0..100 {
        let t = store
            .get_task(&task.task_id)
            .await
            .expect("get task")
            .expect("exists");
        let reworked_done = t.team_topology.as_ref().is_some_and(|top| {
            top.subtasks.iter().any(|s| {
                s.role == RoleSlot::Implementer
                    && s.rework_count == 1
                    && s.status == PlanStepStatus::Completed
            })
        });
        if reworked_done {
            break;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    let final_task = store
        .get_task(&task.task_id)
        .await
        .expect("get task")
        .expect("exists");
    let final_topo = final_task.team_topology.expect("topology");
    assert!(
        final_topo.subtasks.iter().any(|s| {
            s.role == RoleSlot::Implementer
                && s.rework_count == 1
                && s.status == PlanStepStatus::Completed
        }),
        "Implementer rework must execute with rework_count == 1 and complete: {:?}",
        final_topo.subtasks
    );

    // 3b. Supervisor role calling `request_changes` MUST ALSO succeed (redacted `.agents/task/review.md` + rework #2)
    let sup_mcp = pump
        .spawn_scoped_mcp_server(&task.task_id, RoleSlot::Supervisor, None)
        .await
        .expect("spawn supervisor mcp");
    let sup_client = connect_uds_mcp_client(sup_mcp.endpoint_path()).await;
    let fake_sup_secret = concat!("sk", "-ant-api03-SupervisorRedactionCheck999999999999").to_owned();
    let (e_sup_rc, r_sup_rc) = call_mcp_tool(
        &sup_client,
        "request_changes",
        json!({
            "task_id": task.task_id,
            "summary": format!("Supervisor 巡检打回并脱敏 {fake_sup_secret}"),
            "issues": ["补充 Supervisor 巡检回归验证"],
            "step_no": 2
        }),
    )
    .await;
    assert!(
        !e_sup_rc,
        "Supervisor calling request_changes MUST succeed, got: {r_sup_rc}"
    );
    let sup_rc_val: Value = serde_json::from_str(&r_sup_rc).expect("parse sup rc");
    assert_eq!(sup_rc_val["rework_count"], 2);
    let sup_review_md =
        read_task_artifact_markdown(&wt_path, ".agents/task/review.md", &redactor, None)
            .expect("read supervisor review.md");
    assert!(sup_review_md.contains("补充 Supervisor 巡检回归验证"));
    assert!(!sup_review_md.contains(&fake_sup_secret));

    for _ in 0..100 {
        let t = store
            .get_task(&task.task_id)
            .await
            .expect("get task")
            .expect("exists");
        let reworked2_done = t.team_topology.as_ref().is_some_and(|top| {
            top.subtasks.iter().any(|s| {
                s.role == RoleSlot::Implementer
                    && s.rework_count == 2
                    && s.status == PlanStepStatus::Completed
            })
        });
        if reworked2_done {
            break;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    drop(sup_client);
    sup_mcp.shutdown().await;

    // 4. Reviewer MUST NOT be allowed to call `propose_agents_md_sync`
    let (e_amd, r_amd) = call_mcp_tool(
        &rev_client,
        "propose_agents_md_sync",
        json!({
            "task_id": task.task_id,
            "rationale": "unauthorized proposal",
            "proposed_content": "# Hack"
        }),
    )
    .await;
    assert!(e_amd && r_amd.contains("ROLE_DENIED"), "{r_amd}");

    drop(orch_client);
    drop(rev_client);
    orch_mcp.shutdown().await;
    rev_mcp.shutdown().await;
    let _ = std::fs::remove_dir_all(&base);
}

#[cfg(unix)]
#[tokio::test]
async fn scenario_25_agents_md_diff_proposal_approve_reject() {
    let host_id = "host-s25-03";
    let (base, repo) = init_temp_git_repo("s25-agentsmd").await;
    let wt_root = base.join("worktrees");
    let (store, tm, project_id) = setup_store_and_project(host_id, &repo, &wt_root).await;

    let adapter = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Claude,
        MockScenarioId::Scenario25AgentsMdDiffProposalApproveReject,
    ));
    let pump = MinimalTaskStreamPump::new(host_id, Arc::clone(&store), Arc::clone(&adapter))
        .with_leases(Arc::clone(tm.leases()));

    let created = tm
        .handle_command(
            cmd_env(
                host_id,
                "pk-desktop",
                ClientCommand::CreateTask {
                    project_id,
                    title: "S-25 AGENTS.md Controlled Diff Sync".to_owned(),
                    work_mode: WorkMode::Worktree,
                    base_branch: Some("main".to_owned()),
                    triple: ExecutorTriple {
                        harness: HarnessKind::Claude,
                        model_id: "claude-sonnet-4-6".to_owned(),
                        effort: EffortLevel::High,
                    },
                    channel_id: None,
                    permission_level: Some(PermissionLevel::Supervised),
                    team_template_id: Some(BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID.to_owned()),
                },
            ),
            1_760_000_020_000,
        )
        .await
        .expect("create task");
    let task = match created {
        TaskCommandOutcome::TaskCreated { task, .. } => *task,
        other => panic!("unexpected: {other:?}"),
    };
    let wt_path = PathBuf::from(task.worktree_path.as_deref().expect("wt path"));
    let original_bytes = std::fs::read_to_string(wt_path.join("AGENTS.md")).expect("read AGENTS.md");

    let orch_mcp = pump
        .spawn_scoped_mcp_server(&task.task_id, RoleSlot::Orchestrator, None)
        .await
        .expect("orch mcp");
    let orch_client = connect_uds_mcp_client(orch_mcp.endpoint_path()).await;

    // 1. Propose AGENTS.md sync (must NOT write disk before human approval)
    let (e1, r1) = call_mcp_tool(
        &orch_client,
        "propose_agents_md_sync",
        json!({
            "task_id": task.task_id,
            "rationale": "沉淀单 Worktree 写租约与禁止 unwrap 规范",
            "proposed_content": "# Repo Rules\n- Keep CI green.\n- Never unwrap in production code.\n"
        }),
    )
    .await;
    assert!(!e1, "propose_agents_md_sync failed: {r1}");
    let prop1: Value = serde_json::from_str(&r1).expect("parse prop1");
    let prop1_id = prop1["proposal_id"].as_str().expect("proposal_id").to_owned();
    assert_eq!(prop1["status"], "pending_approval");
    assert_eq!(
        std::fs::read_to_string(wt_path.join("AGENTS.md")).expect("still untouched"),
        original_bytes,
        "AGENTS.md MUST NOT be modified on disk before approval"
    );

    // 2. Simulate external edit -> approval MUST fail with AGENTS_MD_BASELINE_CONFLICT & leave user edit intact!
    let human_edit = "# Repo Rules\n- Keep CI green.\n- Human local note.\n";
    std::fs::write(wt_path.join("AGENTS.md"), human_edit).expect("human edit");
    let drift_err = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-desktop",
                ClientCommand::DecideAgentsMdSync {
                    task_id: task.task_id.clone(),
                    proposal_id: prop1_id.clone(),
                    approved: true,
                },
            ),
            1_760_000_021_000,
        )
        .await
        .expect_err("must detect baseline drift");
    assert_eq!(drift_err.code, ErrorCode::AgentsMdBaselineConflict);
    assert_eq!(
        std::fs::read_to_string(wt_path.join("AGENTS.md")).expect("preserved human edit"),
        human_edit
    );

    // 3. Reject stale proposal #1 -> succeeds cleanly without touching disk
    let rej = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-ios",
                ClientCommand::DecideAgentsMdSync {
                    task_id: task.task_id.clone(),
                    proposal_id: prop1_id.clone(),
                    approved: false,
                },
            ),
            1_760_000_021_500,
        )
        .await
        .expect("reject proposal 1");
    assert!(matches!(
        rej,
        StreamCommandOutcome::AgentsMdSyncDecided {
            approved: false,
            ..
        }
    ));

    // 4. Fresh proposal #2 based on current disk baseline -> concurrent Desktop + iOS approve race!
    let merged_content = "# Repo Rules\n- Keep CI green.\n- Human local note.\n- Never unwrap in production code.\n";
    let (e2, r2) = call_mcp_tool(
        &orch_client,
        "propose_agents_md_sync",
        json!({
            "task_id": task.task_id,
            "rationale": "基于最新基线合并规则更新",
            "proposed_content": merged_content
        }),
    )
    .await;
    assert!(!e2, "{r2}");
    let prop2_id = serde_json::from_str::<Value>(&r2).expect("parse prop2")["proposal_id"]
        .as_str()
        .expect("prop2 id")
        .to_owned();

    let (res_desk, res_ios) = tokio::join!(
        pump.handle_command(
            cmd_env(
                host_id,
                "pk-desktop",
                ClientCommand::DecideAgentsMdSync {
                    task_id: task.task_id.clone(),
                    proposal_id: prop2_id.clone(),
                    approved: true,
                },
            ),
            1_760_000_022_000,
        ),
        pump.handle_command(
            cmd_env(
                host_id,
                "pk-ios",
                ClientCommand::DecideAgentsMdSync {
                    task_id: task.task_id.clone(),
                    proposal_id: prop2_id.clone(),
                    approved: true,
                },
            ),
            1_760_000_022_001,
        ),
    );
    assert!(
        res_desk.is_ok() && res_ios.is_ok(),
        "dual-device concurrent approve must converge calmly: desk={res_desk:?}, ios={res_ios:?}"
    );
    assert_eq!(
        std::fs::read_to_string(wt_path.join("AGENTS.md")).expect("read applied AGENTS.md"),
        merged_content
    );

    // Verify LineageBridge `"AGENTS.md"` rule anchor refreshed on task sessions
    let sessions = store
        .list_task_sessions(&task.task_id)
        .await
        .expect("list sessions");
    assert!(!sessions.is_empty());
    assert!(
        sessions.iter().any(|s| {
            let lin = SessionLineageEnvelope::from_json_str(&s.lineage_bridge_json);
            lin.rule_anchors.iter().any(|a| a == "AGENTS.md")
        }),
        "LineageBridge rule_anchors must include AGENTS.md after approval"
    );

    // Verify task topology reflects both proposals (prop1 RevisionRequested, prop2 Approved)
    let updated_task = store
        .get_task(&task.task_id)
        .await
        .expect("get task")
        .expect("exists");
    let props = &updated_task.team_topology.expect("topology").agents_md_proposals;
    assert_eq!(props.len(), 2);
    assert_eq!(props[0].status, PlanDecisionStatus::RevisionRequested);
    assert_eq!(props[1].status, PlanDecisionStatus::Approved);

    // 5. Offline causality guard (`FD-6`): already-decided proposal -> AgentsMdSyncAlreadyDecided
    let world = CausalityWorldSnapshot::from_host_store(store.as_ref())
        .await
        .expect("hydrate world");
    let stale_decided = evaluate_stale_causality(
        &ClientCommand::DecideAgentsMdSync {
            task_id: task.task_id.clone(),
            proposal_id: prop2_id.clone(),
            approved: true,
        },
        &world,
    );
    assert!(matches!(
        stale_decided,
        CausalityVerdict::Stale {
            reason: OfflineSkipReason::AgentsMdSyncAlreadyDecided,
            ..
        }
    ));

    // And once task is cancelled -> TaskTerminal takes precedence!
    tm.handle_command(
        cmd_env(
            host_id,
            "pk-desktop",
            ClientCommand::CancelTask {
                task_id: task.task_id.clone(),
            },
        ),
        1_760_000_025_000,
    )
    .await
    .expect("cancel task");
    let world_terminal = CausalityWorldSnapshot::from_host_store(store.as_ref())
        .await
        .expect("hydrate world after cancel");
    let stale_terminal = evaluate_stale_causality(
        &ClientCommand::DecideAgentsMdSync {
            task_id: task.task_id.clone(),
            proposal_id: prop2_id,
            approved: true,
        },
        &world_terminal,
    );
    assert!(matches!(
        stale_terminal,
        CausalityVerdict::Stale {
            reason: OfflineSkipReason::TaskTerminal,
            ..
        }
    ));

    drop(orch_client);
    orch_mcp.shutdown().await;
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn builtin_flagship_template_preserves_readonly_invariants() {
    let builtins = builtin_team_templates();
    assert_eq!(builtins.len(), 1);
    let flagship = &builtins[0];
    assert_eq!(flagship.bindings.len(), 5);
    for locked in [RoleSlot::Reviewer, RoleSlot::Supervisor] {
        let b = flagship
            .bindings
            .iter()
            .find(|b| b.role == locked)
            .expect("core role");
        assert_eq!(b.permission_level, PermissionLevel::ReadOnly);
    }
}
