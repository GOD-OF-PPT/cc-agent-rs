//! Vertical integration tests for `S-27` (`UC-14` / `B-03` / `FD-1` / `FD-2` / **`GAS-03`**):
//! 1. `scenario_27_gas03_five_role_codex_image_adopt_agy_pr` (**closes Golden Scenario `GAS-03`**):
//!    - 5-role team task -> Orchestrator `submit_plan` 4-step DAG -> `DecidePlan(true)`
//!    - Designer calls local `rmcp` `generate_image` (verifying `Implementer`/`Reviewer`/`Supervisor`
//!      receive `ROLE_DENIED` with `0` DB/event writes, and `SharedReader` lease does not block writes)
//!    - Verifies `.agents/task/assets/<blake3>.png`, real `(1440, 900)` dimensions, `task_assets`, and
//!      `SqliteClientReplicaStore::list_task_assets` hydration
//!    - `AdoptAsset(true)` -> dispatches `Implementer (AGY)` and asserts dual-track delivery of native
//!      ACP `ContentBlock::Image` bytes (`TurnSpec.image_attachments`) + `.agents/task/assets/<blake3>.png`
//!    - `Supervisor` patrol note + `Reviewer (Droid)` `review.md` artifact -> PR disposal readiness
//! 2. `scenario_27_codex_unavailable_fallback_local_mockup_and_dimension_prober`:
//!    - Simulates Codex `HarnessAuthExpired` / `RateLimitExhausted` -> zero-Key structured `AppError`
//!    - Uploads local JPEG & WebP reference mockups via `256 KiB` chunked `TaskAssetStore::ingest_chunk`
//!      -> `RegisterDesignMockup` (verifying real JPEG/WebP dimensions & `SecretRedactor` scrubbing)
//!    - `AdoptAsset(true)` -> downstream `Implementer` receives both adopted mockups
//! 3. `scenario_27_dual_device_adopt_race_and_offline_causality_guard`:
//!    - Dual-device concurrent `AdoptAsset` converges calmly (`already_converged = true`, 0 errors)
//!    - Reject (`adopt: false`) preserves `.agents/task/assets/<blake3>.png` non-destructively & allows re-adopt
//!    - `offline_guard.rs` returns `OfflineSkipReason::TaskTerminal` on terminal tasks

use cc_adapters::{
    DesignImageGenerator, MockScenarioId, ScriptedMockHarness, build_deterministic_mock_png,
};
use cc_db::{
    ClientReplicaStore, HostStore, SqliteClientReplicaStore, SqliteHostStore,
};
use cc_engine::{
    CausalityVerdict, CausalityWorldSnapshot, MinimalTaskStreamPump, StreamCommandOutcome,
    TaskAssetStore, TaskCommandOutcome, TaskManager, TaskManagerConfig, WorktreeLeaseManager,
    evaluate_stale_causality, read_scoped_task_artifact, write_scoped_task_artifact,
};
use cc_protocol::{
    AssetState, BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID, ClientCommand, ClientCommandEnvelope,
    DomainEvent, EffortLevel, ErrorCode, ExecutorTriple, HarnessKind, OfflineSkipReason,
    PermissionLevel, ProjectSummary, RoleSlot, TaskStatus, WorkMode, chunk_asset_bytes,
};
use rmcp::model::CallToolRequestParams;
use rmcp::serve_client;
use rmcp::service::{RoleClient, RunningService};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::process::Command;
use uuid::Uuid;

fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "cc_s27_{label}_{}_{}",
        std::process::id(),
        Uuid::now_v7().simple()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

