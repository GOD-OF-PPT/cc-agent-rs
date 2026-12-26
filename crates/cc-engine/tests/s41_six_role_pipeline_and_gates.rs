//! `S-41` vertical TDD suite: System 2 single-worktree 6-role pipeline, read-only BLAKE3 guard,
//! 0-byte empty output guard, `<= 4` prod file Architect cap, lenient unescaped-quote JSON parser,
//! incremental hunk re-review + Tester REWORK Gate-4 skip + activity-heartbeat dynamic timeouts,
//! anti-deadlock 4-Gate Verifier, dual-track disposal with dirty-overlap downgrade, concurrent
//! Approve/Discard race resolution, 3-tier offline Diff lookup, and Evolver -> System 1 feedback.

use cc_adapters::{ConstitutionalSafetyGuard, MockScenarioId, ScriptedMockHarness};
use cc_crypto::SecretRedactor;
use cc_db::{HostMutation, HostStore, SqliteHostStore};
use cc_engine::{
    ChangedFileDiffStat, FourGateInput, GateCommandOutput, GateCommandRunner,
    HeartbeatTimeoutVerdict, MinimalTaskStreamPump, OptimizationPipelineOutcome,
    OptimizerPipelineRuntimeState, OptimizerRoleRunner, RoleExecutionOutput, RoleInvocationContext,
    StreamCommandOutcome, evaluate_four_gates, evaluate_run_timeout, evaluate_stage_timeout,
    execute_approve_optimization_merge, execute_discard_optimization_run,
    execute_start_optimization_run, extract_root_cause_excerpt, extract_tagged_json_lenient,
    get_optimization_diff,
};
use cc_protocol::{
    AppError, ClientCommand, ClientCommandEnvelope, DomainEvent, EffortLevel, ErrorCode,
    ExecutorTriple, FeatureMicroSpecCardDto, HarnessKind, OptimizationDiffTier,
    OptimizationFindingDto, OptimizationFindingSeverity, OptimizationFindingSource,
    OptimizationFindingStatus, OptimizationRole, OptimizationRoleOverrideDto,
    OptimizationRunDisposition, OptimizationSurfaceKind, ProjectFeatureNodeDto,
    ProjectOptimizationConfigDto, StartOptimizationRunInput, TaskStatus,
};
use serde::Deserialize;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

fn temp_test_dir(prefix: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("{prefix}-{}", Uuid::now_v7().simple()));
    std::fs::create_dir_all(&dir).expect("mkdir temp dir");
    dir
}

fn run_git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn init_sample_repo(dir: &Path) {
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::create_dir_all(dir.join("tests")).unwrap();
    std::fs::create_dir_all(dir.join("apps/client/src/features/demo")).unwrap();
    std::fs::write(dir.join("src/lib.rs"), "pub fn add(a: i32, b: i32) -> i32 { a + b }\n").unwrap();
    std::fs::write(dir.join("src/other.rs"), "pub fn other() -> i32 { 1 }\n").unwrap();
    std::fs::write(
        dir.join("apps/client/src/features/demo/DemoView.tsx"),
        "export const DemoView = () => null;\n",
    )
    .unwrap();
    run_git(dir, &["init", "-b", "main"]);
    run_git(dir, &["config", "user.email", "s41-test@cc-agent.local"]);
    run_git(dir, &["config", "user.name", "S41 Test"]);
    run_git(dir, &["add", "."]);
    run_git(dir, &["commit", "-m", "init"]);
}

fn default_triple() -> ExecutorTriple {
    ExecutorTriple {
        harness: HarnessKind::Claude,
        model_id: "claude-sonnet-4-6".into(),
        effort: EffortLevel::Medium,
    }
}

async fn seed_project_and_tree(
    store: &SqliteHostStore,
    project_id: &str,
    repo: &Path,
    surface_kind: OptimizationSurfaceKind,
) {
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "pub-s41",
            HostMutation::RegisterProject {
                project_id: project_id.into(),
                name: format!("Project {project_id}"),
                repo_path: repo.to_string_lossy().to_string(),
                github_repo: None,
                default_branch: "main".into(),
                fallback_chain: vec![],
                created_at_ms: 1_000,
                event: DomainEvent::TaskStatusChanged {
                    status: TaskStatus::Queued,
                    reason: None,
                },
            },
        )
        .await
        .expect("register project");

    let allowed = match surface_kind {
        OptimizationSurfaceKind::UiUx => vec!["apps/client/src/features/demo/".into()],
        OptimizationSurfaceKind::BackendState | OptimizationSurfaceKind::HostRuntime => {
            vec!["src/".into(), "tests/".into()]
        }
    };
    let nodes = vec![
        ProjectFeatureNodeDto {
            project_id: project_id.into(),
            node_key: "l1-core".into(),
            parent_key: None,
            level: 1,
            title: "核心域".into(),
            summary: "L1".into(),
            surface_kind,
            allowed_paths: allowed.clone(),
            micro_specs: vec![],
            coverage_runs: 0,
            consecutive_local_patches: 0,
            consecutive_gate_failures: 0,
            failure_blacklist: vec![],
            healthy_cooldown_until_ms: None,
            failure_cooldown_until_ms: None,
            last_run_at_ms: None,
            updated_at_ms: 1_000,
        },
        ProjectFeatureNodeDto {
            project_id: project_id.into(),
            node_key: "l2-core".into(),
            parent_key: Some("l1-core".into()),
            level: 2,
            title: "核心模块".into(),
            summary: "L2".into(),
            surface_kind,
            allowed_paths: allowed.clone(),
            micro_specs: vec![FeatureMicroSpecCardDto {
                card_id: "ms-slice-1".into(),
                l3_node_key: "l3-slice-1".into(),
                title: "核心切片微规格".into(),
                surface_kind,
                allowed_paths: allowed.clone(),
                neighbor_invariants: vec!["保持零密钥泄漏".into()],
                fast_verify_commands: vec!["cargo test --lib".into()],
            }],
            coverage_runs: 0,
            consecutive_local_patches: 0,
            consecutive_gate_failures: 0,
            failure_blacklist: vec![],
            healthy_cooldown_until_ms: None,
            failure_cooldown_until_ms: None,
            last_run_at_ms: None,
            updated_at_ms: 1_000,
        },
        ProjectFeatureNodeDto {
            project_id: project_id.into(),
            node_key: "l3-slice-1".into(),
            parent_key: Some("l2-core".into()),
            level: 3,
            title: "原子切片".into(),
            summary: "L3".into(),
            surface_kind,
            allowed_paths: allowed,
            micro_specs: vec![],
            coverage_runs: 0,
            consecutive_local_patches: 0,
            consecutive_gate_failures: 0,
            failure_blacklist: vec![],
            healthy_cooldown_until_ms: None,
            failure_cooldown_until_ms: None,
            last_run_at_ms: None,
            updated_at_ms: 1_000,
        },
    ];
    store
        .replace_project_feature_tree_idempotent(Uuid::now_v7(), "pub-s41", project_id, nodes, 1_000)
        .await
        .expect("seed feature tree");
}

