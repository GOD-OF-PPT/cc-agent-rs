//! `S-40` vertical TDD suite: System 2 hard-capped 3-level Feature Tree, L2 batched micro-spec cards,
//! isolated read-only Findings Backlog (Jaccard >= 0.62 dedup, poison-pill skip, touched-path settlement),
//! non-destructive 5-state remote Git baseline alignment, FoundationBridge & Cold-Zone/2-tier cooldown scheduler.

use cc_adapters::{MockScenarioId, ScriptedMockHarness};
use cc_crypto::SecretRedactor;
use cc_db::{
    HostMutation, HostStore, SqliteHostStore, StoredOptimizationRunRecord,
    validate_feature_tree_nodes,
};
use cc_engine::{
    BroadScanObserver, MinimalTaskStreamPump, RawBroadScanFinding, StreamCommandOutcome,
    align_remote_baseline_non_destructive, build_gate_failure_node_update,
    build_healthy_noop_node_update, build_patch_landed_node_update, ingest_learning_episode,
    run_isolated_readonly_broad_scan, select_next_optimization_node,
    synthesize_third_party_feature_tree,
};
use cc_protocol::{
    AppError, ClientCommand, ClientCommandEnvelope, DomainEvent, ErrorCode,
    FeatureMicroSpecCardDto, HarnessKind, LearningEpisodeSignal, OptimizationFindingSeverity,
    OptimizationFindingStatus, OptimizationRunDisposition, OptimizationSurfaceKind,
    ProjectFeatureNodeDto, ProjectOptimizationConfigDto, RemoteBaselineState, TaskStatus,
};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Command;
use std::sync::Arc;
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

fn init_git_repo_with_commit(dir: &Path) {
    run_git(dir, &["init", "-b", "main"]);
    run_git(dir, &["config", "user.email", "s40-test@cc-agent.local"]);
    run_git(dir, &["config", "user.name", "S40 Test"]);
    std::fs::write(dir.join("README.md"), "# S-40 Test Repo\n").expect("write readme");
    run_git(dir, &["add", "."]);
    run_git(dir, &["commit", "-m", "init"]);
}

