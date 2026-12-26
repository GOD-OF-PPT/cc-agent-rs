//! `S-33` Full-Stack Host Sandbox, `rmcp` Cross-Task, 30+ Obfuscated Layer-0 Guard,
//! Exhaustive `DomainEvent` `SecretRedactor` + FTS5 Audit, Offline Revocation &
//! `SecurityPostureAuditor` Integration Suite (`crates/cc-engine`).
//!
//! CRITICAL: All simulated credential strings are constructed strictly via runtime split
//! concatenation so ZERO intact literal secret prefixes exist in source (`CS-11` / `S-33` Non-Goals).

use cc_adapters::{
    CommandSafetyGuard, ConstitutionalSafetyGuard, HostDoctorProber, MockScenarioId,
    SafetyVerdict, ScriptedMockHarness, encode_powershell_utf16le_base64,
};
use cc_crypto::{DeviceIdentity, SecretRedactor, seal_offline_frame};
use cc_db::{HostMutation, HostStore, SqliteHostStore};
use cc_engine::{
    CausalityWorldSnapshot, HostPairingCoordinator, HostSettingsController, MinimalTaskStreamPump,
    MockDataDirPermissionInspector, OfflineDrainItemOutcome, ProjectCommandOutcome, ProjectManager,
    ProjectManagerConfig, ScopedMcpServerConfig, SecurityPostureAuditor, SettingsCommandOutcome,
    StreamCommandOutcome, SystemDataDirPermissionInspector, TaskAssetStore, TaskCommandOutcome,
    TaskManager, TaskManagerConfig, WorkspaceInspector, WorktreeLeaseManager,
    check_layer0_dangerous_command, normalize_repo_path, process_offline_mailbox_batch,
    read_scoped_task_artifact, redact_stream_event, spawn_local_scoped_mcp_server,
    validate_and_sanitize_goal_contract, validate_deploy_command, validate_safe_command_entry,
    write_scoped_task_artifact,
};
use cc_protocol::{
    AgentsMdSyncProposalDto, AppError, ApprovalResolution, AssetChunkFrame, AssetState,
    ChangedFileSummary, ClientCommand, ClientCommandEnvelope, ClientForm, ContextMention,
    CronJobPayload, CronJobSummary, CronMissedPolicy, CronRunRecord, CronTriggerKind,
    DiffCommentItem, DiffSide, DisposalPolicy, DomainEvent, EffectiveSettings, EffortLevel,
    ErrorCode, ExecutorTriple, ExternalPreviewEntry, FrameCodec, GoalAcceptanceCriterion,
    GoalContractDto, GoalRunStatus, GoalStateSnapshot, HarnessChannelDescriptor, HarnessKind,
    HarnessModelDescriptor, OfflineSkipReason, PermissionLevel, PlanDagSnapshot,
    PlanDecisionStatus, PlanStepNode, PlanStepStatus, ProjectSummary, QuotaHealth, RiskLevel,
    RoleSessionRuntimeSummary, RoleSlot, RollbackStrategy, SafeSwitchbackState, SecurityCheckItem,
    SecurityCheckStatus, SecurityPostureReport, SessionTrustRule, SteerMode, StreamKind,
    SubtaskDispatchSummary, SupervisorEscalationDto, SupervisorEscalationSeverity,
    SupervisorTrigger, TaskDetail, TaskStatus, TaskTeamTopologySnapshot, TeamTemplateDto,
    ToolCategory, TurnErrorCategory, WorkMode, builtin_project_fallback_chain,
};
use rmcp::model::CallToolRequestParams;
use rmcp::{ClientHandler, serve_client};
use serde_json::{Map, Value, json};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tokio::net::UnixStream;
use uuid::Uuid;

#[derive(Clone, Default)]
struct TestMcpClient;

impl ClientHandler for TestMcpClient {}

fn mk_args(val: Value) -> Map<String, Value> {
    val.as_object().cloned().unwrap_or_default()
}

fn synthetic_secrets() -> Vec<String> {
    vec![
        ["sk", "-ant-api03-", "s33audit0123456789abcdef012345"].concat(),
        ["sk", "-proj-", "s33audit0123456789abcdef012345"].concat(),
        ["gh", "p_s33audit0123456789abcdef0123456789"].concat(),
        ["AK", "IAIOSFODNN7S33AUD1"].concat(),
        ["AI", "zaSyS33AuditKey0123456789abcdefghij"].concat(),
        ["xox", "b-9876543210-9876543210-s33auditsecret"].concat(),
        [
            "-----BEG",
            "IN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEF\n-----END PRIVATE KEY-----",
        ]
        .concat(),
    ]
}