type GateScriptFn = Box<dyn Fn(usize, &Path, &str) -> GateCommandOutput + Send + Sync>;

struct ScriptedGateRunner {
    calls: AtomicUsize,
    script: GateScriptFn,
}

impl ScriptedGateRunner {
    fn always_pass() -> Self {
        Self {
            calls: AtomicUsize::new(0),
            script: Box::new(|_, _, _| GateCommandOutput {
                exit_code: 0,
                combined_log: "test result: ok. 4 passed; 0 failed".into(),
            }),
        }
    }

    fn call_count(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl GateCommandRunner for ScriptedGateRunner {
    fn run_verify_command<'a>(
        &'a self,
        worktree_path: &'a Path,
        command_str: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<GateCommandOutput, AppError>> + Send + 'a>> {
        let idx = self.calls.fetch_add(1, Ordering::SeqCst);
        let out = (self.script)(idx, worktree_path, command_str);
        Box::pin(async move { Ok(out) })
    }
}

type RoleHandlerFn =
    Box<dyn Fn(&RoleInvocationContext) -> Result<RoleExecutionOutput, AppError> + Send + Sync>;

struct FnRoleRunner {
    handler: RoleHandlerFn,
}

impl OptimizerRoleRunner for FnRoleRunner {
    fn execute_role<'a>(
        &'a self,
        ctx: &'a RoleInvocationContext,
    ) -> Pin<Box<dyn Future<Output = Result<RoleExecutionOutput, AppError>> + Send + 'a>> {
        let res = (self.handler)(ctx);
        Box::pin(async move { res })
    }
}

fn ok_out(raw: impl Into<String>, ts: i64) -> Result<RoleExecutionOutput, AppError> {
    Ok(RoleExecutionOutput {
        raw_output: raw.into(),
        last_activity_ms: ts,
        completed_at_ms: Some(ts),
    })
}

fn assert_zero_worktree_residue(repo: &Path) {
    let wt_list = run_git(repo, &["worktree", "list", "--porcelain"]);
    assert_eq!(
        wt_list.matches("worktree ").count(),
        1,
        "expected zero lingering sandbox worktrees, got:\n{wt_list}"
    );
    let branches = run_git(repo, &["branch", "--list", "cc/opt-*"]);
    assert!(
        branches.is_empty(),
        "expected zero lingering cc/opt-* branches, got: {branches}"
    );
}