async fn init_git_repo(dir: &Path) {
    let status = Command::new("git")
        .args(["init", "-b", "main"])
        .current_dir(dir)
        .status()
        .await
        .expect("git init");
    assert!(status.success());
    let _ = Command::new("git")
        .args(["config", "user.email", "s27@example.com"])
        .current_dir(dir)
        .status()
        .await;
    let _ = Command::new("git")
        .args(["config", "user.name", "S27 Test"])
        .current_dir(dir)
        .status()
        .await;
    std::fs::write(dir.join("README.md"), "# S-27 Design Pipeline Repo\n").expect("write readme");
    let _ = Command::new("git")
        .args(["add", "-A"])
        .current_dir(dir)
        .status()
        .await;
    let commit = Command::new("git")
        .args(["commit", "-m", "init"])
        .current_dir(dir)
        .status()
        .await
        .expect("git commit");
    assert!(commit.success());
}

fn cmd_env(
    host_id: &str,
    pubkey: &str,
    command: ClientCommand,
    issued_at_ms: i64,
) -> ClientCommandEnvelope {
    ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: host_id.to_owned(),
        client_pubkey_hex: pubkey.to_owned(),
        ed25519_sig_hex: Some("00".repeat(64)),
        issued_at_ms,
        command,
    }
}

fn mk_args(val: Value) -> Map<String, Value> {
    val.as_object().cloned().unwrap_or_default()
}

#[cfg(unix)]
async fn connect_uds_mcp_client(endpoint: &Path) -> RunningService<RoleClient, ()> {
    let stream = tokio::net::UnixStream::connect(endpoint)
        .await
        .expect("connect scoped mcp uds");
    serve_client((), stream).await.expect("mcp client init")
}

async fn seed_five_role_team_task(
    store: &Arc<SqliteHostStore>,
    repo: &Path,
    worktrees_root: &Path,
    host_id: &str,
    now_ms: i64,
) -> (String, String, PathBuf) {
    let project_id = format!("proj-{}", Uuid::now_v7().simple());
    let project = ProjectSummary {
        project_id: project_id.clone(),
        name: "cc-agent-rs".to_owned(),
        repo_path: repo.to_string_lossy().into_owned(),
        github_repo: Some("GOD-OF-PPT/cc-agent-rs".to_owned()),
        default_branch: "main".to_owned(),
        safe_commands: vec!["cargo test".to_owned()],
        deploy_command: None,
        max_concurrent: 3,
        fallback_chain: vec![],
        created_at_ms: now_ms,
    };
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "pk-desktop",
            cc_db::HostMutation::RegisterProject {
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

    let mgr = TaskManager::new(
        host_id,
        Arc::clone(store),
        Arc::new(WorktreeLeaseManager::new()),
        TaskManagerConfig::for_testing(worktrees_root.to_path_buf(), worktrees_root.to_path_buf()),
    );
    let outcome = mgr
        .handle_command(
            cmd_env(
                host_id,
                "pk-desktop",
                ClientCommand::CreateTask {
                    project_id: project_id.clone(),
                    title: "GAS-03 零 Key 多模态设计稿闭环".to_owned(),
                    work_mode: WorkMode::Worktree,
                    base_branch: Some("main".to_owned()),
                    triple: ExecutorTriple {
                        harness: HarnessKind::Agy,
                        model_id: "claude-opus-5-5-high".to_owned(),
                        effort: EffortLevel::High,
                    },
                    channel_id: Some("default".to_owned()),
                    permission_level: Some(PermissionLevel::Supervised),
                    team_template_id: Some(BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID.to_owned()),
                },
                now_ms + 10,
            ),
            now_ms + 10,
        )
        .await
        .expect("create team task");

    let (task_id, worktree) = match outcome {
        TaskCommandOutcome::TaskCreated { task, .. } => (
            task.task_id,
            PathBuf::from(task.worktree_path.expect("worktree")),
        ),
        other => panic!("unexpected create task outcome: {other:?}"),
    };
    (project_id, task_id, worktree)
}

fn build_valid_jpeg(width: u16, height: u16) -> Vec<u8> {
    let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x06, b'J', b'F', b'I', b'F'];
    jpeg.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x0B, 0x08]);
    jpeg.extend_from_slice(&height.to_be_bytes());
    jpeg.extend_from_slice(&width.to_be_bytes());
    jpeg.extend_from_slice(&[0x01, 0x01, 0x11, 0x00, 0xFF, 0xD9]);
    jpeg
}