async fn seed_project(store: &SqliteHostStore, project_id: &str, repo_path: &Path) {
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "pub-s40",
            HostMutation::RegisterProject {
                project_id: project_id.into(),
                name: format!("Project {project_id}"),
                repo_path: repo_path.to_string_lossy().to_string(),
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
}

struct ScriptedBroadScanner {
    findings: Vec<RawBroadScanFinding>,
    fail_with_error: bool,
}

impl BroadScanObserver for ScriptedBroadScanner {
    fn scan_worktree<'a>(
        &'a self,
        worktree_path: &'a Path,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<RawBroadScanFinding>, AppError>> + Send + 'a>> {
        assert!(
            worktree_path.join("README.md").is_file(),
            "broad scan must run inside valid detached worktree"
        );
        let res = if self.fail_with_error {
            Err(AppError::from_code(ErrorCode::InternalError, None, None)
                .with_summary("simulated scanner error"))
        } else {
            Ok(self.findings.clone())
        };
        Box::pin(async move { res })
    }
}

#[tokio::test]
async fn s40_feature_tree_hard_3_level_cap_builtin_and_third_party_synthesis() {
    let dir = temp_test_dir("cc-s40-tree");
    let cc_repo = dir.join("cc-agent-rs-like");
    std::fs::create_dir_all(cc_repo.join("crates/cc-protocol")).unwrap();
    std::fs::create_dir_all(cc_repo.join("crates/cc-engine")).unwrap();
    std::fs::write(cc_repo.join("crates/cc-protocol/Cargo.toml"), "[package]\nname=\"cc-protocol\"\n").unwrap();
    std::fs::write(cc_repo.join("crates/cc-engine/Cargo.toml"), "[package]\nname=\"cc-engine\"\n").unwrap();

    let store = Arc::new(SqliteHostStore::open_in_memory("host-s40").expect("mem db"));
    seed_project(&store, "proj-cc", &cc_repo).await;

    let mock = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Claude,
        MockScenarioId::HappyStream,
    ));
    let pump = MinimalTaskStreamPump::new("host-s40", Arc::clone(&store), Arc::clone(&mock));

    // 1. Initialize built-in cc-agent-rs full-stack 3-level tree via ClientCommand (idempotent).
    let init_cmd_id = Uuid::now_v7();
    let out = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: init_cmd_id,
                host_id: "host-s40".into(),
                client_pubkey_hex: "pub-s40".into(),
                issued_at_ms: 2_000,
                command: ClientCommand::InitOptimizationFeatureTree {
                    project_id: "proj-cc".into(),
                },
                ed25519_sig_hex: None,
            },
            2_000,
        )
        .await
        .expect("init built-in tree");
    assert!(matches!(out, StreamCommandOutcome::OptimizationMutated { .. }));

    // Duplicate command ID is idempotently ignored.
    let dup = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: init_cmd_id,
                host_id: "host-s40".into(),
                client_pubkey_hex: "pub-s40".into(),
                issued_at_ms: 2_001,
                command: ClientCommand::InitOptimizationFeatureTree {
                    project_id: "proj-cc".into(),
                },
                ed25519_sig_hex: None,
            },
            2_001,
        )
        .await
        .expect("dup init");
    assert!(matches!(dup, StreamCommandOutcome::DuplicateIgnored { .. }));

    let nodes = store
        .list_project_feature_nodes("proj-cc")
        .await
        .expect("list nodes");
    assert!(nodes.iter().all(|n| (1..=3).contains(&n.level)));
    assert!(nodes.iter().any(|n| n.surface_kind == OptimizationSurfaceKind::UiUx));
    assert!(nodes.iter().any(|n| n.surface_kind == OptimizationSurfaceKind::BackendState));
    assert!(nodes.iter().any(|n| n.surface_kind == OptimizationSurfaceKind::HostRuntime));
    // Every L2 carries 2-4 batched micro-spec cards with zero Playwright E2E commands!
    for l2 in nodes.iter().filter(|n| n.level == 2) {
        assert!((2..=4).contains(&l2.micro_specs.len()));
        for card in &l2.micro_specs {
            assert!(!card.fast_verify_commands.is_empty());
            assert!(card.fast_verify_commands.iter().all(|c| {
                let l = c.to_ascii_lowercase();
                !l.contains("playwright") && !l.contains("test:e2e")
            }));
        }
    }

    // 2. Hard-reject level == 4 node AND slow Playwright verify commands!
    let mut bad_level = nodes.clone();
    bad_level.push(ProjectFeatureNodeDto {
        project_id: "proj-cc".into(),
        node_key: "l4-illegal-button".into(),
        parent_key: Some("l3-memory-kernel".into()),
        level: 4,
        title: "非法四级按钮切片".into(),
        summary: "禁止拆至四级".into(),
        surface_kind: OptimizationSurfaceKind::UiUx,
        allowed_paths: vec!["apps/client/src/".into()],
        micro_specs: vec![],
        coverage_runs: 0,
        consecutive_local_patches: 0,
        consecutive_gate_failures: 0,
        failure_blacklist: vec![],
        healthy_cooldown_until_ms: None,
        failure_cooldown_until_ms: None,
        last_run_at_ms: None,
        updated_at_ms: 2_100,
    });
    assert!(validate_feature_tree_nodes("proj-cc", &bad_level).is_err());
    assert!(
        store
            .replace_project_feature_tree_idempotent(
                Uuid::now_v7(),
                "pub-s40",
                "proj-cc",
                bad_level,
                2_100,
            )
            .await
            .is_err()
    );

    let mut bad_cmd = nodes.clone();
    if let Some(l2) = bad_cmd.iter_mut().find(|n| n.level == 2) {
        l2.micro_specs.push(FeatureMicroSpecCardDto {
            card_id: "ms-slow".into(),
            l3_node_key: "l3-memory-kernel".into(),
            title: "forbidden e2e".into(),
            surface_kind: OptimizationSurfaceKind::UiUx,
            allowed_paths: vec!["apps/client/src/".into()],
            neighbor_invariants: vec![],
            fast_verify_commands: vec!["npx playwright test".into()],
        });
    }
    assert!(validate_feature_tree_nodes("proj-cc", &bad_cmd).is_err());

    // L3 must not carry micro_specs, and L2 cannot exceed 4 micro_specs
    let mut bad_l3_specs = nodes.clone();
    if let Some(l3) = bad_l3_specs.iter_mut().find(|n| n.level == 3) {
        l3.micro_specs.push(FeatureMicroSpecCardDto {
            card_id: "ms-illegal-on-l3".into(),
            l3_node_key: l3.node_key.clone(),
            title: "l3 should not own micro specs".into(),
            surface_kind: l3.surface_kind,
            allowed_paths: vec![],
            neighbor_invariants: vec![],
            fast_verify_commands: vec!["cargo test -p cc-protocol --lib".into()],
        });
    }
    assert!(validate_feature_tree_nodes("proj-cc", &bad_l3_specs).is_err());

    // 3. Third-party Git repo auto-synthesizes strictly 3-level tree, handles colliding dir slugs,
    // and strips Playwright scripts!
    let third_party = dir.join("third-party-app");
    std::fs::create_dir_all(third_party.join("src")).unwrap();
    std::fs::create_dir_all(third_party.join("web")).unwrap();
    std::fs::create_dir_all(third_party.join("cmd")).unwrap();
    std::fs::create_dir_all(third_party.join("api_v1")).unwrap();
    std::fs::create_dir_all(third_party.join("api-v1")).unwrap();
    std::fs::create_dir_all(third_party.join("前端")).unwrap();
    std::fs::write(
        third_party.join("package.json"),
        r#"{"scripts":{"typecheck":"tsc --noEmit","test:e2e":"playwright test","test":"vitest run"}}"#,
    )
    .unwrap();
    init_git_repo_with_commit(&third_party);

    let synth = synthesize_third_party_feature_tree("proj-third", &third_party, 3_000);
    assert!(validate_feature_tree_nodes("proj-third", &synth).is_ok());
    assert!(synth.iter().any(|n| n.node_key == "l1-api-v1"));
    assert!(synth.iter().any(|n| n.node_key == "l1-api-v1-2"));
    assert!(synth.iter().all(|n| (1..=3).contains(&n.level)));
    assert!(synth.iter().any(|n| n.surface_kind == OptimizationSurfaceKind::UiUx));
    assert!(synth.iter().any(|n| n.surface_kind == OptimizationSurfaceKind::BackendState));
    assert!(synth.iter().any(|n| n.surface_kind == OptimizationSurfaceKind::HostRuntime));
    for l2 in synth.iter().filter(|n| n.level == 2) {
        for card in &l2.micro_specs {
            assert!(card.fast_verify_commands.iter().all(|c| {
                let l = c.to_ascii_lowercase();
                !l.contains("playwright") && !l.contains("e2e")
            }));
        }
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn s40_isolated_broad_scan_zero_residue_dedup_poison_pill_and_settlement() {
    let dir = temp_test_dir("cc-s40-scan");
    let repo = dir.join("repo");
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::write(repo.join("src/a.rs"), "pub fn a() {}\n").unwrap();
    std::fs::write(repo.join("src/b.rs"), "pub fn b() {}\n").unwrap();
    init_git_repo_with_commit(&repo);

    let store = Arc::new(SqliteHostStore::open_in_memory("host-s40").expect("mem db"));
    let redactor = SecretRedactor::new();
    seed_project(&store, "proj-scan", &repo).await;
    let tree = synthesize_third_party_feature_tree("proj-scan", &repo, 1_000);
    store
        .replace_project_feature_tree_idempotent(Uuid::now_v7(), "pub-s40", "proj-scan", tree, 1_000)
        .await
        .expect("seed tree");

    let synthetic_secret = format!("{}{}", "sk", "-s40synthetic999999999999999999");

    // 1. Failing scanner still cleans up temporary detached worktree with 0 residue!
    let failing = ScriptedBroadScanner {
        findings: vec![],
        fail_with_error: true,
    };
    assert!(
        run_isolated_readonly_broad_scan(
            store.as_ref(),
            &failing,
            &redactor,
            "host-s40",
            "proj-scan",
            &repo,
            1_500,
        )
        .await
        .is_err()
    );
    let wt_list_after_err = run_git(&repo, &["worktree", "list", "--porcelain"]);
    assert_eq!(
        wt_list_after_err.matches("worktree ").count(),
        1,
        "zero lingering worktrees after failed scan"
    );

    // 2. Successful scan: redacts secret, neutralizes /handoff, blocks ../ traversal,
    // deduplicates same-file Jaccard >= 0.62 & exact fingerprint!
    let scanner = ScriptedBroadScanner {
        findings: vec![
            RawBroadScanFinding {
                file_path: "src/a.rs".into(),
                severity: OptimizationFindingSeverity::Medium,
                title: "stream parser missing empty guard".into(),
                evidence: format!("token {synthetic_secret} and /handoff command"),
                fingerprint: None,
            },
            // Same file + high Jaccard similarity (>= 0.62) + higher severity -> merges in-place!
            RawBroadScanFinding {
                file_path: "src/a.rs".into(),
                severity: OptimizationFindingSeverity::High,
                title: "stream parser missing empty guard check".into(),
                evidence: "reproduced on empty chunk input".into(),
                fingerprint: Some("different-fp-forces-jaccard".into()),
            },
            // Distinct file with nearly identical wording -> MUST NOT Jaccard-merge across different files!
            RawBroadScanFinding {
                file_path: "src/b.rs".into(),
                severity: OptimizationFindingSeverity::Low,
                title: "stream parser missing empty guard check".into(),
                evidence: "reproduced on empty chunk input in sibling file".into(),
                fingerprint: Some("distinct-file-fp".into()),
            },
            // Path traversal -> silently rejected!
            RawBroadScanFinding {
                file_path: "../outside.rs".into(),
                severity: OptimizationFindingSeverity::High,
                title: "escape attempt".into(),
                evidence: "must be blocked".into(),
                fingerprint: None,
            },
        ],
        fail_with_error: false,
    };

    let summary = run_isolated_readonly_broad_scan(
        store.as_ref(),
        &scanner,
        &redactor,
        "host-s40",
        "proj-scan",
        &repo,
        2_000,
    )
    .await
    .expect("broad scan ok");

    assert!(!summary.temp_worktree_path.exists(), "temp worktree dir removed");
    assert_eq!(
        run_git(&repo, &["worktree", "list", "--porcelain"])
            .matches("worktree ")
            .count(),
        1
    );
    assert_eq!(summary.inserted_count, 2);
    assert_eq!(summary.deduplicated_count, 1);

    let findings = store
        .list_optimization_findings("proj-scan", Some(OptimizationFindingStatus::Open), None)
        .await
        .expect("list findings");
    assert_eq!(findings.len(), 2);
    let finding_a = findings.iter().find(|f| f.file_path == "src/a.rs").expect("src/a.rs");
    assert_eq!(finding_a.severity, OptimizationFindingSeverity::High, "merged higher severity");
    assert!(!finding_a.evidence.contains(&synthetic_secret), "secret redacted");
    assert!(finding_a.evidence.contains("[REDACTED]"));
    assert!(finding_a.evidence.contains("／handoff"), "slash neutralized");
    assert!(!finding_a.evidence.contains("/handoff"));

    // 3. Settlement closes ONLY touched_paths intersections & releases untouched findings back to Open!
    let target_node = finding_a.node_key.clone();
    let claimed = store
        .claim_findings_for_node("proj-scan", &target_node, "run-settle-1", 10, 2_500)
        .await
        .expect("claim");
    assert_eq!(claimed.len(), 2);

    let settle = store
        .settle_claimed_findings_for_run("run-settle-1", vec!["src/a.rs".into()], false, 2_600)
        .await
        .expect("settle");
    assert_eq!(settle.resolved_ids.len(), 1);
    assert_eq!(settle.released_ids.len(), 1);

    let open_after = store
        .list_optimization_findings("proj-scan", Some(OptimizationFindingStatus::Open), None)
        .await
        .unwrap();
    assert_eq!(open_after.len(), 1);
    assert_eq!(open_after[0].file_path, "src/b.rs");

    // 4. Three consecutive failures mark finding on src/b.rs as SkippedPoisonPill (attempt_count >= 3)!
    for round in 1..=3 {
        let run_id = format!("run-fail-{round}");
        let c = store
            .claim_findings_for_node("proj-scan", &target_node, &run_id, 10, 3_000 + round)
            .await
            .unwrap();
        assert_eq!(c.len(), 1);
        let st = store
            .settle_claimed_findings_for_run(&run_id, vec![], true, 3_100 + round)
            .await
            .unwrap();
        if round < 3 {
            assert_eq!(st.released_ids.len(), 1);
            assert!(st.poison_pilled_ids.is_empty());
        } else {
            assert_eq!(st.poison_pilled_ids.len(), 1);
        }
    }
    assert!(
        store
            .list_optimization_findings("proj-scan", Some(OptimizationFindingStatus::Open), None)
            .await
            .unwrap()
            .is_empty()
    );
    let skipped = store
        .list_optimization_findings(
            "proj-scan",
            Some(OptimizationFindingStatus::SkippedPoisonPill),
            None,
        )
        .await
        .unwrap();
    assert_eq!(skipped.len(), 1);
    assert_eq!(skipped[0].attempt_count, 3);

    // 5. SubmitOptimizationFeedback via MinimalTaskStreamPump persists & redacts cleanly across
    // body, file_path, AND node_key — leaving 0 secret traces in SQLite, replay_since, and FTS5!
    let mock = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Claude,
        MockScenarioId::HappyStream,
    ));
    let pump = MinimalTaskStreamPump::new("host-s40", Arc::clone(&store), Arc::clone(&mock));
    let fb_out = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-s40".into(),
                client_pubkey_hex: "pub-s40".into(),
                issued_at_ms: 4_000,
                command: ClientCommand::SubmitOptimizationFeedback {
                    project_id: "proj-scan".into(),
                    node_key: Some(format!("l3 {synthetic_secret} /handoff")),
                    file_path: Some(format!("src/{synthetic_secret}.rs")),
                    severity: Some(OptimizationFindingSeverity::High),
                    body: format!("请排查 /goal 触发时的 {synthetic_secret} 泄露"),
                },
                ed25519_sig_hex: None,
            },
            4_000,
        )
        .await
        .expect("submit feedback");
    assert!(matches!(fb_out, StreamCommandOutcome::OptimizationMutated { .. }));
    let fb_list = store
        .list_optimization_findings("proj-scan", Some(OptimizationFindingStatus::Open), None)
        .await
        .unwrap();
    assert_eq!(fb_list.len(), 1);
    assert!(!fb_list[0].evidence.contains(&synthetic_secret));
    assert!(!fb_list[0].file_path.contains(&synthetic_secret));
    assert!(!fb_list[0].node_key.contains(&synthetic_secret));
    assert!(fb_list[0].evidence.contains("／goal"));
    assert!(fb_list[0].node_key.contains("／handoff"));

    // Verify replay_since AND FTS5 search_events contain zero raw secret leakage!
    store.flush_fts().await.expect("flush fts");
    let replayed = store.replay_since(0, 200).await.expect("replay");
    let replayed_json = serde_json::to_string(&replayed).unwrap();
    assert!(
        !replayed_json.contains(&synthetic_secret),
        "raw secret leaked into persisted event_log replay"
    );
    let fts_hits = store
        .search_events(&synthetic_secret, None, 20)
        .await
        .expect("fts search");
    assert!(
        fts_hits.is_empty(),
        "raw secret leaked into FTS5 search index"
    );

    // 6. Exact normalized path settlement: touching `src/lib.rs` must NOT resolve root `lib.rs`!
    let _ = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-s40".into(),
                client_pubkey_hex: "pub-s40".into(),
                issued_at_ms: 4_100,
                command: ClientCommand::SubmitOptimizationFeedback {
                    project_id: "proj-scan".into(),
                    node_key: Some("l3-exact-match".into()),
                    file_path: Some("lib.rs".into()),
                    severity: Some(OptimizationFindingSeverity::Medium),
                    body: "root lib.rs issue must not be resolved by src/lib.rs".into(),
                },
                ed25519_sig_hex: None,
            },
            4_100,
        )
        .await
        .expect("submit root lib.rs");
    let exact_claimed = store
        .claim_findings_for_node("proj-scan", "l3-exact-match", "run-exact-1", 10, 4_200)
        .await
        .unwrap();
    assert_eq!(exact_claimed.len(), 1);
    let exact_settle = store
        .settle_claimed_findings_for_run("run-exact-1", vec!["src/lib.rs".into()], false, 4_300)
        .await
        .unwrap();
    assert!(exact_settle.resolved_ids.is_empty(), "src/lib.rs must NOT match root lib.rs");
    assert_eq!(exact_settle.released_ids.len(), 1);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn s40_five_state_remote_baseline_alignment_never_clobbers_dirty_main_dir() {
    let dir = temp_test_dir("cc-s40-git");
    let bare = dir.join("origin.git");
    let work = dir.join("work");
    let peer = dir.join("peer");
    std::fs::create_dir_all(&bare).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    std::fs::create_dir_all(&peer).unwrap();

    run_git(&bare, &["init", "--bare", "-b", "main"]);
    init_git_repo_with_commit(&work);
    run_git(&work, &["remote", "add", "origin", bare.to_str().unwrap()]);
    run_git(&work, &["push", "-u", "origin", "main"]);

    // Clone peer from bare origin
    let clone_out = Command::new("git")
        .args(["clone", bare.to_str().unwrap(), peer.to_str().unwrap()])
        .output()
        .expect("clone peer");
    assert!(clone_out.status.success());
    run_git(&peer, &["config", "user.email", "peer@cc-agent.local"]);
    run_git(&peer, &["config", "user.name", "Peer"]);

    // State 1: Synced
    let s1 = align_remote_baseline_non_destructive(&work, "main")
        .await
        .expect("synced");
    assert_eq!(s1.state, RemoteBaselineState::Synced);
    assert!(!s1.main_dir_dirty);

    // State 2: FastForwarded (peer pushes, work is clean -> ff-only advances work HEAD)
    std::fs::write(peer.join("peer1.txt"), "remote commit 1\n").unwrap();
    run_git(&peer, &["add", "."]);
    run_git(&peer, &["commit", "-m", "peer commit 1"]);
    run_git(&peer, &["push", "origin", "main"]);
    let peer1_sha = run_git(&peer, &["rev-parse", "HEAD"]);

    let s2 = align_remote_baseline_non_destructive(&work, "main")
        .await
        .expect("ff");
    assert_eq!(s2.state, RemoteBaselineState::FastForwarded);
    assert_eq!(s2.base_commit_sha.as_deref(), Some(peer1_sha.as_str()));

    // State 3: BranchedFromOrigin (peer pushes, work has DIRTY uncommitted edits -> ZERO clobber!)
    std::fs::write(work.join("dirty.txt"), "user local unsaved work\n").unwrap();
    std::fs::write(peer.join("peer2.txt"), "remote commit 2\n").unwrap();
    run_git(&peer, &["add", "."]);
    run_git(&peer, &["commit", "-m", "peer commit 2"]);
    run_git(&peer, &["push", "origin", "main"]);
    let peer2_sha = run_git(&peer, &["rev-parse", "HEAD"]);

    let s3 = align_remote_baseline_non_destructive(&work, "main")
        .await
        .expect("branched");
    assert_eq!(s3.state, RemoteBaselineState::BranchedFromOrigin);
    assert!(s3.main_dir_dirty);
    assert_eq!(s3.base_commit_sha.as_deref(), Some(peer2_sha.as_str()));
    assert_eq!(
        std::fs::read_to_string(work.join("dirty.txt")).unwrap(),
        "user local unsaved work\n",
        "dirty working tree file MUST remain 100% intact"
    );

    // State 4: LocalAhead (reset clean, pull peer2, make local commit not pushed)
    std::fs::remove_file(work.join("dirty.txt")).unwrap();
    run_git(&work, &["merge", "--ff-only", "origin/main"]);
    std::fs::write(work.join("local.txt"), "local ahead\n").unwrap();
    run_git(&work, &["add", "local.txt"]);
    run_git(&work, &["commit", "-m", "local ahead"]);
    let local_sha = run_git(&work, &["rev-parse", "HEAD"]);

    let s4 = align_remote_baseline_non_destructive(&work, "main")
        .await
        .expect("local ahead");
    assert_eq!(s4.state, RemoteBaselineState::LocalAhead);
    assert_eq!(s4.base_commit_sha.as_deref(), Some(local_sha.as_str()));

    // State 5: Diverged (peer pushes another commit while work is ahead AND dirty -> zero reset!)
    std::fs::write(work.join("dirty2.txt"), "keep me intact on diverge\n").unwrap();
    std::fs::write(peer.join("peer3.txt"), "remote diverge\n").unwrap();
    run_git(&peer, &["add", "."]);
    run_git(&peer, &["commit", "-m", "peer diverge"]);
    run_git(&peer, &["push", "origin", "main"]);

    let s5 = align_remote_baseline_non_destructive(&work, "main")
        .await
        .expect("diverged");
    assert_eq!(s5.state, RemoteBaselineState::Diverged);
    assert!(s5.main_dir_dirty);
    assert_eq!(
        std::fs::read_to_string(work.join("dirty2.txt")).unwrap(),
        "keep me intact on diverge\n"
    );

    // State 6: Clean non-default branch `feat/user-wip` behind `origin/main` MUST NOT be fast-forwarded!
    std::fs::remove_file(work.join("dirty2.txt")).unwrap();
    run_git(&work, &["checkout", "-b", "feat/user-wip", &peer1_sha]);
    let feat_before = run_git(&work, &["rev-parse", "HEAD"]);
    let s6 = align_remote_baseline_non_destructive(&work, "main")
        .await
        .expect("non-default branch behind origin");
    assert_eq!(s6.state, RemoteBaselineState::BranchedFromOrigin);
    assert_eq!(
        run_git(&work, &["rev-parse", "HEAD"]),
        feat_before,
        "clean feature branch HEAD MUST remain untouched"
    );

    // State 7: Flag-injection branch name (`--upload-pack=...`) is hard-rejected!
    let bad_branch = align_remote_baseline_non_destructive(&work, "--upload-pack=id").await;
    assert!(bad_branch.is_err());

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn s40_cold_zone_foundation_bridge_two_tier_cooldown_arch_consolidation_and_anticollision() {
    let dir = temp_test_dir("cc-s40-sched");
    let repo = dir.join("cc-repo");
    std::fs::create_dir_all(repo.join("crates/cc-protocol")).unwrap();
    std::fs::create_dir_all(repo.join("crates/cc-engine")).unwrap();
    std::fs::write(repo.join("crates/cc-protocol/Cargo.toml"), "[package]\nname=\"cc-protocol\"\n").unwrap();
    std::fs::write(repo.join("crates/cc-engine/Cargo.toml"), "[package]\nname=\"cc-engine\"\n").unwrap();

    let store = Arc::new(SqliteHostStore::open_in_memory("host-s40").expect("mem db"));
    let redactor = SecretRedactor::new();
    seed_project(&store, "proj-cc", &repo).await;

    let tree = cc_engine::build_cc_agent_rs_feature_tree("proj-cc", 1_000);
    store
        .replace_project_feature_tree_idempotent(Uuid::now_v7(), "pub-s40", "proj-cc", tree, 1_000)
        .await
        .unwrap();

    // 1. Seed System 1 friction episode targeting `memory_distiller.rs` -> FoundationBridge boosts `l3-memory-distiller`!
    ingest_learning_episode(
        store.as_ref(),
        &redactor,
        "host-s40",
        Some("proj-cc".into()),
        Some("task-1".into()),
        LearningEpisodeSignal::TurnRollback,
        "memory_distiller.rs 轮转耗尽边界待加固",
        2_000,
    )
    .await
    .unwrap();

    let now_ms = 10_000_000i64;
    let first_pick = select_next_optimization_node(
        store.as_ref(),
        &redactor,
        "host-s40",
        "proj-cc",
        None,
        false,
        None,
        now_ms,
    )
    .await
    .expect("select")
    .expect("some node");
    assert_eq!(first_pick.node_key, "l3-memory-distiller");
    assert_eq!(first_pick.foundation_bridge.project_friction_weight, 5);
    assert!(!first_pick.arch_consolidation);

    // 2. Sibling `ReviewReady` anti-collision: mark a run under `l1-memory-optimizer / l2-self-evolution-core`
    // as `ReviewReady` -> scheduler automatically rotates away from `l1-memory-optimizer` to another cold domain!
    store
        .upsert_optimization_run(StoredOptimizationRunRecord {
            run_id: "run-rr-1".into(),
            project_id: "proj-cc".into(),
            node_key: "l3-memory-kernel".into(),
            parent_l2_key: Some("l2-self-evolution-core".into()),
            parent_l1_key: Some("l1-memory-optimizer".into()),
            surface_kind: OptimizationSurfaceKind::BackendState,
            arch_consolidation: false,
            baseline_state: RemoteBaselineState::Synced,
            base_commit_sha: None,
            worktree_branch: Some("cc/opt-rr-1".into()),
            worktree_path: None,
            disposition: OptimizationRunDisposition::ReviewReady,
            current_role: None,
            rework_round: 0,
            claimed_finding_ids: vec![],
            touched_paths: vec![],
            role_receipts_json: "[]".into(),
            gate_eval_json: None,
            diff_snapshot: None,
            merge_commit_sha: None,
            pending_approval_id: None,
            root_cause_excerpt: None,
            last_heartbeat_ms: now_ms,
            started_at_ms: now_ms,
            completed_at_ms: Some(now_ms),
        })
        .await
        .unwrap();

    let rotated = select_next_optimization_node(
        store.as_ref(),
        &redactor,
        "host-s40",
        "proj-cc",
        None,
        false,
        None,
        now_ms,
    )
    .await
    .expect("select rotated")
    .expect("rotated node");
    assert!(
        !rotated.node_key.starts_with("l3-memory-")
            && rotated.node_key != "l3-optimizer-scheduler",
        "must rotate out of busy L1/L2 domain, got {}",
        rotated.node_key
    );

    // 3. Two-tier gate_failed backoff:
    //    - 1st failure: NO cooldown yet (allows 1 immediate retry with `failure_blacklist`);
    //    - 2nd consecutive failure: writes 18h (12–24h) cooldown -> manual non-forced pick returns OptimizerNodeInCooldown!
    let cfg = ProjectOptimizationConfigDto::default_for_project("proj-cc");
    let nodes_now = store.list_project_feature_nodes("proj-cc").await.unwrap();
    let target = nodes_now
        .iter()
        .find(|n| n.node_key == "l3-protocol-codec")
        .unwrap();

    let fail1 = build_gate_failure_node_update(
        target,
        &cfg,
        "gate4 failed: error[E0308] type mismatch",
        false,
        &redactor,
        now_ms,
    );
    assert!(fail1.failure_cooldown_until_ms.is_none());
    store
        .update_feature_node_schedule_outcome(fail1)
        .await
        .unwrap();

    // Retry #1 is allowed and carries `failure_blacklist`!
    let retry1 = select_next_optimization_node(
        store.as_ref(),
        &redactor,
        "host-s40",
        "proj-cc",
        Some("l3-protocol-codec"),
        false,
        None,
        now_ms + 1_000,
    )
    .await
    .expect("1st failure allows retry 1")
    .expect("node");
    assert_eq!(retry1.failure_blacklist.len(), 1);

    // 2nd consecutive failure writes 18h cooldown -> unforced manual pick returns OPTIMIZER_NODE_IN_COOLDOWN!
    let nodes_after_f1 = store.list_project_feature_nodes("proj-cc").await.unwrap();
    let target_f1 = nodes_after_f1
        .iter()
        .find(|n| n.node_key == "l3-protocol-codec")
        .unwrap();
    let fail2 = build_gate_failure_node_update(
        target_f1,
        &cfg,
        "gate4 failed again on codec",
        false,
        &redactor,
        now_ms + 2_000,
    );
    assert!(fail2.failure_cooldown_until_ms.is_some());
    store
        .update_feature_node_schedule_outcome(fail2)
        .await
        .unwrap();

    let cooldown_err = select_next_optimization_node(
        store.as_ref(),
        &redactor,
        "host-s40",
        "proj-cc",
        Some("l3-protocol-codec"),
        false,
        None,
        now_ms + 3_000,
    )
    .await
    .expect_err("2nd failure must put node in cooldown");
    assert_eq!(cooldown_err.code, ErrorCode::OptimizerNodeInCooldown);

    // Forced manual pick overrides cooldown cleanly.
    let forced = select_next_optimization_node(
        store.as_ref(),
        &redactor,
        "host-s40",
        "proj-cc",
        Some("l3-protocol-codec"),
        true,
        None,
        now_ms + 3_000,
    )
    .await
    .expect("force bypasses cooldown")
    .expect("forced node");
    assert_eq!(forced.node_key, "l3-protocol-codec");

    // 4. >= 3 consecutive local patches escalate to `arch_consolidation = true`, and landing consolidation resets to 0!
    for step in 0..3 {
        let cur = store
            .list_project_feature_nodes("proj-cc")
            .await
            .unwrap()
            .into_iter()
            .find(|n| n.node_key == "l3-db-actor")
            .unwrap();
        let upd = build_patch_landed_node_update(&cur, false, now_ms + 5_000 + step);
        store.update_feature_node_schedule_outcome(upd).await.unwrap();
    }
    let arch_pick = select_next_optimization_node(
        store.as_ref(),
        &redactor,
        "host-s40",
        "proj-cc",
        Some("l3-db-actor"),
        false,
        None,
        now_ms + 6_000,
    )
    .await
    .unwrap()
    .unwrap();
    assert!(arch_pick.arch_consolidation, ">= 3 local patches must escalate to arch_consolidation");

    // 5. HEALTHY_NOOP 24h cooldown across ALL L3 nodes -> automatic scheduler returns Ok(None) with zero spin!
    for node in store
        .list_project_feature_nodes("proj-cc")
        .await
        .unwrap()
        .into_iter()
        .filter(|n| n.level == 3)
    {
        let noop_upd = build_healthy_noop_node_update(&node, &cfg, now_ms + 10_000);
        store
            .update_feature_node_schedule_outcome(noop_upd)
            .await
            .unwrap();
    }
    let none_pick = select_next_optimization_node(
        store.as_ref(),
        &redactor,
        "host-s40",
        "proj-cc",
        None,
        false,
        None,
        now_ms + 11_000,
    )
    .await
    .expect("all cooled returns Ok(None)");
    assert!(none_pick.is_none());

    // 6. UpdateOptimizationConfig end-to-end via StreamPump: valid update, invalid rejection rollback,
    // idempotency, and `enabled: false` causing unattended scheduler to return Ok(None)!
    let mock = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Claude,
        MockScenarioId::HappyStream,
    ));
    let pump = MinimalTaskStreamPump::new("host-s40", Arc::clone(&store), Arc::clone(&mock));
    let mut updated_cfg = ProjectOptimizationConfigDto::default_for_project("proj-cc");
    updated_cfg.enabled = false;
    updated_cfg.failure_cooldown_hours = 16;
    let cfg_cmd_id = Uuid::now_v7();
    let cfg_ok = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: cfg_cmd_id,
                host_id: "host-s40".into(),
                client_pubkey_hex: "pub-s40".into(),
                issued_at_ms: now_ms + 12_000,
                command: ClientCommand::UpdateOptimizationConfig {
                    config: Box::new(updated_cfg.clone()),
                },
                ed25519_sig_hex: None,
            },
            now_ms + 12_000,
        )
        .await
        .expect("update config ok");
    assert!(matches!(cfg_ok, StreamCommandOutcome::OptimizationMutated { .. }));

    // Duplicate cmd_id is idempotently ignored
    let cfg_dup = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: cfg_cmd_id,
                host_id: "host-s40".into(),
                client_pubkey_hex: "pub-s40".into(),
                issued_at_ms: now_ms + 12_001,
                command: ClientCommand::UpdateOptimizationConfig {
                    config: Box::new(updated_cfg.clone()),
                },
                ed25519_sig_hex: None,
            },
            now_ms + 12_001,
        )
        .await
        .expect("dup config");
    assert!(matches!(cfg_dup, StreamCommandOutcome::DuplicateIgnored { .. }));

    // Invalid failure cooldown (< 12h) is rejected & original config remains intact
    let mut bad_cfg = updated_cfg.clone();
    bad_cfg.failure_cooldown_hours = 2;
    let bad_res = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-s40".into(),
                client_pubkey_hex: "pub-s40".into(),
                issued_at_ms: now_ms + 12_002,
                command: ClientCommand::UpdateOptimizationConfig {
                    config: Box::new(bad_cfg),
                },
                ed25519_sig_hex: None,
            },
            now_ms + 12_002,
        )
        .await;
    assert!(bad_res.is_err());
    let persisted_cfg = store.get_project_optimization_config("proj-cc").await.unwrap();
    assert_eq!(persisted_cfg.failure_cooldown_hours, 16);
    assert!(!persisted_cfg.enabled);

    // Even after cooldown expires, disabled project returns Ok(None) for unattended polling
    let disabled_pick = select_next_optimization_node(
        store.as_ref(),
        &redactor,
        "host-s40",
        "proj-cc",
        None,
        false,
        None,
        now_ms + 100 * 3_600_000,
    )
    .await
    .expect("disabled ok");
    assert!(disabled_pick.is_none());

    let _ = std::fs::remove_dir_all(&dir);
}