#[tokio::test]
async fn s41_readonly_blake3_guard_and_zero_byte_empty_output_guard() {
    let dir = temp_test_dir("cc-s41-ro");
    let repo = dir.join("repo");
    init_sample_repo(&repo);

    let store = Arc::new(SqliteHostStore::open_in_memory("host-s41").unwrap());
    let runtime = Arc::new(OptimizerPipelineRuntimeState::new());
    let redactor = SecretRedactor::new();
    let safety = ConstitutionalSafetyGuard::new();
    let gate_runner = ScriptedGateRunner::always_pass();
    seed_project_and_tree(&store, "proj-ro", &repo, OptimizationSurfaceKind::BackendState).await;

    // 1. Each read-only role (Scanner, Architect, Reviewer) mutating a file triggers
    //    ErrorCode::OptimizerReadonlyRoleMutated and cleans up worktree + branch with 0 residue!
    for rogue_role in [
        OptimizationRole::Scanner,
        OptimizationRole::Architect,
        OptimizationRole::Reviewer,
    ] {
        let runner = FnRoleRunner {
            handler: Box::new(move |ctx| {
                if ctx.role == rogue_role {
                    std::fs::write(
                        ctx.worktree_path.join("src/rogue.rs"),
                        "// illegal write by readonly role\n",
                    )
                    .unwrap();
                }
                match ctx.role {
                    OptimizationRole::Scanner => ok_out(
                        "<SCAN_REPORT_JSON>{\"healthy_noop\":false,\"summary\":\"scan\"}</SCAN_REPORT_JSON>",
                        2_000,
                    ),
                    OptimizationRole::Architect => ok_out(
                        "<ARCH_PLAN_JSON>{\"whitelist_files\":[\"src/lib.rs\"],\"summary\":\"plan\"}</ARCH_PLAN_JSON>",
                        2_001,
                    ),
                    OptimizationRole::Implementer => {
                        std::fs::write(
                            ctx.worktree_path.join("src/lib.rs"),
                            "pub fn add(a: i32, b: i32) -> i32 { a.saturating_add(b) }\n",
                        )
                        .unwrap();
                        ok_out("implemented saturating_add", 2_002)
                    }
                    OptimizationRole::Reviewer => ok_out(
                        "<REVIEW_VERDICT_JSON>{\"verdict\":\"PASS\",\"summary\":\"ok\"}</REVIEW_VERDICT_JSON>",
                        2_003,
                    ),
                    OptimizationRole::Tester => ok_out(
                        "<TESTER_VERDICT_JSON>{\"verdict\":\"PASS\",\"summary\":\"ok\"}</TESTER_VERDICT_JSON>",
                        2_004,
                    ),
                    OptimizationRole::Evolver => ok_out(
                        "<EVOLVER_FEEDBACK_JSON>{\"lesson\":\"none\",\"summary\":\"ok\"}</EVOLVER_FEEDBACK_JSON>",
                        2_005,
                    ),
                }
            }),
        };

        let err = execute_start_optimization_run(
            store.as_ref(),
            &runtime,
            &runner,
            &gate_runner,
            &safety,
            &redactor,
            "host-s41",
            Uuid::now_v7(),
            "pub-s41",
            StartOptimizationRunInput {
                project_id: "proj-ro".into(),
                target_node_key: Some("l3-slice-1".into()),
                force: true,
            },
            &default_triple(),
            2_000,
        )
        .await
        .expect_err("rogue readonly mutation MUST abort");
        assert_eq!(err.code, ErrorCode::OptimizerReadonlyRoleMutated);
        assert_zero_worktree_residue(&repo);
    }

    let runs = store.list_optimization_runs("proj-ro", 10).await.unwrap();
    assert_eq!(runs.len(), 3);
    assert!(runs
        .iter()
        .all(|r| r.disposition == OptimizationRunDisposition::ReadonlyMutated));

    // 2. 0-byte / whitespace-only output from Scanner MUST NEVER be treated as HEALTHY_NOOP:
    //    - With no fallback: fails with TurnExecutionFailed and cleans up sandbox with 0 residue!
    let empty_runner = FnRoleRunner {
        handler: Box::new(|_| ok_out("   \n\t  ", 3_000)),
    };
    let empty_err = execute_start_optimization_run(
        store.as_ref(),
        &runtime,
        &empty_runner,
        &gate_runner,
        &safety,
        &redactor,
        "host-s41",
        Uuid::now_v7(),
        "pub-s41",
        StartOptimizationRunInput {
            project_id: "proj-ro".into(),
            target_node_key: Some("l3-slice-1".into()),
            force: true,
        },
        &default_triple(),
        3_000,
    )
    .await
    .expect_err("0-byte output must be rejected");
    assert_eq!(empty_err.code, ErrorCode::TurnExecutionFailed);
    assert_zero_worktree_residue(&repo);

    //    - With Tier-2 fallback configured: rotates off 0-byte primary to Tier-2 fallback without mutating primary config!
    let mut cfg = ProjectOptimizationConfigDto::default_for_project("proj-ro");
    cfg.role_overrides = vec![OptimizationRoleOverrideDto {
        role: OptimizationRole::Scanner,
        triple: ExecutorTriple {
            harness: HarnessKind::Claude,
            model_id: "primary-empty".into(),
            effort: EffortLevel::Medium,
        },
    }];
    cfg.fallback_triples = vec![ExecutorTriple {
        harness: HarnessKind::Codex,
        model_id: "fallback-healthy".into(),
        effort: EffortLevel::Medium,
    }];
    store
        .update_project_optimization_config_idempotent(
            Uuid::now_v7(),
            "pub-s41",
            cfg.clone(),
            3_100,
        )
        .await
        .unwrap();

    let rotating_runner = FnRoleRunner {
        handler: Box::new(|ctx| {
            if ctx.triple.model_id == "primary-empty" {
                ok_out("", 3_200)
            } else {
                ok_out(
                    "<SCAN_REPORT_JSON>{\"healthy_noop\":true,\"summary\":\"fallback verified healthy\"}</SCAN_REPORT_JSON>",
                    3_200,
                )
            }
        }),
    };
    let rot_out = execute_start_optimization_run(
        store.as_ref(),
        &runtime,
        &rotating_runner,
        &gate_runner,
        &safety,
        &redactor,
        "host-s41",
        Uuid::now_v7(),
        "pub-s41",
        StartOptimizationRunInput {
            project_id: "proj-ro".into(),
            target_node_key: Some("l3-slice-1".into()),
            force: true,
        },
        &default_triple(),
        3_200,
    )
    .await
    .expect("rotation to tier 2 succeeds");
    match rot_out {
        OptimizationPipelineOutcome::Applied { run, .. } => {
            assert_eq!(run.disposition, OptimizationRunDisposition::HealthyNoop);
            assert_eq!(run.role_receipts[0].tier_used, 2);
            assert_eq!(run.role_receipts[0].triple.model_id, "fallback-healthy");
        }
        other => panic!("unexpected outcome: {other:?}"),
    }
    // Primary config remains untouched!
    let cfg_after = store.get_project_optimization_config("proj-ro").await.unwrap();
    assert_eq!(cfg_after.role_overrides[0].triple.model_id, "primary-empty");
    assert_zero_worktree_residue(&repo);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn s41_architect_4_file_cap_lenient_quotes_incremental_rework_tester_shortcut_and_heartbeat() {
    let dir = temp_test_dir("cc-s41-loop");
    let repo = dir.join("repo");
    init_sample_repo(&repo);

    // 1. Direct lenient unescaped-quote JSON state machine check
    #[derive(Debug, Deserialize, PartialEq)]
    struct QuoteTest {
        summary: String,
    }
    let broken_json = r#"<SCAN_REPORT_JSON>{"summary": "Fix "broken" quote in "parser" safely"}</SCAN_REPORT_JSON>"#;
    let parsed: QuoteTest = extract_tagged_json_lenient(broken_json, "SCAN_REPORT_JSON", None)
        .expect("lenient parse")
        .expect("some");
    assert_eq!(parsed.summary, "Fix \"broken\" quote in \"parser\" safely");

    // 2. Direct activity-heartbeat dynamic timeout evaluator checks (8m / 35m / 60m & 120m / 160m)
    let t0 = 1_000_000i64;
    let min = 60_000i64;
    assert_eq!(
        evaluate_stage_timeout(t0, t0 + 36 * min, t0 + 40 * min),
        HeartbeatTimeoutVerdict::Active,
        "active streaming past 35m with only 4m silence MUST stay Active"
    );
    assert_eq!(
        evaluate_stage_timeout(t0, t0 + 27 * min, t0 + 36 * min),
        HeartbeatTimeoutVerdict::SoftTimeoutSilent,
        "silent >= 8m past 35m triggers soft timeout"
    );
    assert_eq!(
        evaluate_stage_timeout(t0, t0 + 59 * min, t0 + 60 * min),
        HeartbeatTimeoutVerdict::HardTimeoutExceeded,
        "60m hard timeout fires even with recent activity"
    );
    assert_eq!(
        evaluate_run_timeout(t0, t0 + 111 * min, t0 + 120 * min),
        HeartbeatTimeoutVerdict::SoftTimeoutSilent
    );
    assert_eq!(
        evaluate_run_timeout(t0, t0 + 159 * min, t0 + 160 * min),
        HeartbeatTimeoutVerdict::HardTimeoutExceeded
    );

    let store = Arc::new(SqliteHostStore::open_in_memory("host-s41").unwrap());
    let runtime = Arc::new(OptimizerPipelineRuntimeState::new());
    let redactor = SecretRedactor::new();
    let safety = ConstitutionalSafetyGuard::new();
    seed_project_and_tree(&store, "proj-loop", &repo, OptimizationSurfaceKind::BackendState).await;

    // 3. Architect > 4 production files is hard-rejected with OPTIMIZER_GATE_FAILED & 0 residue!
    let too_many_runner = FnRoleRunner {
        handler: Box::new(|ctx| match ctx.role {
            OptimizationRole::Scanner => ok_out(
                "<SCAN_REPORT_JSON>{\"healthy_noop\":false,\"summary\":\"found issue\"}</SCAN_REPORT_JSON>",
                5_000,
            ),
            OptimizationRole::Architect => ok_out(
                "<ARCH_PLAN_JSON>{\"whitelist_files\":[\"src/a.rs\",\"src/b.rs\",\"src/c.rs\",\"src/d.rs\",\"src/e.rs\"],\"summary\":\"too wide\"}</ARCH_PLAN_JSON>",
                5_001,
            ),
            _ => unreachable!("pipeline must stop at Architect cap"),
        }),
    };
    let cap_err = execute_start_optimization_run(
        store.as_ref(),
        &runtime,
        &too_many_runner,
        &ScriptedGateRunner::always_pass(),
        &safety,
        &redactor,
        "host-s41",
        Uuid::now_v7(),
        "pub-s41",
        StartOptimizationRunInput {
            project_id: "proj-loop".into(),
            target_node_key: Some("l3-slice-1".into()),
            force: true,
        },
        &default_triple(),
        5_000,
    )
    .await
    .expect_err(">4 prod files must fail");
    assert_eq!(cap_err.code, ErrorCode::OptimizerGateFailed);
    assert_zero_worktree_residue(&repo);

    // 4. Full rework loop proving:
    //    - Unescaped quotes in <SCAN_REPORT_JSON> + <DEFERRED_FINDINGS_JSON> ingestion;
    //    - Round 0: Reviewer PASS -> Tester REWORK -> Gate 4 SKIPPED (call count stays 0!);
    //    - Round 1: Implementer edits delta -> Reviewer receives `incremental_hunks_only == true`
    //      with delta hunks -> Reviewer PASS -> Tester PASS -> Gate 4 fails once ->
    //    - Round 2: Implementer fixes -> Reviewer receives `incremental_hunks_only == true` -> Gate 4 passes!
    let reviewer_incremental_flags: Arc<Mutex<Vec<bool>>> = Arc::new(Mutex::new(Vec::new()));
    let reviewer_flags_clone = Arc::clone(&reviewer_incremental_flags);
    let gate_runner = Arc::new(ScriptedGateRunner {
        calls: AtomicUsize::new(0),
        script: Box::new(|idx, _, _| {
            if idx == 0 {
                // Fail first Gate 4 attempt (round 1) to exercise Gate 4 -> rework round 2
                GateCommandOutput {
                    exit_code: 101,
                    combined_log: "compiling...\nerror[E0308]: mismatched types in src/lib.rs\ntrail noise".into(),
                }
            } else {
                GateCommandOutput {
                    exit_code: 0,
                    combined_log: "ok".into(),
                }
            }
        }),
    });
    let gate_runner_check = Arc::clone(&gate_runner);

    let loop_runner = FnRoleRunner {
        handler: Box::new(move |ctx| match ctx.role {
            OptimizationRole::Scanner => ok_out(
                concat!(
                    r#"<SCAN_REPORT_JSON>{"healthy_noop":false,"summary":"Found "overflow" edge case"}</SCAN_REPORT_JSON>"#,
                    r#"<DEFERRED_FINDINGS_JSON>[{"file_path":"src/other.rs","severity":"medium","title":"orthogonal cleanup","evidence":"defer to backlog"}]</DEFERRED_FINDINGS_JSON>"#
                ),
                10_000,
            ),
            OptimizationRole::Architect => ok_out(
                r#"<ARCH_PLAN_JSON>{"whitelist_files":["src/lib.rs"],"summary":"Use "saturating_add" safely"}</ARCH_PLAN_JSON>"#,
                10_001,
            ),
            OptimizationRole::Implementer => {
                let code = match ctx.rework_round {
                    0 => "pub fn add(a: i32, b: i32) -> i32 { a.saturating_add(b) }\n",
                    1 => "pub fn add(a: i32, b: i32) -> i32 {\n    // round1 delta\n    a.saturating_add(b)\n}\n",
                    _ => "pub fn add(a: i32, b: i32) -> i32 {\n    // round2 final fix\n    a.saturating_add(b)\n}\n",
                };
                std::fs::write(ctx.worktree_path.join("src/lib.rs"), code).unwrap();
                ok_out(format!("implementer round {}", ctx.rework_round), 10_002)
            }
            OptimizationRole::Reviewer => {
                reviewer_flags_clone
                    .lock()
                    .unwrap()
                    .push(ctx.incremental_hunks_only);
                if ctx.rework_round >= 1 {
                    let inc = ctx.incremental_diff.as_deref().unwrap_or("");
                    assert!(
                        inc.contains("round1 delta") || inc.contains("round2 final fix"),
                        "incremental diff must contain delta hunk, got: {inc}"
                    );
                }
                ok_out(
                    r#"<REVIEW_VERDICT_JSON>{"verdict":"PASS","summary":"clean"}</REVIEW_VERDICT_JSON>"#,
                    10_003,
                )
            }
            OptimizationRole::Tester => {
                if ctx.rework_round == 0 {
                    // Round 0 Tester REWORK must skip Gate 4!
                    assert_eq!(gate_runner_check.call_count(), 0);
                    ok_out(
                        r#"<TESTER_VERDICT_JSON>{"verdict":"REWORK","summary":"needs comment","feedback":"add round1 delta"}</TESTER_VERDICT_JSON>"#,
                        10_004,
                    )
                } else {
                    ok_out(
                        r#"<TESTER_VERDICT_JSON>{"verdict":"PASS","summary":"tests pass"}</TESTER_VERDICT_JSON>"#,
                        10_004,
                    )
                }
            }
            OptimizationRole::Evolver => ok_out(
                r#"<EVOLVER_FEEDBACK_JSON>{"lesson":"Prefer "saturating_add" for arithmetic safety","summary":"recorded"}</EVOLVER_FEEDBACK_JSON>"#,
                10_005,
            ),
        }),
    };

    let outcome = execute_start_optimization_run(
        store.as_ref(),
        &runtime,
        &loop_runner,
        gate_runner.as_ref(),
        &safety,
        &redactor,
        "host-s41",
        Uuid::now_v7(),
        "pub-s41",
        StartOptimizationRunInput {
            project_id: "proj-loop".into(),
            target_node_key: Some("l3-slice-1".into()),
            force: true,
        },
        &default_triple(),
        10_000,
    )
    .await
    .expect("rework loop succeeds on round 2");

    match outcome {
        OptimizationPipelineOutcome::Applied { run, .. } => {
            assert_eq!(run.disposition, OptimizationRunDisposition::ReviewReady);
            assert_eq!(run.rework_round, 2);
            // Gate 4 was called ONLY in round 1 (failed) and round 2 (passed) — NEVER in round 0!
            assert_eq!(gate_runner.call_count(), 2);
        }
        other => panic!("unexpected outcome: {other:?}"),
    }

    // Reviewer flags: Round 0 = full diff (`false`), Round 1 & 2 = incremental hunks (`true`, `true`)!
    assert_eq!(
        *reviewer_incremental_flags.lock().unwrap(),
        vec![false, true, true]
    );

    // Deferred orthogonal finding from Scanner was ingested into Findings Backlog!
    let findings = store
        .list_optimization_findings("proj-loop", Some(OptimizationFindingStatus::Open), None)
        .await
        .unwrap();
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].file_path, "src/other.rs");
    assert_eq!(findings[0].source, OptimizationFindingSource::DeferredOrthogonal);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn s41_anti_deadlock_four_gates_root_cause_redaction_and_zero_residue_discard() {
    let dir = temp_test_dir("cc-s41-gates");
    let repo = dir.join("repo");
    init_sample_repo(&repo);
    let redactor = SecretRedactor::new();
    let safety = ConstitutionalSafetyGuard::new();
    let pass_runner = ScriptedGateRunner::always_pass();

    // 1. BackendState with ONLY Rust files passes Gate 2 (zero Catch-22 UI deadlock!)
    let backend_eval = evaluate_four_gates(FourGateInput {
        worktree_path: &repo,
        surface_kind: OptimizationSurfaceKind::BackendState,
        arch_consolidation: false,
        architect_whitelist: &["src/lib.rs".into()],
        slice_allowed_paths: &["src/".into()],
        fast_verify_commands: &["cargo test --lib".into()],
        changed_files: &[ChangedFileDiffStat {
            rel_path: "src/lib.rs".into(),
            additions: 20,
            deletions: 5,
        }],
        unified_diff: "+pub fn clean() {}\n",
        safety_guard: &safety,
        cmd_runner: &pass_runner,
        redactor: &redactor,
        run_gate4: true,
    })
    .await
    .unwrap();
    assert!(backend_eval.all_passed, "BackendState must not deadlock on UI check");

    // 2. UiUx with ONLY test files (0 frontend prod files) is BLOCKED by Gate 2!
    let ui_test_only = evaluate_four_gates(FourGateInput {
        worktree_path: &repo,
        surface_kind: OptimizationSurfaceKind::UiUx,
        arch_consolidation: false,
        architect_whitelist: &["apps/client/src/features/demo/DemoView.tsx".into()],
        slice_allowed_paths: &["apps/client/src/features/demo/".into()],
        fast_verify_commands: &["npm run typecheck".into()],
        changed_files: &[ChangedFileDiffStat {
            rel_path: "apps/client/src/features/demo/DemoView.test.tsx".into(),
            additions: 30,
            deletions: 0,
        }],
        unified_diff: "+test('dummy', () => {});\n",
        safety_guard: &safety,
        cmd_runner: &pass_runner,
        redactor: &redactor,
        run_gate4: true,
    })
    .await
    .unwrap();
    assert!(!ui_test_only.all_passed);
    assert!(!ui_test_only.checks[1].passed, "UiUx test-only must fail Gate 2");

    // 3. UiUx whitelisting DemoView.tsx automatically allows co-located DemoView.css in Gate 1!
    let ui_css_ok = evaluate_four_gates(FourGateInput {
        worktree_path: &repo,
        surface_kind: OptimizationSurfaceKind::UiUx,
        arch_consolidation: false,
        architect_whitelist: &["apps/client/src/features/demo/DemoView.tsx".into()],
        slice_allowed_paths: &["apps/client/src/features/demo/".into()],
        fast_verify_commands: &["npm run typecheck".into()],
        changed_files: &[
            ChangedFileDiffStat {
                rel_path: "apps/client/src/features/demo/DemoView.tsx".into(),
                additions: 12,
                deletions: 2,
            },
            ChangedFileDiffStat {
                rel_path: "apps/client/src/features/demo/DemoView.css".into(),
                additions: 18,
                deletions: 0,
            },
        ],
        unified_diff: "+.demo { opacity: 1; }\n",
        safety_guard: &safety,
        cmd_runner: &pass_runner,
        redactor: &redactor,
        run_gate4: true,
    })
    .await
    .unwrap();
    assert!(ui_css_ok.all_passed, "co-located .css must be auto-allowed by Gate 1");

    // 4. Gate 3 exempts test LoC from production net LoC cap (within 3x total ceiling)!
    let test_loc_exempt = evaluate_four_gates(FourGateInput {
        worktree_path: &repo,
        surface_kind: OptimizationSurfaceKind::BackendState,
        arch_consolidation: false,
        architect_whitelist: &["src/lib.rs".into()],
        slice_allowed_paths: &["src/".into(), "tests/".into()],
        fast_verify_commands: &["cargo test --lib".into()],
        changed_files: &[
            ChangedFileDiffStat {
                rel_path: "src/lib.rs".into(),
                additions: 40,
                deletions: 0,
            },
            ChangedFileDiffStat {
                rel_path: "tests/unit_test.rs".into(),
                additions: 400,
                deletions: 0,
            },
        ],
        unified_diff: "+pub fn ok() {}\n",
        safety_guard: &safety,
        cmd_runner: &pass_runner,
        redactor: &redactor,
        run_gate4: true,
    })
    .await
    .unwrap();
    assert!(test_loc_exempt.all_passed);
    assert_eq!(test_loc_exempt.net_prod_loc, 40);

    // 5. Gate 2 blocks synthetic secret AND line-anchored Cookie header in added diff lines,
    //    AND Gate 1 blocks `../` path traversal into `.github/workflows/` / `.css` escape / `.git`!
    let synthetic_secret = format!("{}{}", "sk", "-s41secretleak999999999999999999");
    let secret_eval = evaluate_four_gates(FourGateInput {
        worktree_path: &repo,
        surface_kind: OptimizationSurfaceKind::BackendState,
        arch_consolidation: false,
        architect_whitelist: &["src/lib.rs".into()],
        slice_allowed_paths: &["src/".into()],
        fast_verify_commands: &["cargo test --lib".into()],
        changed_files: &[ChangedFileDiffStat {
            rel_path: "src/lib.rs".into(),
            additions: 1,
            deletions: 0,
        }],
        unified_diff: &format!("+const KEY: &str = \"{synthetic_secret}\";\n"),
        safety_guard: &safety,
        cmd_runner: &pass_runner,
        redactor: &redactor,
        run_gate4: true,
    })
    .await
    .unwrap();
    assert!(!secret_eval.all_passed);
    assert!(!secret_eval.checks[1].passed, "Gate 2 must block secret leak");

    let cookie_eval = evaluate_four_gates(FourGateInput {
        worktree_path: &repo,
        surface_kind: OptimizationSurfaceKind::BackendState,
        arch_consolidation: false,
        architect_whitelist: &["src/lib.rs".into()],
        slice_allowed_paths: &["src/".into()],
        fast_verify_commands: &["cargo test --lib".into()],
        changed_files: &[ChangedFileDiffStat {
            rel_path: "src/lib.rs".into(),
            additions: 1,
            deletions: 0,
        }],
        unified_diff: "+Cookie: session_id=supersecretvalue1234567890\n",
        safety_guard: &safety,
        cmd_runner: &pass_runner,
        redactor: &redactor,
        run_gate4: true,
    })
    .await
    .unwrap();
    assert!(!cookie_eval.all_passed);
    assert!(!cookie_eval.checks[1].passed, "Gate 2 must block line-anchored Cookie header");

    for bad_path in [
        "src/../.github/workflows/ci.yml",
        "./.github/workflows/ci.yml",
        "apps/client/src/features/demo/../../../evil.css",
        ".git",
    ] {
        let trav_eval = evaluate_four_gates(FourGateInput {
            worktree_path: &repo,
            surface_kind: OptimizationSurfaceKind::BackendState,
            arch_consolidation: false,
            architect_whitelist: &["src/".into(), "apps/client/src/features/demo/DemoView.tsx".into()],
            slice_allowed_paths: &["src/".into(), "apps/client/src/features/demo/".into()],
            fast_verify_commands: &["cargo test --lib".into()],
            changed_files: &[ChangedFileDiffStat {
                rel_path: bad_path.into(),
                additions: 1,
                deletions: 0,
            }],
            unified_diff: "+evil\n",
            safety_guard: &safety,
            cmd_runner: &pass_runner,
            redactor: &redactor,
            run_gate4: true,
        })
        .await
        .unwrap();
        assert!(!trav_eval.all_passed, "Gate 1 must block {bad_path}");
        assert!(!trav_eval.checks[0].passed, "Gate 1 check must fail for {bad_path}");
    }

    // 6. Root-cause extractor prioritizes error[E...] / FAIL over long tail noise & redacts secrets!
    let noisy_log = format!(
        "line 1 ok\nerror[E0308]: mismatched types token {synthetic_secret}\n  --> src/lib.rs:4:5\n{}",
        "trailing noise line\n".repeat(80)
    );
    let excerpt = extract_root_cause_excerpt(&noisy_log, &redactor);
    assert!(excerpt.contains("error[E0308]"));
    assert!(!excerpt.contains(&synthetic_secret));
    assert!(excerpt.contains("[REDACTED]"));

    // 7. End-to-end Gate 4 failure via MinimalTaskStreamPump discards sandbox with 0 residue,
    //    persists redacted root-cause & diff snapshot, and leaks 0 secrets to replay_since & FTS5!
    let store = Arc::new(SqliteHostStore::open_in_memory("host-s41").unwrap());
    seed_project_and_tree(&store, "proj-fail", &repo, OptimizationSurfaceKind::BackendState).await;
    let mut cfg = ProjectOptimizationConfigDto::default_for_project("proj-fail");
    cfg.max_rework_rounds = 0;
    store
        .update_project_optimization_config_idempotent(Uuid::now_v7(), "pub-s41", cfg, 1_500)
        .await
        .unwrap();

    let sec_for_log = synthetic_secret.clone();
    let failing_gate = Arc::new(ScriptedGateRunner {
        calls: AtomicUsize::new(0),
        script: Box::new(move |_, _, _| GateCommandOutput {
            exit_code: 101,
            combined_log: format!(
                "FAIL src/lib.rs assertion failed with {sec_for_log}\n{}",
                "tail\n".repeat(40)
            ),
        }),
    });
    let sec_for_impl = synthetic_secret.clone();
    let ok_roles = Arc::new(FnRoleRunner {
        handler: Box::new(move |ctx| match ctx.role {
            OptimizationRole::Scanner => ok_out(
                "<SCAN_REPORT_JSON>{\"healthy_noop\":false,\"summary\":\"scan\"}</SCAN_REPORT_JSON>",
                2_000,
            ),
            OptimizationRole::Architect => ok_out(
                "<ARCH_PLAN_JSON>{\"whitelist_files\":[\"src/lib.rs\"],\"summary\":\"plan\"}</ARCH_PLAN_JSON>",
                2_001,
            ),
            OptimizationRole::Implementer => {
                std::fs::write(
                    ctx.worktree_path.join("src/lib.rs"),
                    "pub fn add(a: i32, b: i32) -> i32 { a + b + 1 }\n",
                )
                .unwrap();
                // Place synthetic secret straddling the 160-char summary boundary to verify redact-before-truncate!
                let boundary_payload = format!("{} {sec_for_impl}", "a".repeat(150));
                ok_out(boundary_payload, 2_002)
            }
            OptimizationRole::Reviewer => ok_out(
                "<REVIEW_VERDICT_JSON>{\"verdict\":\"PASS\",\"summary\":\"ok\"}</REVIEW_VERDICT_JSON>",
                2_003,
            ),
            OptimizationRole::Tester => ok_out(
                "<TESTER_VERDICT_JSON>{\"verdict\":\"PASS\",\"summary\":\"ok\"}</TESTER_VERDICT_JSON>",
                2_004,
            ),
            OptimizationRole::Evolver => ok_out(
                "<EVOLVER_FEEDBACK_JSON>{\"lesson\":\"\",\"summary\":\"ok\"}</EVOLVER_FEEDBACK_JSON>",
                2_005,
            ),
        }),
    });

    let mock = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Claude,
        MockScenarioId::HappyStream,
    ));
    let pump = MinimalTaskStreamPump::new("host-s41", Arc::clone(&store), mock)
        .with_optimizer_runners(ok_roles, failing_gate);
    let err = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-s41".into(),
                client_pubkey_hex: "pub-s41".into(),
                issued_at_ms: 2_000,
                command: ClientCommand::StartOptimizationRun {
                    input: StartOptimizationRunInput {
                        project_id: "proj-fail".into(),
                        target_node_key: Some("l3-slice-1".into()),
                        force: true,
                    },
                },
                ed25519_sig_hex: None,
            },
            2_000,
        )
        .await
        .expect_err("Gate 4 failure must return OptimizerGateFailed");
    assert_eq!(err.code, ErrorCode::OptimizerGateFailed);
    assert_zero_worktree_residue(&repo);

    store.flush_fts().await.unwrap();
    let replayed = serde_json::to_string(&store.replay_since(0, 200).await.unwrap()).unwrap();
    assert!(!replayed.contains(&synthetic_secret));
    assert!(
        !replayed.contains(&synthetic_secret[..12]),
        "redact-before-truncate must prevent partial secret prefix leak across 160-char boundary"
    );
    assert!(store.search_events(&synthetic_secret, None, 20).await.unwrap().is_empty());
    let snap = pump.optimization_console_snapshot("proj-fail", 2_100).await.unwrap();
    assert_eq!(snap.recent_runs.len(), 1);
    assert_eq!(snap.recent_runs[0].disposition, OptimizationRunDisposition::GateFailed);
    assert!(snap.recent_runs[0].has_diff_snapshot);
    assert!(
        snap.recent_runs[0]
            .root_cause_excerpt
            .as_deref()
            .unwrap_or("")
            .contains("FAIL src/lib.rs")
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn s41_dual_track_merge_dirty_downgrade_concurrent_race_three_tier_diff_and_evolver() {
    let dir = temp_test_dir("cc-s41-merge");
    let repo = dir.join("repo");
    init_sample_repo(&repo);

    let store = Arc::new(SqliteHostStore::open_in_memory("host-s41").unwrap());
    let runtime = Arc::new(OptimizerPipelineRuntimeState::new());
    let redactor = SecretRedactor::new();
    let safety = ConstitutionalSafetyGuard::new();
    let pass_gate = ScriptedGateRunner::always_pass();
    seed_project_and_tree(&store, "proj-merge", &repo, OptimizationSurfaceKind::BackendState).await;

    // Enable auto_merge_low_risk
    let mut cfg = ProjectOptimizationConfigDto::default_for_project("proj-merge");
    cfg.auto_merge_low_risk = true;
    store
        .update_project_optimization_config_idempotent(Uuid::now_v7(), "pub-s41", cfg, 1_500)
        .await
        .unwrap();

    // Seed 2 findings: 1 on `src/lib.rs` (touched -> Resolved) and 1 on `src/other.rs` (untouched -> Released Open)
    for (path, title) in [
        ("src/lib.rs", "add overflow risk"),
        ("src/other.rs", "other file untouched"),
    ] {
        store
            .upsert_optimization_finding_idempotent(
                Uuid::now_v7(),
                "pub-s41",
                OptimizationFindingDto {
                    finding_id: format!("find-{}", Uuid::now_v7()),
                    project_id: "proj-merge".into(),
                    node_key: "l3-slice-1".into(),
                    file_path: path.into(),
                    fingerprint: format!("fp-{path}"),
                    severity: OptimizationFindingSeverity::High,
                    source: OptimizationFindingSource::BroadScan,
                    title: title.into(),
                    evidence: "evidence".into(),
                    status: OptimizationFindingStatus::Open,
                    claimed_by_run_id: None,
                    attempt_count: 0,
                    created_at_ms: 1_600,
                    updated_at_ms: 1_600,
                },
                1_600,
            )
            .await
            .unwrap();
    }

    let make_clean_runner = |new_line: &'static str| FnRoleRunner {
        handler: Box::new(move |ctx| match ctx.role {
            OptimizationRole::Scanner => ok_out(
                "<SCAN_REPORT_JSON>{\"healthy_noop\":false,\"summary\":\"scan\"}</SCAN_REPORT_JSON>",
                2_000,
            ),
            OptimizationRole::Architect => ok_out(
                "<ARCH_PLAN_JSON>{\"whitelist_files\":[\"src/lib.rs\"],\"summary\":\"plan\"}</ARCH_PLAN_JSON>",
                2_001,
            ),
            OptimizationRole::Implementer => {
                std::fs::write(ctx.worktree_path.join("src/lib.rs"), new_line).unwrap();
                ok_out("implemented cleanly", 2_002)
            }
            OptimizationRole::Reviewer => ok_out(
                "<REVIEW_VERDICT_JSON>{\"verdict\":\"PASS\",\"summary\":\"ok\"}</REVIEW_VERDICT_JSON>",
                2_003,
            ),
            OptimizationRole::Tester => ok_out(
                "<TESTER_VERDICT_JSON>{\"verdict\":\"PASS\",\"summary\":\"ok\"}</TESTER_VERDICT_JSON>",
                2_004,
            ),
            OptimizationRole::Evolver => ok_out(
                "<EVOLVER_FEEDBACK_JSON>{\"lesson\":\"Always prefer checked arithmetic on host boundaries\",\"summary\":\"distilled\"}</EVOLVER_FEEDBACK_JSON>",
                2_005,
            ),
        }),
    };

    // 1. Clean low-risk BackendState -> AutoMerged + touched finding resolved + untouched released + Evolver -> System 1!
    let auto_out = execute_start_optimization_run(
        store.as_ref(),
        &runtime,
        &make_clean_runner("pub fn add(a: i32, b: i32) -> i32 { a.saturating_add(b) }\n"),
        &pass_gate,
        &safety,
        &redactor,
        "host-s41",
        Uuid::now_v7(),
        "pub-s41",
        StartOptimizationRunInput {
            project_id: "proj-merge".into(),
            target_node_key: Some("l3-slice-1".into()),
            force: true,
        },
        &default_triple(),
        2_000,
    )
    .await
    .expect("auto merge succeeds");
    let auto_run_id = match auto_out {
        OptimizationPipelineOutcome::Applied { run, .. } => {
            assert_eq!(run.disposition, OptimizationRunDisposition::AutoMerged);
            assert!(run.merge_commit_sha.is_some());
            assert!(run.has_diff_snapshot);
            run.run_id
        }
        other => panic!("expected AutoMerged, got {other:?}"),
    };
    assert_zero_worktree_residue(&repo);
    assert!(
        std::fs::read_to_string(repo.join("src/lib.rs"))
            .unwrap()
            .contains("saturating_add")
    );

    // Findings settlement: src/lib.rs resolved, src/other.rs released back to Open!
    let open_after_auto = store
        .list_optimization_findings("proj-merge", Some(OptimizationFindingStatus::Open), None)
        .await
        .unwrap();
    assert_eq!(open_after_auto.len(), 1);
    assert_eq!(open_after_auto[0].file_path, "src/other.rs");

    // Evolver fed lesson back into System 1 `learning_episodes`!
    let episodes = store.list_learning_episodes(None, 50).await.unwrap();
    assert!(
        episodes
            .iter()
            .any(|e| e.sanitized_text.contains("checked arithmetic")),
        "Evolver lesson must feed System 1 learning_episodes"
    );

    // 3-Tier Diff Tier 2 (OfflineSnapshot) -> clear DB snapshot -> Tier 3 (MergeCommitBackfill) -> Tier 2 cached!
    let tier2 = get_optimization_diff(store.as_ref(), &redactor, "host-s41", &auto_run_id)
        .await
        .unwrap();
    assert_eq!(tier2.tier, OptimizationDiffTier::OfflineSnapshot);
    assert!(tier2.unified_diff.contains("saturating_add"));

    store
        .backfill_optimization_run_diff_snapshot(&auto_run_id, String::new())
        .await
        .unwrap();
    let tier3 = get_optimization_diff(store.as_ref(), &redactor, "host-s41", &auto_run_id)
        .await
        .unwrap();
    assert_eq!(tier3.tier, OptimizationDiffTier::MergeCommitBackfill);
    assert!(tier3.unified_diff.contains("saturating_add"));
    let tier2_cached = get_optimization_diff(store.as_ref(), &redactor, "host-s41", &auto_run_id)
        .await
        .unwrap();
    assert_eq!(tier2_cached.tier, OptimizationDiffTier::OfflineSnapshot);

    // 2. Dirty overlap in main_dir auto-downgrades low-risk run to ReviewReady preserving dirty user edit!
    std::fs::write(
        repo.join("src/lib.rs"),
        "// user unsaved local edit\npub fn add(a: i32, b: i32) -> i32 { a.saturating_add(b) }\n",
    )
    .unwrap();
    let downgrade_out = execute_start_optimization_run(
        store.as_ref(),
        &runtime,
        &make_clean_runner("pub fn add(a: i32, b: i32) -> i32 { a.wrapping_add(b) }\n"),
        &pass_gate,
        &safety,
        &redactor,
        "host-s41",
        Uuid::now_v7(),
        "pub-s41",
        StartOptimizationRunInput {
            project_id: "proj-merge".into(),
            target_node_key: Some("l3-slice-1".into()),
            force: true,
        },
        &default_triple(),
        4_000,
    )
    .await
    .expect("dirty downgrade succeeds");
    let rr_run_id = match downgrade_out {
        OptimizationPipelineOutcome::Applied { run, .. } => {
            assert_eq!(
                run.disposition,
                OptimizationRunDisposition::ReviewReady,
                "dirty main_dir overlap MUST downgrade AutoMerged -> ReviewReady"
            );
            run.run_id
        }
        other => panic!("expected ReviewReady, got {other:?}"),
    };
    // User's unsaved dirty edit is 100% intact!
    assert!(
        std::fs::read_to_string(repo.join("src/lib.rs"))
            .unwrap()
            .contains("user unsaved local edit")
    );

    // Tier 1 Diff: active ReviewReady worktree serves LiveWorktree!
    let tier1 = get_optimization_diff(store.as_ref(), &redactor, "host-s41", &rr_run_id)
        .await
        .unwrap();
    assert_eq!(tier1.tier, OptimizationDiffTier::LiveWorktree);
    assert!(tier1.unified_diff.contains("wrapping_add"));

    // Restore clean main_dir so ApproveOptimizationMerge can merge cleanly in concurrent race!
    run_git(&repo, &["checkout", "--", "src/lib.rs"]);

    // 3. Concurrent ApproveOptimizationMerge vs DiscardOptimizationRun race resolves serially:
    //    exactly 1 wins (Applied) and the loser resolves gracefully as AlreadySettled!
    let (res_approve, res_discard) = tokio::join!(
        execute_approve_optimization_merge(
            store.as_ref(),
            &runtime,
            &redactor,
            "host-s41",
            Uuid::now_v7(),
            "pub-desktop",
            "proj-merge",
            &rr_run_id,
            5_000,
        ),
        execute_discard_optimization_run(
            store.as_ref(),
            &runtime,
            &redactor,
            "host-s41",
            Uuid::now_v7(),
            "pub-ios",
            "proj-merge",
            &rr_run_id,
            Some("discarded on phone"),
            5_001,
        )
    );
    let r1 = res_approve.expect("approve ok");
    let r2 = res_discard.expect("discard ok");
    let applied_count = usize::from(matches!(r1, OptimizationPipelineOutcome::Applied { .. }))
        + usize::from(matches!(r2, OptimizationPipelineOutcome::Applied { .. }));
    let settled_count = usize::from(matches!(r1, OptimizationPipelineOutcome::AlreadySettled { .. }))
        + usize::from(matches!(r2, OptimizationPipelineOutcome::AlreadySettled { .. }));
    assert_eq!(applied_count, 1, "exactly one racer must apply");
    assert_eq!(settled_count, 1, "the second racer must settle cleanly without error");
    assert_zero_worktree_residue(&repo);

    // 4. Verify StreamPump DiscardOptimizationRun E2E cleans up UiUx ReviewReady run cleanly
    let mock = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Claude,
        MockScenarioId::HappyStream,
    ));
    let pump = MinimalTaskStreamPump::new("host-s41", Arc::clone(&store), mock);
    let discard_again = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-s41".into(),
                client_pubkey_hex: "pub-s41".into(),
                issued_at_ms: 6_000,
                command: ClientCommand::DiscardOptimizationRun {
                    project_id: "proj-merge".into(),
                    run_id: rr_run_id,
                    reason: Some("late duplicate discard".into()),
                },
                ed25519_sig_hex: None,
            },
            6_000,
        )
        .await
        .expect("late discard settles cleanly");
    assert!(matches!(discard_again, StreamCommandOutcome::OptimizationMutated { .. }));

    let _ = std::fs::remove_dir_all(&dir);
}