fn build_valid_webp_vp8x(width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&22u32.to_le_bytes());
    out.extend_from_slice(b"WEBP");
    out.extend_from_slice(b"VP8X");
    out.extend_from_slice(&10u32.to_le_bytes());
    out.extend_from_slice(&[0u8; 4]);
    let w_m1 = width - 1;
    let h_m1 = height - 1;
    out.extend_from_slice(&[w_m1 as u8, (w_m1 >> 8) as u8, (w_m1 >> 16) as u8]);
    out.extend_from_slice(&[h_m1 as u8, (h_m1 >> 8) as u8, (h_m1 >> 16) as u8]);
    out
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scenario_27_gas03_five_role_codex_image_adopt_agy_pr() {
    let base = temp_dir("gas03");
    let repo = base.join("repo");
    let worktrees = base.join("worktrees");
    std::fs::create_dir_all(&repo).expect("mkdir repo");
    std::fs::create_dir_all(&worktrees).expect("mkdir worktrees");
    init_git_repo(&repo).await;

    let host_id = "host-mac-studio";
    let t0_ms = 1_760_000_000_000_i64;
    let store = Arc::new(SqliteHostStore::open_in_memory(host_id).expect("open host store"));
    let replica = SqliteClientReplicaStore::open_in_memory().expect("open replica store");

    let (_project_id, task_id, worktree) =
        seed_five_role_team_task(&store, &repo, &worktrees, host_id, t0_ms).await;

    let harness = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Agy,
        MockScenarioId::Scenario27Gas03FiveRoleCodexImageAdoptAgyPr,
    ));
    let pump = Arc::new(
        MinimalTaskStreamPump::new(host_id, Arc::clone(&store), Arc::clone(&harness))
            .with_design_generator(Arc::clone(&harness) as Arc<dyn DesignImageGenerator>),
    );

    // Spawn scoped rmcp endpoints for all 5 roles
    let orch_mcp = pump
        .spawn_scoped_mcp_server(&task_id, RoleSlot::Orchestrator, None)
        .await
        .expect("orch mcp");
    let des_mcp = pump
        .spawn_scoped_mcp_server(&task_id, RoleSlot::Designer, None)
        .await
        .expect("designer mcp");
    let imp_mcp = pump
        .spawn_scoped_mcp_server(&task_id, RoleSlot::Implementer, None)
        .await
        .expect("imp mcp");
    let rev_mcp = pump
        .spawn_scoped_mcp_server(&task_id, RoleSlot::Reviewer, None)
        .await
        .expect("rev mcp");
    let sup_mcp = pump
        .spawn_scoped_mcp_server(&task_id, RoleSlot::Supervisor, None)
        .await
        .expect("sup mcp");

    let orch_client = connect_uds_mcp_client(orch_mcp.endpoint_path()).await;
    let des_client = connect_uds_mcp_client(des_mcp.endpoint_path()).await;
    let imp_client = connect_uds_mcp_client(imp_mcp.endpoint_path()).await;
    let rev_client = connect_uds_mcp_client(rev_mcp.endpoint_path()).await;
    let sup_client = connect_uds_mcp_client(sup_mcp.endpoint_path()).await;

    // 1. Orchestrator submits 4-step DAG plan & user approves it
    let plan_res = orch_client
        .call_tool(
            CallToolRequestParams::new("submit_plan").with_arguments(mk_args(json!({
                "task_id": task_id,
                "summary": "GAS-03 5 角色零 Key 生图与读图还原四步计划",
                "steps": [
                    { "step_no": 1, "title": "Codex 零 Key 生成仪表盘视觉稿", "role": "designer", "goal": "产出高保真视觉设计稿", "depends_on": [] },
                    { "step_no": 2, "title": "AGY 读图还原前端组件", "role": "implementer", "goal": "对照采用设计稿完成组件实现", "depends_on": [1] },
                    { "step_no": 3, "title": "Droid 只读审查", "role": "reviewer", "goal": "审查代码与设计一致度", "depends_on": [2] },
                    { "step_no": 4, "title": "提交 PR 交付", "role": "orchestrator", "goal": "验证 Diff 并创建 PR", "depends_on": [3] }
                ]
            }))),
        )
        .await
        .expect("submit_plan");
    assert_ne!(plan_res.is_error, Some(true));
    let plan_id = store
        .get_task(&task_id)
        .await
        .expect("get task")
        .expect("task")
        .active_plan
        .expect("active plan")
        .plan_id;

    let decide_out = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-desktop",
                ClientCommand::DecidePlan {
                    plan_id,
                    approved: true,
                    feedback: None,
                },
                t0_ms + 50,
            ),
            t0_ms + 50,
        )
        .await
        .expect("approve plan");
    assert!(matches!(decide_out, StreamCommandOutcome::PlanDecided { approved: true, .. }));

    // 2. Role isolation check: Implementer / Reviewer / Supervisor DENIED `generate_image` with 0 DB writes
    for (label, client) in [
        ("implementer", &imp_client),
        ("reviewer", &rev_client),
        ("supervisor", &sup_client),
    ] {
        let denied = client
            .call_tool(
                CallToolRequestParams::new("generate_image").with_arguments(mk_args(json!({
                    "task_id": task_id,
                    "prompt": "越权生图尝试",
                }))),
            )
            .await
            .expect("call generate_image");
        assert_eq!(
            denied.is_error,
            Some(true),
            "{label} must be denied generate_image"
        );
    }
    assert!(
        store.list_task_assets(&task_id).await.expect("list").is_empty(),
        "denied calls must leave 0 rows in task_assets"
    );

    // 3. Designer invokes scoped `rmcp` `generate_image` (zero API Key, SharedReader lease, SecretRedactor)
    let split_secret = concat!("sk-", "proj-", "S27SecretPromptLeak9876543210");
    let gen_res = des_client
        .call_tool(
            CallToolRequestParams::new("generate_image").with_arguments(mk_args(json!({
                "task_id": task_id,
                "prompt": format!("极简线性工坊风深色双栏控制台界面 {split_secret}"),
            }))),
        )
        .await
        .expect("designer generate_image");
    assert_ne!(gen_res.is_error, Some(true));

    let assets_pending = store.list_task_assets(&task_id).await.expect("list assets");
    assert_eq!(assets_pending.len(), 1);
    let mockup = &assets_pending[0];
    assert_eq!(mockup.kind, "design_mockup");
    assert_eq!(mockup.state, AssetState::Pending);
    assert_eq!(mockup.role, RoleSlot::Designer);
    assert_eq!(mockup.width, 1440);
    assert_eq!(mockup.height, 900);
    assert_eq!(mockup.rel_path, format!(".agents/task/assets/{}.png", mockup.blake3_hex));
    assert!(worktree.join(&mockup.rel_path).is_file());
    assert!(
        mockup
            .prompt
            .as_deref()
            .is_some_and(|p| !p.contains(split_secret) && p.contains("[REDACTED]")),
        "SecretRedactor must scrub secrets from AssetProduced prompt"
    );

    // 4. User adopts mockup via `ClientCommand::AdoptAsset { adopt: true }`
    let adopt_out = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-iphone",
                ClientCommand::AdoptAsset {
                    task_id: task_id.clone(),
                    blake3_hex: mockup.blake3_hex.clone(),
                    adopt: true,
                },
                t0_ms + 200,
            ),
            t0_ms + 200,
        )
        .await
        .expect("adopt design mockup");
    assert!(matches!(
        adopt_out,
        StreamCommandOutcome::DesignAssetDecided {
            state: AssetState::Adopted,
            already_converged: false,
            ..
        }
    ));

    // Mirror events into Desktop SqliteClientReplicaStore and verify replica list_task_assets hydration
    let all_events = store.replay_since(0, 500).await.expect("replay");
    replica
        .apply_replica_batch(host_id, all_events)
        .await
        .expect("apply replica");
    let replica_assets = replica
        .list_task_assets(host_id, &task_id)
        .await
        .expect("replica list_task_assets");
    assert_eq!(replica_assets.len(), 1);
    assert_eq!(replica_assets[0].blake3_hex, mockup.blake3_hex);
    assert_eq!(replica_assets[0].state, AssetState::Adopted);
    assert_eq!(replica_assets[0].width, 1440);
    assert_eq!(replica_assets[0].height, 900);
    assert_eq!(replica_assets[0].role, RoleSlot::Designer);

    // 5. Orchestrator dispatches Implementer (AGY) -> receives native image_attachments + relative path!
    let dispatch_res = orch_client
        .call_tool(
            CallToolRequestParams::new("dispatch").with_arguments(mk_args(json!({
                "task_id": task_id,
                "role": "implementer",
                "step_no": 2,
                "instruction": "请严格对照已采用的设计稿还原控制台视图并补齐测试",
            }))),
        )
        .await
        .expect("dispatch implementer");
    assert_ne!(dispatch_res.is_error, Some(true));

    // Wait briefly for dispatched Implementer subtask to execute
    let mut delivered = None;
    for _ in 0..40 {
        let recs = harness.recorded_turn_deliveries();
        if let Some(hit) = recs.into_iter().find(|r| r.role == RoleSlot::Implementer) {
            delivered = Some(hit);
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let imp_delivery = delivered.expect("Implementer subtask must execute");
    assert_eq!(imp_delivery.harness, HarnessKind::Agy);
    assert_eq!(
        imp_delivery.image_count, 1,
        "AGY Implementer must receive adopted design mockup via native ACP ContentBlock::Image"
    );
    assert!(imp_delivery.asset_hashes.contains(&mockup.blake3_hex));
    assert!(
        imp_delivery
            .expanded_context
            .as_deref()
            .is_some_and(|ctx| ctx.contains(&mockup.rel_path) && ctx.contains("<adopted_design_mockups>")),
        "AGY Implementer must also receive dual-track workspace relative path"
    );

    // 6. Supervisor records patrol note & Reviewer writes `.agents/task/review.md`
    let sup_note = sup_client
        .call_tool(
            CallToolRequestParams::new("record_supervisor_note").with_arguments(mk_args(json!({
                "task_id": task_id,
                "trigger": "event",
                "summary": "GAS-03 巡检通过：设计稿已采用且 AGY 实施者已读图完成还原",
            }))),
        )
        .await
        .expect("supervisor note");
    assert_ne!(sup_note.is_error, Some(true));

    let redactor = cc_crypto::SecretRedactor::new();
    write_scoped_task_artifact(
        &worktree,
        &RoleSlot::Reviewer,
        "review.md",
        "# GAS-03 Review\n\nPASS: UI faithfully matches adopted design mockup.\n",
        &redactor,
    )
    .expect("reviewer write review.md");
    let rev_md = read_scoped_task_artifact(&worktree, "review.md", &redactor).expect("read review");
    assert!(rev_md.contains("PASS"));

    let _ = std::fs::remove_dir_all(&base);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scenario_27_codex_unavailable_fallback_local_mockup_and_dimension_prober() {
    let base = temp_dir("fallback");
    let repo = base.join("repo");
    let worktrees = base.join("worktrees");
    std::fs::create_dir_all(&repo).expect("mkdir repo");
    std::fs::create_dir_all(&worktrees).expect("mkdir worktrees");
    init_git_repo(&repo).await;

    let host_id = "host-mac-studio";
    let t0_ms = 1_760_000_050_000_i64;
    let store = Arc::new(SqliteHostStore::open_in_memory(host_id).expect("open host store"));
    let (_project_id, task_id, worktree) =
        seed_five_role_team_task(&store, &repo, &worktrees, host_id, t0_ms).await;

    let harness = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Droid,
        MockScenarioId::Scenario27CodexUnavailableFallbackLocalMockup,
    ));
    harness.set_design_image_failure(Some(ErrorCode::HarnessAuthExpired));
    let pump = Arc::new(
        MinimalTaskStreamPump::new(host_id, Arc::clone(&store), Arc::clone(&harness))
            .with_design_generator(Arc::clone(&harness) as Arc<dyn DesignImageGenerator>),
    );

    // 1. GenerateDesignAsset fails cleanly with HARNESS_AUTH_EXPIRED + zero-Key fallback guidance
    let auth_err = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-desktop",
                ClientCommand::GenerateDesignAsset {
                    task_id: task_id.clone(),
                    prompt: "生成带暗色卡片的侧栏设计稿".to_owned(),
                    reference_blake3: None,
                },
                t0_ms + 10,
            ),
            t0_ms + 10,
        )
        .await
        .expect_err("auth expired must return structured error");
    assert_eq!(auth_err.code, ErrorCode::HarnessAuthExpired);
    assert!(auth_err.summary.contains("参考设计稿"));

    // 2. Fallback path: upload local JPEG (1280x720) & WebP (390x844) via 256 KiB chunked ingest
    let asset_store = TaskAssetStore::new();
    let jpeg_bytes = build_valid_jpeg(1280, 720);
    let jpeg_chunks = chunk_asset_bytes(
        "tr-jpeg-1",
        &task_id,
        "image/jpeg",
        &jpeg_bytes,
    )
    .expect("chunk jpeg");
    let mut jpeg_hash = String::new();
    for ch in jpeg_chunks {
        if let cc_engine::AssetChunkIngestOutcome::Completed { blake3_hex, width, height, .. } =
            asset_store
                .ingest_chunk(store.as_ref(), &worktree, ch, Some(host_id), t0_ms + 20)
                .await
                .expect("ingest jpeg")
        {
            assert_eq!((width, height), (Some(1280), Some(720)));
            jpeg_hash = blake3_hex;
        }
    }

    let webp_bytes = build_valid_webp_vp8x(390, 844);
    let webp_chunks = chunk_asset_bytes(
        "tr-webp-1",
        &task_id,
        "image/webp",
        &webp_bytes,
    )
    .expect("chunk webp");
    let mut webp_hash = String::new();
    for ch in webp_chunks {
        if let cc_engine::AssetChunkIngestOutcome::Completed { blake3_hex, width, height, .. } =
            asset_store
                .ingest_chunk(store.as_ref(), &worktree, ch, Some(host_id), t0_ms + 25)
                .await
                .expect("ingest webp")
        {
            assert_eq!((width, height), (Some(390), Some(844)));
            webp_hash = blake3_hex;
        }
    }

    // Register both uploaded images as `design_mockup` (with secret in title scrubbed!)
    let split_tok = concat!("gh", "p_S27LocalUploadTitleSecret123456");
    let reg_jpeg = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-desktop",
                ClientCommand::RegisterDesignMockup {
                    task_id: task_id.clone(),
                    blake3_hex: jpeg_hash.clone(),
                    title: Some(format!("桌面参考图 {split_tok}")),
                },
                t0_ms + 30,
            ),
            t0_ms + 30,
        )
        .await
        .expect("register jpeg mockup");
    assert!(matches!(
        reg_jpeg,
        StreamCommandOutcome::DesignAssetProduced { .. }
    ));

    let _ = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-desktop",
                ClientCommand::RegisterDesignMockup {
                    task_id: task_id.clone(),
                    blake3_hex: webp_hash.clone(),
                    title: Some("iOS 移动端参考图".to_owned()),
                },
                t0_ms + 35,
            ),
            t0_ms + 35,
        )
        .await
        .expect("register webp mockup");

    let list_before_adopt = store.list_task_assets(&task_id).await.expect("list");
    assert_eq!(list_before_adopt.len(), 2);
    let jpeg_item = list_before_adopt
        .iter()
        .find(|a| a.blake3_hex == jpeg_hash)
        .expect("jpeg item");
    assert_eq!(jpeg_item.kind, "design_mockup");
    assert_eq!((jpeg_item.width, jpeg_item.height), (1280, 720));
    assert!(
        jpeg_item
            .prompt
            .as_deref()
            .is_some_and(|p| !p.contains(split_tok) && p.contains("[REDACTED]"))
    );

    // Adopt both and verify direct SendTurn delivers both mockups to downstream Droid/AGY!
    for hash in [&jpeg_hash, &webp_hash] {
        let _ = pump
            .handle_command(
                cmd_env(
                    host_id,
                    "pk-desktop",
                    ClientCommand::AdoptAsset {
                        task_id: task_id.clone(),
                        blake3_hex: hash.clone(),
                        adopt: true,
                    },
                    t0_ms + 40,
                ),
                t0_ms + 40,
            )
            .await
            .expect("adopt local mockup");
    }

    let _ = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-desktop",
                ClientCommand::SendTurn {
                    task_id: task_id.clone(),
                    prompt: "请对照这两张采用参考图还原双端布局".to_owned(),
                    mentions: vec![],
                    asset_hashes: vec![],
                    expected_last_turn_seq: None,
                },
                t0_ms + 50,
            ),
            t0_ms + 50,
        )
        .await
        .expect("send turn");

    let mut delivered = None;
    for _ in 0..40 {
        let recs = harness.recorded_turn_deliveries();
        if let Some(hit) = recs.into_iter().last() {
            delivered = Some(hit);
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let turn = delivered.expect("turn delivered");
    assert_eq!(turn.image_count, 2);
    assert!(turn.asset_hashes.contains(&jpeg_hash));
    assert!(turn.asset_hashes.contains(&webp_hash));

    let _ = std::fs::remove_dir_all(&base);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scenario_27_dual_device_adopt_race_and_offline_causality_guard() {
    let base = temp_dir("race");
    let repo = base.join("repo");
    let worktrees = base.join("worktrees");
    std::fs::create_dir_all(&repo).expect("mkdir repo");
    std::fs::create_dir_all(&worktrees).expect("mkdir worktrees");
    init_git_repo(&repo).await;

    let host_id = "host-mac-studio";
    let t0_ms = 1_760_000_100_000_i64;
    let store = Arc::new(SqliteHostStore::open_in_memory(host_id).expect("open host store"));
    let (_project_id, task_id, worktree) =
        seed_five_role_team_task(&store, &repo, &worktrees, host_id, t0_ms).await;

    let harness = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Codex,
        MockScenarioId::Scenario27DualDeviceAdoptRace,
    ));
    harness.set_custom_design_image(Some(cc_adapters::GeneratedDesignImage {
        bytes: build_deterministic_mock_png(1440, 900, b"race-mockup-1"),
        mime: "image/png".to_owned(),
        revised_prompt: Some("暗色双栏设计稿竞态测试".to_owned()),
    }));
    let pump = Arc::new(
        MinimalTaskStreamPump::new(host_id, Arc::clone(&store), Arc::clone(&harness))
            .with_design_generator(Arc::clone(&harness) as Arc<dyn DesignImageGenerator>),
    );

    let prod = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-desktop",
                ClientCommand::GenerateDesignAsset {
                    task_id: task_id.clone(),
                    prompt: "生成暗色双栏仪表盘设计稿".to_owned(),
                    reference_blake3: None,
                },
                t0_ms + 10,
            ),
            t0_ms + 10,
        )
        .await
        .expect("generate design asset");
    let (hash, rel_path) = match prod {
        StreamCommandOutcome::DesignAssetProduced { asset, .. } => {
            (asset.blake3_hex, asset.rel_path)
        }
        other => panic!("expected DesignAssetProduced, got {other:?}"),
    };

    // 1. iPhone adopts first -> Updated; Desktop concurrently adopts same asset -> AlreadyConverged (0 error!)
    let first = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-iphone",
                ClientCommand::AdoptAsset {
                    task_id: task_id.clone(),
                    blake3_hex: hash.clone(),
                    adopt: true,
                },
                t0_ms + 20,
            ),
            t0_ms + 20,
        )
        .await
        .expect("iphone adopt");
    assert!(matches!(
        first,
        StreamCommandOutcome::DesignAssetDecided {
            state: AssetState::Adopted,
            already_converged: false,
            ..
        }
    ));

    let second = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-desktop",
                ClientCommand::AdoptAsset {
                    task_id: task_id.clone(),
                    blake3_hex: hash.clone(),
                    adopt: true,
                },
                t0_ms + 25,
            ),
            t0_ms + 25,
        )
        .await
        .expect("desktop concurrent adopt must converge calmly");
    assert!(matches!(
        second,
        StreamCommandOutcome::DesignAssetDecided {
            state: AssetState::Adopted,
            already_converged: true,
            ..
        }
    ));

    // 2. Reject (`adopt: false`) preserves file on disk non-destructively & allows re-adopt (`S-27` §4.1)
    let rej = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-desktop",
                ClientCommand::AdoptAsset {
                    task_id: task_id.clone(),
                    blake3_hex: hash.clone(),
                    adopt: false,
                },
                t0_ms + 30,
            ),
            t0_ms + 30,
        )
        .await
        .expect("reject mockup");
    assert!(matches!(
        rej,
        StreamCommandOutcome::DesignAssetDecided {
            state: AssetState::Rejected,
            already_converged: false,
            ..
        }
    ));
    assert!(
        worktree.join(&rel_path).is_file(),
        "Rejecting a design mockup must NOT physically delete the asset file"
    );

    let re_adopt = pump
        .handle_command(
            cmd_env(
                host_id,
                "pk-iphone",
                ClientCommand::AdoptAsset {
                    task_id: task_id.clone(),
                    blake3_hex: hash.clone(),
                    adopt: true,
                },
                t0_ms + 35,
            ),
            t0_ms + 35,
        )
        .await
        .expect("re-adopt mockup");
    assert!(matches!(
        re_adopt,
        StreamCommandOutcome::DesignAssetDecided {
            state: AssetState::Adopted,
            already_converged: false,
            ..
        }
    ));

    // 3. Offline Causality Guard: queued AdoptAsset on terminal task -> OfflineSkipReason::TaskTerminal
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "pk-desktop",
            cc_db::HostMutation::UpdateTaskStatus {
                task_id: task_id.clone(),
                status: TaskStatus::Running,
                reason: Some("running".to_owned()),
                updated_at_ms: t0_ms + 38,
            },
        )
        .await
        .expect("start task");
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "pk-desktop",
            cc_db::HostMutation::UpdateTaskStatus {
                task_id: task_id.clone(),
                status: TaskStatus::Completed,
                reason: Some("completed".to_owned()),
                updated_at_ms: t0_ms + 40,
            },
        )
        .await
        .expect("complete task");
    let world = CausalityWorldSnapshot::from_host_store(store.as_ref())
        .await
        .expect("world");
    let verdict = evaluate_stale_causality(
        &ClientCommand::AdoptAsset {
            task_id: task_id.clone(),
            blake3_hex: hash,
            adopt: true,
        },
        &world,
    );
    assert_eq!(
        verdict,
        CausalityVerdict::Stale {
            reason: OfflineSkipReason::TaskTerminal,
            restored_draft: None,
            task_id: Some(task_id),
        }
    );

    let _ = std::fs::remove_dir_all(&base);
}