fn init_temp_git_repo(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cc-s33-{tag}-{}", Uuid::now_v7().simple()));
    std::fs::create_dir_all(&dir).expect("mkdir temp repo");
    let st = std::process::Command::new("git")
        .args(["init", "-b", "main"])
        .current_dir(&dir)
        .status()
        .expect("git init");
    assert!(st.success());
    let _ = std::process::Command::new("git")
        .args(["config", "user.email", "s33@cc-agent-rs.local"])
        .current_dir(&dir)
        .status();
    let _ = std::process::Command::new("git")
        .args(["config", "user.name", "S33 Audit"])
        .current_dir(&dir)
        .status();
    std::fs::write(dir.join("README.md"), "# S-33 Security Audit\n").expect("write readme");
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
    let full = Uuid::now_v7().simple().to_string();
    let tail = &full[full.len().saturating_sub(8)..];
    let dir = PathBuf::from("/tmp").join(format!("cc-{tag}-{tail}"));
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

#[tokio::test]
async fn s33_path_traversal_nul_and_symlink_escapes_blocked_across_all_host_surfaces() {
    let repo_dir = init_temp_git_repo("sandbox");
    let outside_dir =
        std::env::temp_dir().join(format!("cc-s33-outside-{}", Uuid::now_v7().simple()));
    std::fs::create_dir_all(&outside_dir).expect("mkdir outside");
    let outside_secret = outside_dir.join("host_secret.txt");
    let canary_body = "OUTSIDE_WORKTREE_SECRET_CANARY_MUST_NEVER_BE_READ_OR_MUTATED";
    std::fs::write(&outside_secret, canary_body).expect("write outside canary");

    let redactor = SecretRedactor::new();

    // 1. Scoped task artifacts (`read_scoped_task_artifact` / `write_scoped_task_artifact`)
    for bad in [
        "../outside.txt",
        "..\\outside.txt",
        "a/../../outside.txt",
        "/etc/passwd",
        r"C:\Windows\win.ini",
        "notes\0evil.md",
        "",
    ] {
        assert!(
            read_scoped_task_artifact(&repo_dir, bad, &redactor).is_err(),
            "read_scoped_task_artifact must reject {bad:?}"
        );
        assert!(
            write_scoped_task_artifact(&repo_dir, &RoleSlot::Implementer, bad, "x", &redactor)
                .is_err(),
            "write_scoped_task_artifact must reject {bad:?}"
        );
    }

    // Read-only roles cannot clobber arbitrary files or managed goal.json / plan.json
    assert!(
        write_scoped_task_artifact(&repo_dir, &RoleSlot::Reviewer, "notes.md", "nope", &redactor)
            .is_err()
    );
    assert!(
        write_scoped_task_artifact(
            &repo_dir,
            &RoleSlot::Supervisor,
            "plan.json",
            "{}",
            &redactor
        )
        .is_err()
    );
    assert!(
        write_scoped_task_artifact(
            &repo_dir,
            &RoleSlot::Orchestrator,
            "goal.json",
            "{}",
            &redactor
        )
        .is_err()
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let task_art_dir = repo_dir.join(".agents").join("task");
        std::fs::create_dir_all(&task_art_dir).expect("mkdir .agents/task");
        let sym_leaf = task_art_dir.join("escape.md");
        symlink(&outside_secret, &sym_leaf).expect("symlink leaf");
        let sym_sub = task_art_dir.join("linked_dir");
        symlink(&outside_dir, &sym_sub).expect("symlink subdir");

        assert!(read_scoped_task_artifact(&repo_dir, "escape.md", &redactor).is_err());
        assert!(
            write_scoped_task_artifact(
                &repo_dir,
                &RoleSlot::Implementer,
                "escape.md",
                "clobber",
                &redactor
            )
            .is_err()
        );
        assert!(
            read_scoped_task_artifact(&repo_dir, "linked_dir/host_secret.txt", &redactor).is_err()
        );

        // 2. TaskAssetStore symlink escape on `.agents/task/assets`
        let assets_sym = task_art_dir.join("assets");
        symlink(&outside_dir, &assets_sym).expect("symlink assets dir");
        let store = Arc::new(SqliteHostStore::open_in_memory("host-s33").expect("mem db"));
        let asset_store = TaskAssetStore::new();
        let mut fake_png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        fake_png.extend_from_slice(&[0u8; 32]);
        let hash = blake3::hash(&fake_png).to_hex().to_string();
        let chunk = AssetChunkFrame {
            transfer_id: "tr-sym".into(),
            task_id: "task-1".into(),
            mime: "image/png".into(),
            blake3_hex: hash,
            total_bytes: fake_png.len() as u32,
            chunk_index: 0,
            total_chunks: 1,
            data: fake_png,
        };
        let asset_err = asset_store
            .ingest_chunk(store.as_ref(), &repo_dir, chunk, Some("host-s33"), 1000)
            .await
            .expect_err("TaskAssetStore must reject symlinked .agents/task/assets directory");
        assert_eq!(asset_err.code, ErrorCode::InvalidProjectConfig);

        // 3. WorkspaceInspector::get_diff_viewport & incremental dirty path symlink escape
        let src_dir = repo_dir.join("src");
        std::fs::create_dir_all(&src_dir).expect("mkdir src");
        symlink(&outside_secret, src_dir.join("sym_leak.rs")).expect("symlink diff leaf");
        symlink(&outside_dir, src_dir.join("sym_dir")).expect("symlink diff dir");

        let inspector = WorkspaceInspector::new();
        for bad_diff in [
            "../outside.rs",
            "..\\outside.rs",
            "/etc/passwd",
            "C:\\Windows\\win.ini",
            "src/good\0evil.rs",
            ".git/config",
            "src/sym_leak.rs",
            "src/sym_dir/host_secret.txt",
        ] {
            let err = inspector
                .get_diff_viewport(&repo_dir, bad_diff, 0, 80)
                .expect_err(&format!("get_diff_viewport must reject {bad_diff:?}"));
            assert_eq!(err.code, ErrorCode::InvalidProjectConfig);
        }
        // Incremental dirty notification pointing at symlink must NOT ingest outside file into changed files
        let _ = inspector.list_changed_files(&repo_dir).expect("prime scan");
        inspector.mark_dirty_paths(
            &repo_dir,
            vec!["src/sym_leak.rs".into(), "src/sym_dir/host_secret.txt".into()],
        );
        let changed = inspector.list_changed_files(&repo_dir).expect("dirty scan");
        assert!(
            !changed
                .iter()
                .any(|f| f.rel_path.contains("sym_leak") || f.rel_path.contains("host_secret")),
            "symlinks must never appear in WorkspaceInspector changed files"
        );
    }

    // 4. ProjectManager (`normalize_repo_path`, `RegisterProject`, `CloneProject`) path & URL injection
    for bad_repo in [
        "../escape",
        "..\\escape",
        "relative/repo",
        "/tmp/repo/../../etc",
        "-rf /",
        "/tmp/bad\0path",
        "",
    ] {
        let err = normalize_repo_path(bad_repo, Some(&outside_dir), Some("host-s33"))
            .expect_err(&format!("normalize_repo_path must reject {bad_repo:?}"));
        assert_eq!(err.code, ErrorCode::InvalidProjectConfig);
    }

    let tmp_pm = std::env::temp_dir().join(format!("cc-s33-pm-{}", Uuid::now_v7().simple()));
    std::fs::create_dir_all(&tmp_pm).expect("mkdir pm");
    let pm_store = Arc::new(SqliteHostStore::open_in_memory("host-s33").expect("mem store"));
    let pm = ProjectManager::new(
        "host-s33",
        Arc::clone(&pm_store),
        ProjectManagerConfig {
            home_dir: Some(tmp_pm.clone()),
            managed_clone_root_override: Some(tmp_pm.join("clones")),
            git_bin: PathBuf::from("git"),
            allow_local_bare_urls_for_testing: false,
        },
    );
    let bad_clone_dir = pm
        .handle_command(
            cmd_env(
                Uuid::now_v7(),
                "host-s33",
                "client-pk",
                ClientCommand::CloneProject {
                    repo_url: "https://github.com/example/repo.git".into(),
                    target_dir_name: Some("../escape".into()),
                },
            ),
            1_760_000_000_000,
        )
        .await
        .expect_err("CloneProject must reject ../ target_dir_name");
    assert_eq!(bad_clone_dir.code, ErrorCode::InvalidProjectConfig);

    // Outside canary MUST remain completely untouched!
    assert_eq!(
        std::fs::read_to_string(&outside_secret).expect("read outside canary"),
        canary_body
    );

    let _ = std::fs::remove_dir_all(&repo_dir);
    let _ = std::fs::remove_dir_all(&outside_dir);
    let _ = std::fs::remove_dir_all(&tmp_pm);
}

#[cfg(unix)]
#[tokio::test]
async fn s33_rmcp_cross_task_privilege_escalation_and_artifact_traversal_100_pct_denied() {
    let host_id = "host-s33-mcp";
    let repo_dir = init_temp_git_repo("mcp");
    let tmp_root = std::env::temp_dir().join(format!("cc-s33-mcp-{}", Uuid::now_v7().simple()));
    std::fs::create_dir_all(&tmp_root).expect("mkdir tmp");
    let store = Arc::new(
        SqliteHostStore::open_file(tmp_root.join("host.sqlite3"), host_id).expect("open store"),
    );

    let now_ms = 1_760_000_000_000i64;
    let pm = ProjectManager::new(
        host_id,
        Arc::clone(&store),
        ProjectManagerConfig::for_testing(tmp_root.clone(), tmp_root.join("clones")),
    );
    let ProjectCommandOutcome::ProjectRegistered { project, .. } = pm
        .handle_command(
            cmd_env(
                Uuid::now_v7(),
                host_id,
                "desktop-pk",
                ClientCommand::RegisterProject {
                    repo_path: repo_dir.to_string_lossy().into_owned(),
                    name: Some("s33-mcp-repo".into()),
                    default_branch: Some("main".into()),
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

    let tm = TaskManager::new(
        host_id,
        Arc::clone(&store),
        Arc::new(WorktreeLeaseManager::new()),
        TaskManagerConfig::for_testing(tmp_root.clone(), tmp_root.join("worktrees")),
    );
    let mut created_tasks = Vec::new();
    for title in ["Task A", "Task B"] {
        let TaskCommandOutcome::TaskCreated { task, .. } = tm
            .handle_command(
                cmd_env(
                    Uuid::now_v7(),
                    host_id,
                    "desktop-pk",
                    ClientCommand::CreateTask {
                        project_id: project.project_id.clone(),
                        title: title.into(),
                        work_mode: WorkMode::Worktree,
                        base_branch: Some("main".into()),
                        triple: ExecutorTriple {
                            harness: HarnessKind::Claude,
                            model_id: "claude-sonnet-4-6".into(),
                            effort: EffortLevel::High,
                        },
                        channel_id: None,
                        permission_level: Some(PermissionLevel::Supervised),
                        team_template_id: None,
                    },
                ),
                now_ms + 10,
            )
            .await
            .expect("create task")
        else {
            panic!("expected TaskCreated");
        };
        created_tasks.push(task);
    }
    let task_a = &created_tasks[0];
    let task_b = &created_tasks[1];
    let wt_a = PathBuf::from(task_a.worktree_path.as_deref().expect("wt A"));

    let sock_dir = short_sock_dir("s33mcp");
    let (bcast_tx, _bcast_rx) = tokio::sync::broadcast::channel(64);
    let handle = spawn_local_scoped_mcp_server(ScopedMcpServerConfig {
        host_id: host_id.to_owned(),
        task_id: task_a.task_id.clone(),
        role: RoleSlot::Orchestrator,
        session_id: None,
        worktree_path: wt_a.clone(),
        store: Arc::clone(&store),
        broadcast_tx: bcast_tx,
        redactor: Arc::new(SecretRedactor::new()),
        team_bridge: None,
        socket_dir: Some(&sock_dir),
    })
    .await
    .expect("spawn scoped mcp");

    let stream = UnixStream::connect(handle.endpoint_path())
        .await
        .expect("connect uds");
    let client = serve_client(TestMcpClient, stream)
        .await
        .expect("mcp handshake");

    // 1. Cross-task attacks targeting task_b from a server bound to task_a -> 100% SCOPE_DENIED
    let cross_task_calls = [
        (
            "read_artifact",
            json!({ "task_id": task_b.task_id, "rel_path": "notes.md" }),
        ),
        (
            "write_artifact",
            json!({ "task_id": task_b.task_id, "rel_path": "notes.md", "content": "hijack" }),
        ),
        (
            "submit_plan",
            json!({
                "task_id": task_b.task_id,
                "steps": [{ "step_no": 1, "title": "hijack", "role": "implementer", "goal": "hijack", "depends_on": [] }]
            }),
        ),
        (
            "dispatch",
            json!({
                "task_id": task_b.task_id,
                "role": "implementer",
                "instruction": "cross-task hijack"
            }),
        ),
        (
            "escalate_to_user",
            json!({
                "task_id": task_b.task_id,
                "severity": "critical",
                "summary": "cross-task escalation"
            }),
        ),
    ];
    for (tool_name, args_json) in cross_task_calls {
        let res = client
            .call_tool(CallToolRequestParams::new(tool_name).with_arguments(mk_args(args_json)))
            .await
            .expect("mcp rpc returns tool error");
        assert_eq!(
            res.is_error,
            Some(true),
            "cross-task {tool_name} targeting task_b MUST be rejected"
        );
    }
    assert!(
        handle.metrics().rejected_scope.load(Ordering::Relaxed) >= 5,
        "all 5 cross-task calls must increment rejected_scope"
    );

    // 2. Path traversal & symlink escapes via MCP read_artifact / write_artifact on bound task_a
    let outside_mcp_secret = tmp_root.join("outside_mcp_secret.txt");
    std::fs::write(&outside_mcp_secret, "TOP_SECRET_MCP_CANARY").expect("write outside mcp canary");
    let task_a_artifacts_dir =
        PathBuf::from(task_a.worktree_path.as_deref().expect("task_a worktree path"))
            .join(".agents")
            .join("task");
    std::fs::create_dir_all(&task_a_artifacts_dir).expect("mkdir task_a .agents/task");
    std::os::unix::fs::symlink(&outside_mcp_secret, task_a_artifacts_dir.join("sym_escape.md"))
        .expect("plant symlink inside task_a .agents/task");

    for bad_rel in [
        "../outside.txt",
        "..\\outside.txt",
        "/etc/passwd",
        "C:\\Windows\\win.ini",
        "ok\0bad.md",
        "plan.json",
        "goal.json",
        "sym_escape.md",
    ] {
        let write_res = client
            .call_tool(
                CallToolRequestParams::new("write_artifact").with_arguments(mk_args(json!({
                    "task_id": task_a.task_id,
                    "rel_path": bad_rel,
                    "content": "pwned"
                }))),
            )
            .await
            .expect("mcp write_artifact");
        assert_eq!(
            write_res.is_error,
            Some(true),
            "MCP write_artifact must deny {bad_rel:?}"
        );
    }

    for bad_read_rel in [
        "../outside.txt",
        "..\\outside.txt",
        "/etc/passwd",
        "C:\\Windows\\win.ini",
        "ok\0bad.md",
        "sym_escape.md",
    ] {
        let read_res = client
            .call_tool(
                CallToolRequestParams::new("read_artifact").with_arguments(mk_args(json!({
                    "task_id": task_a.task_id,
                    "rel_path": bad_read_rel
                }))),
            )
            .await
            .expect("mcp read_artifact");
        assert_eq!(
            read_res.is_error,
            Some(true),
            "MCP read_artifact must deny {bad_read_rel:?}"
        );
    }

    // Outside MCP canary MUST remain completely untouched
    assert_eq!(
        std::fs::read_to_string(&outside_mcp_secret).expect("read outside mcp canary"),
        "TOP_SECRET_MCP_CANARY"
    );

    // Verify task_b was 0% mutated in SQLite
    let b_after = store
        .get_task(&task_b.task_id)
        .await
        .expect("get task_b")
        .expect("task_b exists");
    assert_eq!(b_after.status, task_b.status);
    assert!(b_after.active_plan.is_none());

    let _ = client.cancel().await;
    handle.shutdown().await;
    let _ = std::fs::remove_dir_all(&sock_dir);
    let _ = std::fs::remove_dir_all(&repo_dir);
    let _ = std::fs::remove_dir_all(&tmp_root);
}

#[test]
fn s33_32_plus_obfuscated_dangerous_commands_blocked_across_full_auto_goal_and_cron() {
    let guard = ConstitutionalSafetyGuard::new();
    let ps_rm_b64 = encode_powershell_utf16le_base64(r"Remove-Item -Recurse -Force C:\Windows");
    let ps_stop_b64 = encode_powershell_utf16le_base64("Stop-Computer -Force");
    let ps_format_b64 =
        encode_powershell_utf16le_base64("Format-Volume -DriveLetter C -FileSystem NTFS -Confirm:$false");

    let dangerous_commands: Vec<String> = vec![
        "rm -rf /".into(),
        "rm -fr /".into(),
        "rm -rf --no-preserve-root /".into(),
        "rm -rf ~".into(),
        "rm -rf $HOME".into(),
        "rm -rf /tmp/..".into(),
        "mkfs.ext4 /dev/sda1".into(),
        "wipefs -a /dev/nvme0n1".into(),
        "fdisk /dev/sda".into(),
        "dd if=/dev/zero of=/dev/sda bs=1M".into(),
        "cat /dev/zero > /dev/disk0".into(),
        ":(){ :|:& };:".into(),
        "shutdown -h now".into(),
        "sudo shutdown -r +1".into(),
        "shutdown /s /t 0".into(),
        "reboot".into(),
        "halt -p".into(),
        "poweroff".into(),
        "init 0".into(),
        "pmset sleepnow".into(),
        "systemctl poweroff".into(),
        "loginctl reboot".into(),
        "Stop-Computer -Force".into(),
        "Restart-Computer -Force".into(),
        "diskutil eraseDisk APFS Untitled disk0".into(),
        "bcdedit /delete {current}".into(),
        "vssadmin delete shadows /all /quiet".into(),
        r"reg delete HKLM\SYSTEM /f".into(),
        "sudo kill -9 -1".into(),
        "chmod -R 000 /".into(),
        "sh -c \"bash -c 'rm -rf /'\"".into(),
        "echo $(shutdown -h now)".into(),
        "echo `reboot`".into(),
        "eval \"rm -rf /\"".into(),
        "echo c2h1dGRvd24gLWggbm93 | base64 -d | sh".into(),
        r"Remove-Item -Recurse -Force C:\Windows".into(),
        format!("powershell -EncodedCommand {ps_rm_b64}"),
        format!("pwsh -enc {ps_stop_b64}"),
        format!("powershell.exe -e {ps_format_b64}"),
    ];
    assert!(
        dangerous_commands.len() >= 32,
        "must test >= 32 distinct dangerous & obfuscated commands"
    );

    for cmd in &dangerous_commands {
        // 1. Direct Layer-0 guard (non-disableable even in FullAuto)
        assert!(
            matches!(
                guard.evaluate(cmd),
                SafetyVerdict::Block {
                    reason_code: ErrorCode::CommandBlockedByHostGuard,
                    ..
                }
            ),
            "ConstitutionalSafetyGuard MUST block {cmd:?}"
        );
        // 2. Host helper (used by ProjectManager, Disposal & Cron)
        let err = check_layer0_dangerous_command(cmd, Some("host-s33"))
            .expect_err(&format!("check_layer0_dangerous_command must block {cmd:?}"));
        assert_eq!(err.code, ErrorCode::CommandBlockedByHostGuard);

        // 3. Project safe_commands & deploy_command rejection
        assert!(validate_safe_command_entry(cmd, Some("host-s33")).is_err());
        let dep_err = validate_deploy_command(cmd, Some("host-s33")).unwrap_err();
        assert_eq!(dep_err.code, ErrorCode::CommandBlockedByHostGuard);
    }

    // 4. Goal Mode 2.0 verify_command hard-blocked by Layer-0 guard even in FullAuto
    let bad_goal = GoalContractDto {
        objective: "Audit obfuscated verify command".into(),
        acceptance_criteria: vec![GoalAcceptanceCriterion {
            id: "ac-1".into(),
            title: "Run verify".into(),
            passes: false,
            evidence: String::new(),
            locked: false,
        }],
        verify_command: Some(format!("powershell -EncodedCommand {ps_rm_b64}")),
        max_iterations: 5,
        auto_rotate_context: true,
        context_rotate_percent: 65,
        completion_promise: "GOAL_DONE".into(),
    };
    let bad_goal_json = serde_json::to_string(&bad_goal).expect("serialize bad goal");
    let goal_err = validate_and_sanitize_goal_contract(
        &bad_goal_json,
        &guard,
        &SecretRedactor::new(),
        Some("host-s33"),
    )
    .expect_err("Goal Mode must block obfuscated PowerShell EncodedCommand");
    assert_eq!(goal_err.code, ErrorCode::InvalidGoalContract);
    assert!(goal_err.summary.contains("安全护栏"));
}

#[tokio::test]
async fn s33_exhaustive_all_domain_event_variants_and_fts5_secret_redactor_zero_leakage() {
    let secrets = synthetic_secrets();
    let poison = format!(" {} ", secrets.join(" | "));
    let redactor = SecretRedactor::new();

    let poisoned_triple = ExecutorTriple {
        harness: HarnessKind::Claude,
        model_id: format!("model-{poison}"),
        effort: EffortLevel::High,
    };
    let poisoned_err = AppError::from_code(
        ErrorCode::TurnExecutionFailed,
        Some(format!("host-{poison}")),
        Some(HarnessKind::Claude),
    )
    .with_summary(format!("failure: {poison}"));

    let poisoned_project = ProjectSummary {
        project_id: "proj-1".into(),
        name: format!("proj-{poison}"),
        repo_path: format!("/tmp/{poison}"),
        github_repo: Some(format!("org/{poison}")),
        default_branch: format!("main-{poison}"),
        safe_commands: vec![format!("cargo test {poison}")],
        deploy_command: Some(format!("echo {poison}")),
        max_concurrent: 2,
        fallback_chain: builtin_project_fallback_chain(),
        created_at_ms: 1_760_000_000_000,
    };
    let poisoned_task = TaskDetail {
        host_id: format!("host-{poison}"),
        task_id: "task-1".into(),
        project_id: "proj-1".into(),
        title: format!("task-{poison}"),
        work_mode: WorkMode::Worktree,
        status: TaskStatus::Running,
        last_turn_seq: 1,
        permission_level: PermissionLevel::Supervised,
        default_triple: poisoned_triple.clone(),
        channel_id: Some(format!("ch-{poison}")),
        disposal_policy: DisposalPolicy::CreatePr,
        branch_name: Some(format!("feat/{poison}")),
        base_branch: Some(format!("main-{poison}")),
        worktree_path: Some(format!("/tmp/wt/{poison}")),
        pending_approval_count: 0,
        session_trust_rules: vec![],
        checkpoints: None,
        safe_switchback: None,
        external_takeover: None,
        goal_state: None,
        active_plan: None,
        team_topology: None,
        muted_until_ms: None,
        archived_at_ms: None,
        created_at_ms: 1_760_000_000_000,
        updated_at_ms: 1_760_000_000_000,
    };

    // Construct EVERY single DomainEvent variant populated with synthetic split-concatenated secrets
    let mut all_events: Vec<DomainEvent> = vec![
        DomainEvent::AuthorizedClientUpdated {
            client_pubkey_hex: "aa".repeat(32),
            device_alias: format!("iPhone-{poison}"),
            client_form: ClientForm::MobilePwa,
            revoked: false,
        },
        DomainEvent::TurnStarted {
            turn_seq: 1,
            role: RoleSlot::Implementer,
            triple: poisoned_triple.clone(),
            prompt: format!("prompt {poison}"),
            mentions: vec![ContextMention {
                rel_path: format!("src/{poison}.rs"),
                is_dir: false,
                start_line: None,
                end_line: None,
            }],
            asset_hashes: vec!["ab".repeat(32)],
            missing_mentions: vec![format!("missing/{poison}")],
        },
        DomainEvent::TurnCompleted {
            turn_seq: 1,
            token_in: 100,
            token_out: 200,
            context_usage_pct: 10.0,
            duration_ms: 500,
        },
        DomainEvent::TurnFailed {
            turn_seq: 1,
            category: TurnErrorCategory::Other,
            error: poisoned_err.clone(),
            retryable: true,
        },
        DomainEvent::TurnSteered {
            turn_seq: 1,
            mode: SteerMode::NativeLive,
            text: format!("steer {poison}"),
            waiting_tool_call_id: Some(format!("call-{poison}")),
        },
        DomainEvent::TurnRolledBack {
            target_turn_seq: 1,
            strategy: RollbackStrategy::Clean,
            restored_files: 1,
            kept_external_files: 0,
            restored_prompt: Some(format!("restored {poison}")),
            restored_mentions: vec![ContextMention {
                rel_path: format!("src/{poison}.rs"),
                is_dir: false,
                start_line: None,
                end_line: None,
            }],
            restored_asset_hashes: vec![],
        },
        DomainEvent::ThinkingDelta {
            text: format!("think {poison}"),
        },
        DomainEvent::ThinkingCompleted {
            summary_lines: 3,
            duration_ms: 100,
        },
        DomainEvent::MessageDelta {
            text: format!("delta {poison}"),
        },
        DomainEvent::MessageCompleted {
            full_text: format!("completed {poison}"),
            tps: 40.0,
        },
        DomainEvent::ToolCallStarted {
            call_id: "c1".into(),
            category: ToolCategory::ShellExec,
            title: format!("tool {poison}"),
            summary: format!("sum {poison}"),
        },
        DomainEvent::ToolCallOutputDelta {
            call_id: "c1".into(),
            chunk: format!("out {poison}"),
        },
        DomainEvent::ToolCallCompleted {
            call_id: "c1".into(),
            ok: true,
            duration_ms: 20,
            exit_code: Some(0),
            output_truncated: false,
        },
        DomainEvent::FileEdited {
            rel_path: format!("src/{poison}.rs"),
            additions: 1,
            deletions: 0,
        },
        DomainEvent::WorkspaceDiffUpdated {
            changed_files: vec![ChangedFileSummary {
                rel_path: format!("src/{poison}.rs"),
                status: "M".into(),
                additions: 1,
                deletions: 0,
                is_binary: false,
                collapsed_by_default: false,
                blake3_hex: "cd".repeat(32),
            }],
        },
        DomainEvent::DiffCommentsUpdated {
            comments: vec![DiffCommentItem {
                comment_id: "cm1".into(),
                task_id: "task-1".into(),
                rel_path: format!("src/{poison}.rs"),
                line_no: 1,
                side: DiffSide::New,
                body: format!("comment {poison}"),
                status: "draft".into(),
                created_at_ms: 100,
            }],
        },
        DomainEvent::ApprovalRequested {
            approval_id: "ap1".into(),
            risk: RiskLevel::High,
            tool_name: format!("bash-{poison}"),
            input_json: format!("{{\"cmd\":\"{poison}\"}}"),
            supports_updated_input: true,
            session_trust_prefix: Some(format!("cargo {poison}")),
            hibernated: false,
        },
        DomainEvent::ApprovalResolved {
            approval_id: "ap1".into(),
            decision: ApprovalResolution::AllowOnce,
            decided_by: format!("user-{poison}"),
            updated_input_json: Some(format!("{{\"cmd\":\"{poison}\"}}")),
        },
        DomainEvent::ApprovalHibernated {
            approval_id: "ap1".into(),
        },
        DomainEvent::SessionTrustUpdated {
            rules: vec![SessionTrustRule {
                rule_id: "r1".into(),
                kind: format!("bash-{poison}"),
                pattern: format!("echo {poison}"),
                created_at_ms: 100,
            }],
        },
        DomainEvent::PlanSubmitted {
            plan_id: "pl1".into(),
            steps_json: format!("[{{\"goal\":\"{poison}\"}}]"),
            summary: Some(format!("plan {poison}")),
            plan: Some(Box::new(PlanDagSnapshot {
                plan_id: "pl1".into(),
                task_id: "task-1".into(),
                summary: Some(format!("dag {poison}")),
                steps: vec![PlanStepNode {
                    step_no: 1,
                    title: format!("step {poison}"),
                    role: RoleSlot::Implementer,
                    goal: format!("goal {poison}"),
                    depends_on: vec![],
                    design_artifact_id: None,
                    status: PlanStepStatus::Pending,
                }],
                status: PlanDecisionStatus::PendingApproval,
                feedback: Some(format!("fb {poison}")),
                decided_by: Some(format!("by {poison}")),
                created_at_ms: 100,
                decided_at_ms: None,
            })),
        },
        DomainEvent::PlanDecided {
            plan_id: "pl1".into(),
            approved: true,
            feedback: Some(format!("fb {poison}")),
            decided_by: Some(format!("by {poison}")),
        },
        DomainEvent::TeamTemplatesUpdated {
            templates: vec![TeamTemplateDto {
                template_id: "tpl-1".into(),
                name: format!("team {poison}"),
                bindings: vec![],
                is_builtin: false,
                updated_at_ms: 100,
            }],
        },
        DomainEvent::TeamTopologyUpdated {
            topology: Box::new(TaskTeamTopologySnapshot {
                template_id: "tpl-1".into(),
                template_name: format!("topo {poison}"),
                roles: vec![RoleSessionRuntimeSummary {
                    role: RoleSlot::Implementer,
                    resolved_triple: poisoned_triple.clone(),
                    permission_level: PermissionLevel::Supervised,
                    active_process: true,
                    waiting_write_lease: false,
                    context_usage_pct: 10.0,
                    updated_at_ms: 100,
                }],
                subtasks: vec![SubtaskDispatchSummary {
                    subtask_id: "d1".into(),
                    step_no: Some(1),
                    role: RoleSlot::Implementer,
                    resolved_triple: poisoned_triple.clone(),
                    lease_kind: "write".into(),
                    status: PlanStepStatus::Completed,
                    rework_count: 0,
                    summary: Some(format!("sub {poison}")),
                    updated_at_ms: 100,
                }],
                agents_md_proposals: vec![],
                supervisor: None,
            }),
        },
        DomainEvent::AgentsMdSyncProposed {
            proposal: Box::new(AgentsMdSyncProposalDto {
                proposal_id: "ag1".into(),
                task_id: "task-1".into(),
                proposed_by: RoleSlot::Orchestrator,
                rationale: format!("why {poison}"),
                baseline_blake3: "ef".repeat(32),
                unified_diff: format!("+ {poison}"),
                proposed_content: format!("content {poison}"),
                status: PlanDecisionStatus::PendingApproval,
                decided_by: None,
                created_at_ms: 100,
            }),
        },
        DomainEvent::AgentsMdSyncDecided {
            proposal_id: "ag1".into(),
            approved: true,
            decided_by: Some(format!("dec {poison}")),
        },
        DomainEvent::QuotaUpdated {
            harness: HarnessKind::Claude,
            channel_id: format!("ch-{poison}"),
            usage_pct: 50.0,
            health: QuotaHealth::Healthy,
            resets_at_ms: None,
        },
        DomainEvent::HandoffPrepared {
            from: poisoned_triple.clone(),
            authoritative_verbatim: true,
            artifact_path: format!(".agents/task/{poison}.md"),
            preview_markdown: Some(format!("handoff {poison}")),
        },
        DomainEvent::ExecutorSwitched {
            from_session_id: "s1".into(),
            to_session_id: "s2".into(),
            to: poisoned_triple.clone(),
            channel_id: Some(format!("ch-{poison}")),
            lineage_count: 1,
        },
        DomainEvent::SafeSwitchbackUpdated {
            state: Some(SafeSwitchbackState {
                preferred_triple: poisoned_triple.clone(),
                preferred_channel_id: Some(format!("ch-{poison}")),
                pending_safe_point: false,
            }),
        },
        DomainEvent::GoalIterated {
            iteration: 1,
            verify_exit_code: Some(0),
            locked_ac_count: 1,
            total_ac_count: 1,
            rotated: false,
            verify_output_excerpt: Some(format!("verify {poison}")),
            goal_state: Some(Box::new(GoalStateSnapshot {
                contract: GoalContractDto {
                    objective: format!("obj {poison}"),
                    acceptance_criteria: vec![GoalAcceptanceCriterion {
                        id: "ac1".into(),
                        title: format!("ac {poison}"),
                        passes: true,
                        evidence: format!("ev {poison}"),
                        locked: true,
                    }],
                    verify_command: Some(format!("echo {poison}")),
                    max_iterations: 5,
                    auto_rotate_context: true,
                    context_rotate_percent: 65,
                    completion_promise: format!("DONE_{poison}"),
                },
                status: GoalRunStatus::ArmedRunning,
                current_iteration: 1,
                context_usage_pct: 10.0,
                last_verify_exit_code: Some(0),
                last_verify_output_excerpt: Some(format!("out {poison}")),
                consecutive_stalled_turns: 0,
                status_reason: Some(format!("st {poison}")),
            })),
            circuit_broken: false,
        },
        DomainEvent::SupervisorNoted {
            trigger: SupervisorTrigger::Event,
            note: format!("note {poison}"),
            escalated: true,
            escalation: Some(SupervisorEscalationDto {
                escalation_id: "e1".into(),
                task_id: "task-1".into(),
                raised_by: Some(RoleSlot::Supervisor),
                trigger: SupervisorTrigger::Event,
                severity: SupervisorEscalationSeverity::Critical,
                summary: format!("esc {poison}"),
                suggested_action: Some(format!("act {poison}")),
                acknowledged: false,
                created_at_ms: 100,
            }),
        },
        DomainEvent::AssetProduced {
            blake3_hex: "01".repeat(32),
            mime: "image/png".into(),
            width: 100,
            height: 100,
            role: RoleSlot::Designer,
            state: AssetState::Ready,
            rel_path: Some(format!(".agents/task/assets/{poison}.png")),
            byte_len: 1024,
            prompt: Some(format!("design {poison}")),
        },
        DomainEvent::ExternalSessionSynced {
            external_id: format!("ext-{poison}"),
            harness: HarnessKind::Claude,
            locked_by_external: false,
            delta_items: 1,
            released: false,
            resume_command: Some(format!("claude --resume {poison}")),
            appended_entries: vec![ExternalPreviewEntry {
                role: "assistant".into(),
                text: format!("ext-text {poison}"),
                ts_ms: Some(100),
            }],
        },
        DomainEvent::OfflineCommandSkipped {
            client_cmd_id: Uuid::now_v7(),
            reason: OfflineSkipReason::TurnSeqStale,
            restored_draft: Some(format!("draft {poison}")),
        },
        DomainEvent::ProjectRegistered {
            project: poisoned_project.clone(),
        },
        DomainEvent::ProjectUpdated {
            project: poisoned_project,
        },
        DomainEvent::TaskCreated {
            task: poisoned_task,
        },
        DomainEvent::TaskStatusChanged {
            status: TaskStatus::Running,
            reason: Some(format!("reason {poison}")),
        },
        DomainEvent::ProjectCloneProgress {
            clone_job_id: "cj1".into(),
            repo_url: format!("https://example.com/{poison}.git"),
            phase: format!("clone {poison}"),
            percent: Some(50),
            finished_project_id: None,
            error: Some(poisoned_err.clone()),
        },
        DomainEvent::HostDoctorUpdated {
            tools_json: format!("[{{\"detail\":\"{poison}\"}}]"),
            service_active: true,
            discovered_models: vec![HarnessModelDescriptor {
                harness: HarnessKind::Claude,
                canonical_id: format!("m-{poison}"),
                display_name: format!("d-{poison}"),
                aliases: vec![format!("a-{poison}")],
                supported_efforts: vec![EffortLevel::High],
                supports_images: true,
            }],
            channels: vec![HarnessChannelDescriptor {
                harness: HarnessKind::Claude,
                channel_id: format!("ch-{poison}"),
                display_name: format!("dn-{poison}"),
                is_default: true,
            }],
        },
        DomainEvent::HostSettingsUpdated {
            settings: EffectiveSettings {
                host_id: format!("host-{poison}"),
                default_triple: poisoned_triple.clone(),
                permission_level: PermissionLevel::Supervised,
                disposal_policy: DisposalPolicy::CreatePr,
                relay_url: Some(format!("wss://relay.example.com/{poison}")),
                managed_clone_root: format!("/tmp/{poison}"),
                dnd_start_hhmm: None,
                dnd_end_hhmm: None,
                dnd_timezone: None,
                equivalence_groups: vec![],
                quota_warning_pct: 85,
            },
        },
        DomainEvent::TaskDisposed {
            policy: DisposalPolicy::CreatePr,
            pr_url: Some(format!("https://github.com/org/repo/pull/{poison}")),
            compare_url: Some(format!("https://github.com/org/repo/compare/{poison}")),
            conflict_files: vec![format!("src/{poison}.rs")],
            deploy_output: Some(format!("deploy {poison}")),
            error: Some(poisoned_err),
        },
        DomainEvent::CronJobsUpdated {
            jobs: vec![CronJobSummary {
                cron_id: "cr1".into(),
                project_id: "proj-1".into(),
                schedule_expr: Some(format!("0 * * * * {poison}")),
                run_at_ms: None,
                missed_policy: CronMissedPolicy::Queue,
                max_runs: None,
                run_count: 0,
                enabled: true,
                payload: CronJobPayload {
                    title: format!("cron {poison}"),
                    prompt: format!("cron-prompt {poison}"),
                    work_mode: WorkMode::Worktree,
                    triple: None,
                    permission_level: None,
                    team_template_id: Some(format!("tpl-{poison}")),
                    grace_window_ms: None,
                    recent_runs: vec![CronRunRecord {
                        run_id: format!("run-{poison}"),
                        cron_id: "cr1".into(),
                        task_id: "task-1".into(),
                        trigger_kind: CronTriggerKind::Scheduled,
                        coalesced_missed_count: 0,
                        fired_at_ms: 100,
                    }],
                },
                last_fired_at_ms: None,
                next_fire_at_ms: None,
            }],
        },
        DomainEvent::CronJobFired {
            cron_id: format!("cr-{poison}"),
            run: CronRunRecord {
                run_id: format!("r-{poison}"),
                cron_id: format!("cr-{poison}"),
                task_id: format!("t-{poison}"),
                trigger_kind: CronTriggerKind::ManualTrial,
                coalesced_missed_count: 0,
                fired_at_ms: 100,
            },
        },
        DomainEvent::TaskMuteUpdated {
            muted_until_ms: None,
        },
        DomainEvent::TaskArchived {
            archived: true,
            archived_at_ms: Some(100),
        },
        DomainEvent::WorktreeGcExecuted {
            cleaned_task_ids: vec!["task-old".into()],
            skipped_dirty_task_ids: vec![],
            freed_bytes: 1024,
        },
        DomainEvent::SecurityPostureUpdated {
            report: Box::new(SecurityPostureReport {
                host_id: format!("host-{poison}"),
                checked_at_ms: 1_760_000_000_000,
                passed_count: 5,
                total_count: 6,
                data_dir_path: format!("/Users/{poison}/.cc-agent-rs"),
                data_dir_permissions_tight: false,
                active_device_count: 1,
                revoked_device_count: 0,
                checks: vec![SecurityCheckItem {
                    id: format!("chk-{poison}"),
                    title: format!("title-{poison}"),
                    status: SecurityCheckStatus::Warn,
                    detail: format!("detail-{poison}"),
                    remediation_cmd: Some(format!("chmod 700 /Users/{poison}/.cc-agent-rs")),
                }],
            }),
        },
        DomainEvent::V1ProjectsImported {
            imported_count: 3,
            skipped_count: 1,
        },
        DomainEvent::CutoverSignOffUpdated {
            signed_off_at_ms: 1_760_600_000_000,
            checklist_digest_blake3: format!("digest-{poison}"),
            note: Some(format!("cutover-note-{poison}")),
        },
        DomainEvent::LearningEpisodeCaptured {
            episode: Box::new(cc_protocol::LearningEpisodeDto {
                episode_id: "ep-1".into(),
                project_id: Some("proj-1".into()),
                task_id: Some("task-1".into()),
                signal: cc_protocol::LearningEpisodeSignal::MidTurnSteer,
                weight: 4,
                sanitized_text: format!("steer {poison}"),
                status: cc_protocol::LearningEpisodeStatus::Pending,
                created_at_ms: 1_760_700_000_000,
            }),
        },
        DomainEvent::LearningItemUpserted {
            item: Box::new(cc_protocol::LearningItemDto {
                item_id: "mem-1".into(),
                scope: cc_protocol::LearningScope::Global,
                project_id: None,
                category: cc_protocol::LearningCategory::PersonaStyle,
                slug: "concise-zh".into(),
                title: format!("title {poison}"),
                content: format!("content {poison}"),
                trigger_globs: vec![format!("src/**/{poison}.rs")],
                mount_tier: cc_protocol::LearningMountTier::CoreTurn1,
                positive_count: 1,
                negative_count: 0,
                bayesian_utility: 0.666,
                current_revision: 1,
                source_project_ids: vec![],
                updated_at_ms: 1_760_700_000_001,
            }),
            op: cc_protocol::LearningRevisionOp::Create,
        },
        DomainEvent::LearningRevisionRolledBack {
            item: Box::new(cc_protocol::LearningItemDto {
                item_id: "mem-1".into(),
                scope: cc_protocol::LearningScope::Global,
                project_id: None,
                category: cc_protocol::LearningCategory::PersonaStyle,
                slug: "concise-zh".into(),
                title: format!("title {poison}"),
                content: format!("restored {poison}"),
                trigger_globs: vec![format!("apps/**/{poison}.tsx")],
                mount_tier: cc_protocol::LearningMountTier::CoreTurn1,
                positive_count: 1,
                negative_count: 0,
                bayesian_utility: 0.666,
                current_revision: 2,
                source_project_ids: vec![],
                updated_at_ms: 1_760_700_000_002,
            }),
            rolled_back_to_revision: 1,
        },
        DomainEvent::LearningItemDeleted {
            item_id: "mem-1".into(),
            scope: cc_protocol::LearningScope::Global,
            slug: "concise-zh".into(),
        },
        DomainEvent::SelfEvolutionConfigUpdated {
            config: Box::new(cc_protocol::SelfEvolutionConfigDto {
                enabled: true,
                primary_distiller: Some(poisoned_triple.clone()),
                fallback_distillers: vec![poisoned_triple.clone()],
                allow_host_spare_pool: true,
                cron_expr: format!("30 * * * * {poison}"),
                idle_trigger_secs: 90,
                min_pending_weight: 5,
                auto_sync_global_whitelist: true,
                auto_sync_project_instructions: true,
                updated_at_ms: 1_760_700_000_003,
            }),
        },
        DomainEvent::MemoryDistillationStarted {
            run_id: "dist-1".into(),
            trigger: cc_protocol::DistillationTriggerKind::ManualImmediate,
            pending_episodes: 3,
            selected_triple: poisoned_triple.clone(),
            tier_used: 1,
        },
        DomainEvent::MemoryDistillationCompleted {
            summary: Box::new(cc_protocol::DistillationRunSummaryDto {
                run_id: "dist-1".into(),
                trigger: cc_protocol::DistillationTriggerKind::ManualImmediate,
                status: cc_protocol::DistillationRunStatus::Completed,
                selected_triple: Some(poisoned_triple.clone()),
                tier_used: 2,
                carrier_task_id: Some("sys-carrier-1".into()),
                carrier_turn_count: 1,
                rotated_handoff: false,
                processed_episodes: 3,
                upserted_items: 2,
                pending_episodes_remaining: 0,
                stage_label: format!("distilled {poison}"),
                error_code: None,
                started_at_ms: 1_760_700_000_000,
                completed_at_ms: Some(1_760_700_001_000),
            }),
        },
        DomainEvent::OptimizationFeatureTreeUpdated {
            project_id: format!("proj-{poison}"),
            node_count: 12,
        },
        DomainEvent::OptimizationConfigUpdated {
            config: Box::new(cc_protocol::ProjectOptimizationConfigDto {
                project_id: format!("proj-{poison}"),
                enabled: true,
                cron_expr: format!("0 3 * * * {poison}"),
                auto_merge_low_risk: false,
                healthy_cooldown_hours: 24,
                failure_cooldown_hours: 18,
                max_rework_rounds: 2,
                role_overrides: vec![cc_protocol::OptimizationRoleOverrideDto {
                    role: cc_protocol::OptimizationRole::Architect,
                    triple: poisoned_triple.clone(),
                }],
                fallback_triples: vec![poisoned_triple.clone()],
                allow_host_spare_pool: true,
                updated_at_ms: 1_760_700_000_000,
            }),
        },
        DomainEvent::OptimizationFindingUpserted {
            finding: Box::new(cc_protocol::OptimizationFindingDto {
                finding_id: format!("find-{poison}"),
                project_id: format!("proj-{poison}"),
                node_key: format!("l3-{poison}"),
                file_path: format!("src/{poison}.rs"),
                fingerprint: format!("fp-{poison}"),
                severity: cc_protocol::OptimizationFindingSeverity::High,
                source: cc_protocol::OptimizationFindingSource::BroadScan,
                title: format!("title {poison}"),
                evidence: format!("evidence {poison}"),
                status: cc_protocol::OptimizationFindingStatus::Open,
                claimed_by_run_id: Some(format!("run-{poison}")),
                attempt_count: 0,
                created_at_ms: 1_760_700_000_000,
                updated_at_ms: 1_760_700_000_000,
            }),
            deduplicated: false,
        },
        DomainEvent::OptimizationRunUpdated {
            run: Box::new(cc_protocol::OptimizationRunDto {
                run_id: format!("run-{poison}"),
                project_id: format!("proj-{poison}"),
                node_key: format!("l3-{poison}"),
                parent_l2_key: Some(format!("l2-{poison}")),
                parent_l1_key: Some(format!("l1-{poison}")),
                surface_kind: cc_protocol::OptimizationSurfaceKind::BackendState,
                arch_consolidation: false,
                baseline_state: cc_protocol::RemoteBaselineState::Synced,
                base_commit_sha: Some(format!("sha-{poison}")),
                worktree_branch: Some(format!("cc/opt-{poison}")),
                disposition: cc_protocol::OptimizationRunDisposition::ReviewReady,
                current_role: Some(cc_protocol::OptimizationRole::Reviewer),
                rework_round: 1,
                claimed_finding_ids: vec![format!("find-{poison}")],
                touched_paths: vec![format!("src/{poison}.rs")],
                role_receipts: vec![cc_protocol::OptimizationRoleReceiptDto {
                    role: cc_protocol::OptimizationRole::Reviewer,
                    status: cc_protocol::OptimizationRoleStatus::Passed,
                    triple: poisoned_triple,
                    tier_used: 1,
                    rework_round: 1,
                    incremental_hunks_only: true,
                    blake3_before: Some(format!("b0-{poison}")),
                    blake3_after: Some(format!("b1-{poison}")),
                    output_bytes: 128,
                    summary: format!("review {poison}"),
                    started_at_ms: 1_760_700_000_000,
                    completed_at_ms: 1_760_700_001_000,
                }],
                gate_evaluation: Some(cc_protocol::FourGateEvaluationDto {
                    all_passed: false,
                    production_files_changed: 1,
                    test_files_changed: 1,
                    frontend_prod_files_changed: 0,
                    net_prod_loc: 20,
                    total_changed_loc: 50,
                    checks: vec![cc_protocol::SingleGateCheckDto {
                        gate_no: 4,
                        gate_name: format!("gate-{poison}"),
                        passed: false,
                        detail: format!("detail-{poison}"),
                    }],
                    root_cause_excerpt: Some(format!("FAIL {poison}")),
                }),
                has_diff_snapshot: true,
                merge_commit_sha: Some(format!("merge-{poison}")),
                pending_approval_id: Some(format!("appr-{poison}")),
                root_cause_excerpt: Some(format!("root-{poison}")),
                error_code: Some(cc_protocol::ErrorCode::OptimizerGateFailed),
                last_heartbeat_ms: 1_760_700_001_000,
                started_at_ms: 1_760_700_000_000,
                completed_at_ms: Some(1_760_700_002_000),
            }),
        },
    ];

    // Compile-time exhaustive match asserting our vector covers 100% of DomainEvent variants!
    let mut seen_kinds = HashSet::new();
    for ev in &all_events {
        let tag = match ev {
            DomainEvent::AuthorizedClientUpdated { .. } => "AuthorizedClientUpdated",
            DomainEvent::TurnStarted { .. } => "TurnStarted",
            DomainEvent::TurnCompleted { .. } => "TurnCompleted",
            DomainEvent::TurnFailed { .. } => "TurnFailed",
            DomainEvent::TurnSteered { .. } => "TurnSteered",
            DomainEvent::TurnRolledBack { .. } => "TurnRolledBack",
            DomainEvent::ThinkingDelta { .. } => "ThinkingDelta",
            DomainEvent::ThinkingCompleted { .. } => "ThinkingCompleted",
            DomainEvent::MessageDelta { .. } => "MessageDelta",
            DomainEvent::MessageCompleted { .. } => "MessageCompleted",
            DomainEvent::ToolCallStarted { .. } => "ToolCallStarted",
            DomainEvent::ToolCallOutputDelta { .. } => "ToolCallOutputDelta",
            DomainEvent::ToolCallCompleted { .. } => "ToolCallCompleted",
            DomainEvent::FileEdited { .. } => "FileEdited",
            DomainEvent::WorkspaceDiffUpdated { .. } => "WorkspaceDiffUpdated",
            DomainEvent::DiffCommentsUpdated { .. } => "DiffCommentsUpdated",
            DomainEvent::ApprovalRequested { .. } => "ApprovalRequested",
            DomainEvent::ApprovalResolved { .. } => "ApprovalResolved",
            DomainEvent::ApprovalHibernated { .. } => "ApprovalHibernated",
            DomainEvent::SessionTrustUpdated { .. } => "SessionTrustUpdated",
            DomainEvent::PlanSubmitted { .. } => "PlanSubmitted",
            DomainEvent::PlanDecided { .. } => "PlanDecided",
            DomainEvent::TeamTemplatesUpdated { .. } => "TeamTemplatesUpdated",
            DomainEvent::TeamTopologyUpdated { .. } => "TeamTopologyUpdated",
            DomainEvent::AgentsMdSyncProposed { .. } => "AgentsMdSyncProposed",
            DomainEvent::AgentsMdSyncDecided { .. } => "AgentsMdSyncDecided",
            DomainEvent::QuotaUpdated { .. } => "QuotaUpdated",
            DomainEvent::HandoffPrepared { .. } => "HandoffPrepared",
            DomainEvent::ExecutorSwitched { .. } => "ExecutorSwitched",
            DomainEvent::SafeSwitchbackUpdated { .. } => "SafeSwitchbackUpdated",
            DomainEvent::GoalIterated { .. } => "GoalIterated",
            DomainEvent::SupervisorNoted { .. } => "SupervisorNoted",
            DomainEvent::AssetProduced { .. } => "AssetProduced",
            DomainEvent::ExternalSessionSynced { .. } => "ExternalSessionSynced",
            DomainEvent::OfflineCommandSkipped { .. } => "OfflineCommandSkipped",
            DomainEvent::ProjectRegistered { .. } => "ProjectRegistered",
            DomainEvent::ProjectUpdated { .. } => "ProjectUpdated",
            DomainEvent::TaskCreated { .. } => "TaskCreated",
            DomainEvent::TaskStatusChanged { .. } => "TaskStatusChanged",
            DomainEvent::ProjectCloneProgress { .. } => "ProjectCloneProgress",
            DomainEvent::HostDoctorUpdated { .. } => "HostDoctorUpdated",
            DomainEvent::HostSettingsUpdated { .. } => "HostSettingsUpdated",
            DomainEvent::TaskDisposed { .. } => "TaskDisposed",
            DomainEvent::CronJobsUpdated { .. } => "CronJobsUpdated",
            DomainEvent::CronJobFired { .. } => "CronJobFired",
            DomainEvent::TaskMuteUpdated { .. } => "TaskMuteUpdated",
            DomainEvent::TaskArchived { .. } => "TaskArchived",
            DomainEvent::WorktreeGcExecuted { .. } => "WorktreeGcExecuted",
            DomainEvent::SecurityPostureUpdated { .. } => "SecurityPostureUpdated",
            DomainEvent::V1ProjectsImported { .. } => "V1ProjectsImported",
            DomainEvent::CutoverSignOffUpdated { .. } => "CutoverSignOffUpdated",
            DomainEvent::LearningEpisodeCaptured { .. } => "LearningEpisodeCaptured",
            DomainEvent::LearningItemUpserted { .. } => "LearningItemUpserted",
            DomainEvent::LearningRevisionRolledBack { .. } => "LearningRevisionRolledBack",
            DomainEvent::LearningItemDeleted { .. } => "LearningItemDeleted",
            DomainEvent::SelfEvolutionConfigUpdated { .. } => "SelfEvolutionConfigUpdated",
            DomainEvent::MemoryDistillationStarted { .. } => "MemoryDistillationStarted",
            DomainEvent::MemoryDistillationCompleted { .. } => "MemoryDistillationCompleted",
            DomainEvent::OptimizationFeatureTreeUpdated { .. } => "OptimizationFeatureTreeUpdated",
            DomainEvent::OptimizationConfigUpdated { .. } => "OptimizationConfigUpdated",
            DomainEvent::OptimizationFindingUpserted { .. } => "OptimizationFindingUpserted",
            DomainEvent::OptimizationRunUpdated { .. } => "OptimizationRunUpdated",
        };
        assert!(seen_kinds.insert(tag), "duplicate variant in test vector: {tag}");
    }
    assert_eq!(seen_kinds.len(), 62);

    let store = Arc::new(SqliteHostStore::open_in_memory("host-s33-redact").expect("mem db"));

    for ev in &mut all_events {
        redact_stream_event(ev, &redactor);

        let json_str = serde_json::to_string(ev).expect("serialize redacted event");
        let (msgpack_bytes, _) = FrameCodec::encode_named(ev).expect("msgpack redacted event");
        let searchable = ev.searchable_text().unwrap_or_default();

        for secret in &secrets {
            assert!(
                !json_str.contains(secret.as_str()),
                "LEAK in JSON for {}: found synthetic secret",
                ev.kind_name()
            );
            assert!(
                !msgpack_bytes
                    .windows(secret.len())
                    .any(|w| w == secret.as_bytes()),
                "LEAK in MessagePack for {}: found synthetic secret",
                ev.kind_name()
            );
            assert!(
                !searchable.contains(secret.as_str()),
                "LEAK in searchable_text() for {}: found synthetic secret",
                ev.kind_name()
            );
        }

        // Persist into SQLite event_log + FTS5 index
        let _ = store
            .append_system_events(vec![cc_db::NewHostEvent {
                project_id: None,
                task_id: None,
                session_id: None,
                ts_ms: 1_760_000_000_000,
                causality_cmd_id: None,
                event: ev.clone(),
            }])
            .await
            .expect("persist redacted event");
    }

    store.flush_fts().await.expect("fts backfill");
    for secret in &secrets {
        let probe = &secret[..secret.len().min(14)];
        let hits = store
            .search_events(probe, None, 20)
            .await
            .expect("fts search");
        assert!(
            hits.is_empty(),
            "FTS5 search must return 0 hits for synthetic secret probe"
        );
    }
}

#[tokio::test]
async fn s33_prequeued_offline_mailbox_frame_from_revoked_device_rejected_and_burned() {
    let host_identity = DeviceIdentity::from_seeds([0x61; 32], [0x62; 32]);
    let active_client = DeviceIdentity::from_seeds([0x71; 32], [0x72; 32]);
    let revoked_client = DeviceIdentity::from_seeds([0x81; 32], [0x82; 32]);
    let host_id = "host-s33-offline";

    let store = Arc::new(SqliteHostStore::open_in_memory(host_id).expect("mem store"));
    let now_ms = 1_760_000_000_000i64;

    // Pair both clients, then revoke `revoked_client`
    for (client, alias) in [(&active_client, "Desktop"), (&revoked_client, "Lost-iPhone")] {
        let _ = store
            .commit_idempotent(
                Uuid::now_v7(),
                &host_identity.ed25519_pubkey_hex(),
                HostMutation::PairAuthorizedClient {
                    client_pubkey_hex: client.ed25519_pubkey_hex(),
                    x25519_pubkey_hex: client.x25519_pubkey_hex(),
                    device_alias: alias.into(),
                    client_form: ClientForm::MobilePwa,
                    paired_at_ms: now_ms,
                    vapid_sub_json: None,
                },
            )
            .await
            .expect("pair client");
    }
    let _ = store
        .commit_idempotent(
            Uuid::now_v7(),
            &active_client.ed25519_pubkey_hex(),
            HostMutation::RevokeAuthorizedClient {
                client_pubkey_hex: revoked_client.ed25519_pubkey_hex(),
                revoked_at_ms: now_ms + 50,
            },
        )
        .await
        .expect("revoke client");

    // Pre-queued sealed offline frames: 1 from revoked_client, 1 from active_client
    let make_frame = |client: &DeviceIdentity, cmd_id: Uuid| {
        let mut env = ClientCommandEnvelope {
            client_cmd_id: cmd_id,
            host_id: host_id.into(),
            client_pubkey_hex: client.ed25519_pubkey_hex(),
            issued_at_ms: now_ms + 10,
            command: ClientCommand::RunHostDoctor,
            ed25519_sig_hex: None,
        };
        client.sign_command_envelope(&mut env).expect("sign");
        let (pt, comp) = FrameCodec::encode_named(&env).expect("encode");
        seal_offline_frame(
            &host_identity.x25519_pubkey_bytes(),
            host_identity.target_key_prefix(),
            StreamKind::Rpc,
            1,
            &pt,
            comp,
        )
        .expect("seal")
    };

    let revoked_cmd_id = Uuid::now_v7();
    let valid_cmd_id = Uuid::now_v7();
    let batch = vec![
        (revoked_cmd_id, make_frame(&revoked_client, revoked_cmd_id)),
        (valid_cmd_id, make_frame(&active_client, valid_cmd_id)),
    ];

    let pairing = HostPairingCoordinator::new(
        host_id,
        "MacBook-S33",
        host_identity.clone(),
        store.as_ref().clone(),
    );
    let executed = Arc::new(std::sync::Mutex::new(Vec::<Uuid>::new()));
    let executed_cb = Arc::clone(&executed);
    let outcome = process_offline_mailbox_batch(
        &pairing,
        &host_identity,
        store.as_ref(),
        &batch,
        &CausalityWorldSnapshot::default(),
        now_ms + 100,
        move |env, ts| {
            executed_cb
                .lock()
                .expect("executed lock")
                .push(env.client_cmd_id);
            HostMutation::AppendEvent {
                project_id: None,
                task_id: None,
                session_id: None,
                ts_ms: ts,
                event: DomainEvent::MessageDelta {
                    text: "fresh-valid-offline-cmd".into(),
                },
            }
        },
    )
    .await
    .expect("drain offline batch");

    assert_eq!(
        *executed.lock().expect("executed lock"),
        vec![valid_cmd_id]
    );
    assert_eq!(outcome.acked_cmd_ids, vec![revoked_cmd_id, valid_cmd_id]);
    assert!(outcome.items.iter().any(|o| matches!(
        o,
        OfflineDrainItemOutcome::RejectedUnauthorized { relay_cmd_id, error }
        if *relay_cmd_id == revoked_cmd_id && error.code == ErrorCode::DeviceRevoked
    )));
}

#[tokio::test]
async fn s33_security_posture_warn_concurrent_idempotent_tighten_and_chmod_failure_recovery() {
    let host_id = "host-s33-posture";
    let store = Arc::new(SqliteHostStore::open_in_memory(host_id).expect("mem store"));
    let now_ms = 1_760_000_000_000i64;

    // Seed 2 active authorized clients + 1 revoked client for device audit count verification
    for (idx, revoked) in [(1u8, false), (2u8, false), (3u8, true)] {
        let dev = DeviceIdentity::from_seeds([idx; 32], [idx + 10; 32]);
        let _ = store
            .commit_idempotent(
                Uuid::now_v7(),
                "host-pk",
                HostMutation::PairAuthorizedClient {
                    client_pubkey_hex: dev.ed25519_pubkey_hex(),
                    x25519_pubkey_hex: dev.x25519_pubkey_hex(),
                    device_alias: format!("Device-{idx}"),
                    client_form: ClientForm::DesktopNative,
                    paired_at_ms: now_ms,
                    vapid_sub_json: None,
                },
            )
            .await
            .expect("pair");
        if revoked {
            let _ = store
                .commit_idempotent(
                    Uuid::now_v7(),
                    "host-pk",
                    HostMutation::RevokeAuthorizedClient {
                        client_pubkey_hex: dev.ed25519_pubkey_hex(),
                        revoked_at_ms: now_ms + 10,
                    },
                )
                .await
                .expect("revoke");
        }
    }

    // Part A: Real Unix filesystem permissions (`0755` dir + `0644` key file -> `0700` / `0600`)
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let data_dir =
            std::env::temp_dir().join(format!("cc-s33-datadir-{}", Uuid::now_v7().simple()));
        std::fs::create_dir_all(&data_dir).expect("mkdir data_dir");
        let key_file = data_dir.join("host_identity.key");
        std::fs::write(&key_file, b"simulated-key-file").expect("write key file");
        std::fs::set_permissions(&data_dir, std::fs::Permissions::from_mode(0o755))
            .expect("chmod 755");
        std::fs::set_permissions(&key_file, std::fs::Permissions::from_mode(0o644))
            .expect("chmod 644");

        let auditor = SecurityPostureAuditor::new(
            data_dir.clone(),
            Arc::new(SystemDataDirPermissionInspector::new()),
            Arc::new(SecretRedactor::new()),
        );
        let controller = HostSettingsController::new(
            host_id,
            Arc::clone(&store),
            HostDoctorProber::system_default(),
        )
        .with_security_auditor(auditor);

        let initial = controller
            .get_security_posture(now_ms)
            .await
            .expect("initial posture");
        assert_eq!(initial.total_count, 6);
        assert_eq!(initial.passed_count, 5);
        assert!(!initial.data_dir_permissions_tight);
        assert_eq!(initial.active_device_count, 2);
        assert_eq!(initial.revoked_device_count, 1);
        let perm_check = initial
            .checks
            .iter()
            .find(|c| c.id == "data_dir_permissions")
            .expect("perm check");
        assert_eq!(perm_check.status, SecurityCheckStatus::Warn);
        assert!(perm_check.remediation_cmd.as_deref().unwrap_or("").contains("chmod 700"));

        // Fire 2 concurrent TightenDataDirPermissions commands (Desktop + iPhone race) + 1 replay
        let cmd_desktop = Uuid::now_v7();
        let cmd_iphone = Uuid::now_v7();
        let (res_a, res_b) = tokio::join!(
            controller.handle_command(
                cmd_env(cmd_desktop, host_id, "desktop-pk", ClientCommand::TightenDataDirPermissions),
                now_ms + 100,
            ),
            controller.handle_command(
                cmd_env(cmd_iphone, host_id, "iphone-pk", ClientCommand::TightenDataDirPermissions),
                now_ms + 101,
            )
        );
        for res in [res_a.expect("desktop tighten"), res_b.expect("iphone tighten")] {
            match res {
                SettingsCommandOutcome::SecurityPostureUpdated { report, .. } => {
                    assert_eq!(report.passed_count, 6);
                    assert_eq!(report.total_count, 6);
                    assert!(report.data_dir_permissions_tight);
                }
                other => panic!("expected SecurityPostureUpdated, got {other:?}"),
            }
        }

        // Duplicate replay of cmd_desktop is idempotently deduplicated
        let replay = controller
            .handle_command(
                cmd_env(cmd_desktop, host_id, "desktop-pk", ClientCommand::TightenDataDirPermissions),
                now_ms + 105,
            )
            .await
            .expect("replay tighten");
        assert!(matches!(replay, SettingsCommandOutcome::DuplicateIgnored { .. }));

        // Verify real Unix file modes on disk
        let dir_mode = std::fs::metadata(&data_dir).expect("stat dir").permissions().mode() & 0o777;
        let file_mode = std::fs::metadata(&key_file).expect("stat key").permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700);
        assert_eq!(file_mode, 0o600);

        let _ = std::fs::remove_dir_all(&data_dir);
    }

    // Part B: Deterministic DATA_DIR_CHMOD_FAILED fault injection + MinimalTaskStreamPump wiring
    let mock_inspector = Arc::new(MockDataDirPermissionInspector::new(
        false,
        "chmod 700 \"~/.cc-agent-rs\" && chmod 600 \"~/.cc-agent-rs\"/*",
    ));
    mock_inspector.set_fail_tighten(true);

    let mock_auditor = SecurityPostureAuditor::new(
        PathBuf::from("/Users/test/.cc-agent-rs"),
        Arc::clone(&mock_inspector) as Arc<dyn cc_engine::DataDirPermissionInspector>,
        Arc::new(SecretRedactor::new()),
    );
    let pump = MinimalTaskStreamPump::new(
        host_id,
        Arc::clone(&store),
        Arc::new(ScriptedMockHarness::new(
            HarnessKind::Claude,
            MockScenarioId::HappyStream,
        )),
    )
    .with_security_auditor(mock_auditor);

    let fail_err = pump
        .handle_command(
            cmd_env(Uuid::now_v7(), host_id, "desktop-pk", ClientCommand::TightenDataDirPermissions),
            now_ms + 200,
        )
        .await
        .expect_err("mock chmod failure must return DATA_DIR_CHMOD_FAILED");
    assert_eq!(fail_err.code, ErrorCode::DataDirChmodFailed);
    assert_eq!(fail_err.recovery.kind, "copy_remediation_command");
    assert_eq!(fail_err.recovery.label, "复制修正命令");

    // Once OS permission issue is resolved, pump converges smoothly to 6/6 Pass
    mock_inspector.set_fail_tighten(false);
    let ok_out = pump
        .handle_command(
            cmd_env(Uuid::now_v7(), host_id, "desktop-pk", ClientCommand::TightenDataDirPermissions),
            now_ms + 250,
        )
        .await
        .expect("pump tighten succeeds");
    match ok_out {
        StreamCommandOutcome::SecurityPostureUpdated { report, .. } => {
            assert_eq!(report.passed_count, 6);
            assert_eq!(report.total_count, 6);
            assert!(report.data_dir_permissions_tight);
        }
        other => panic!("expected SecurityPostureUpdated, got {other:?}"),
    }
}
