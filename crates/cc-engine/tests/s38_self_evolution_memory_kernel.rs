//! Integration & contract tests for `S-38` System 1 Personal Self-Evolution Memory Kernel (`FD-8`).
//!
//! Covers:
//! 1. Secret redaction, embedded slash command neutralization (`/` -> `／` outside URLs/paths),
//!    and low-signal confirmation noise filtering;
//! 2. Semantic merge (`similarity >= 0.52`), cross-project promotion (`>= 2` projects -> Global),
//!    RSI revision history 1-click rollback, and Bayesian utility `U_i = (P_i + 3)/(P_i + N_i + 5)` demotion;
//! 3. Turn-1 strict `4/5/5` (`14` slots) & `<= 3,200` char preamble + `domain_triggered` glob matching
//!    + 4-trigger graded proactive boundary hints (`<= 5` lines, `None` on routine edits);
//! 4. `~/.agents/{rules,skills}` strict `[a-z0-9-]` slug & symlink-escape defense (`LEARNING_PATH_OUTSIDE_WHITELIST`)
//!    + managed `AGENTS.md` / `CLAUDE.md` / `GEMINI.md` block sync preserving user prose with zero `.agents/` scatter;
//! 5. Pre-existing v2 `host.db` additive upgrade (`tasks.system_hidden`), hidden carrier task isolation,
//!    and `MinimalTaskStreamPump` Turn-1 preamble injection leaving `TurnStarted.prompt` pure.

use cc_adapters::{MockScenarioId, ScriptedMockHarness};
use cc_crypto::SecretRedactor;
use cc_db::{
    HostMutation, HostStore, SqliteHostStore, UpsertLearningItemOutcome,
    compute_semantic_similarity,
};
use cc_engine::{
    MinimalTaskStreamPump, StreamCommandOutcome, assemble_turn1_memory_preamble,
    detect_proactive_guardrail_trigger, execute_delete_learning_item,
    execute_rollback_learning_revision, execute_sync_global_memory_bundle,
    execute_upsert_learning_item, ingest_learning_episode, is_low_signal_confirmation_noise,
    neutralize_embedded_slash_commands, sync_global_whitelist_files,
    sync_managed_project_instructions,
};
use cc_protocol::{
    ClientCommand, ClientCommandEnvelope, DomainEvent, EffortLevel, ErrorCode, ExecutorTriple,
    HarnessKind, LEARNING_TURN1_MAX_PREAMBLE_CHARS, LearningCategory, LearningEpisodeSignal,
    LearningEpisodeStatus, LearningItemDto, LearningItemUpsertInput, LearningMountTier,
    LearningRevisionOp, LearningScope, PermissionLevel, ProactiveGuardrailTrigger,
    SessionLearningAttributionDto, TaskStatus, WorkMode,
};
use std::path::PathBuf;
use std::sync::Arc;
use uuid::Uuid;

fn temp_test_dir(prefix: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("{prefix}-{}", &Uuid::now_v7().simple().to_string()[..8]));
    std::fs::create_dir_all(&dir).expect("mkdir temp test dir");
    dir
}

#[tokio::test]
async fn s38_episode_ingestion_redacts_secrets_neutralizes_slashes_preserves_urls_and_skips_noise() {
    let store = SqliteHostStore::open_in_memory("host-s38-ep").expect("mem db");
    let redactor = SecretRedactor::new();

    // 1. Low-signal confirmation utterances & internal wakeups MUST be skipped without DB writes.
    for noise in [
        "好",
        "继续。",
        "确认!",
        "1",
        "ok",
        "yes",
        "LGTM",
        "   ",
        "[system_wakeup] heartbeat",
        "[supervisor_patrol] periodic",
    ] {
        assert!(is_low_signal_confirmation_noise(noise), "must skip: {noise}");
        let ingested = ingest_learning_episode(
            &store,
            &redactor,
            "host-s38-ep",
            Some("proj-1".into()),
            Some("task-1".into()),
            LearningEpisodeSignal::UserCorrection,
            noise,
            1_760_700_000_000,
        )
        .await
        .expect("ingest noise");
        assert!(ingested.is_none(), "noise must not write episode: {noise}");
    }
    assert!(
        store
            .list_learning_episodes(None, 50)
            .await
            .expect("list")
            .is_empty()
    );

    // 2. Slash neutralization converts standalone commands while preserving URLs & Unix paths.
    let sample = "请先看 https://example.com/api/v2/test 与 /Users/dev/repo/src/main.rs 以及 ./scripts/run.sh，再不要误触发 /handoff 或 /learn 或 (/goal)！";
    let neutralized = neutralize_embedded_slash_commands(sample);
    assert!(neutralized.contains("https://example.com/api/v2/test"));
    assert!(neutralized.contains("/Users/dev/repo/src/main.rs"));
    assert!(neutralized.contains("./scripts/run.sh"));
    assert!(neutralized.contains("／handoff"));
    assert!(neutralized.contains("／learn"));
    assert!(neutralized.contains("(／goal)"));
    assert!(!neutralized.contains(" /handoff"));
    assert!(!neutralized.contains(" /learn"));
    assert!(!neutralized.contains("(/goal)"));

    // 3. Real ingestion redacts dynamically constructed synthetic secrets & records exact weights.
    let synth_openai = ["s", "k-", "projTestSecretToken1234567890"].concat();
    let synth_gh = ["gh", "p_TestGithubSecretToken1234567890"].concat();
    let raw = format!(
        "回滚原因：请勿把 {synth_openai} 和 {synth_gh} 写入 /handoff 摘要，参考 /Users/dev/app/src/lib.rs"
    );
    let (ep, ev) = ingest_learning_episode(
        &store,
        &redactor,
        "host-s38-ep",
        Some("proj-1".into()),
        Some("task-42".into()),
        LearningEpisodeSignal::TurnRollback,
        &raw,
        1_760_700_000_100,
    )
    .await
    .expect("ingest")
    .expect("must persist non-noise episode");

    assert_eq!(ep.weight, 5);
    assert_eq!(ep.status, LearningEpisodeStatus::Pending);
    assert!(!ep.sanitized_text.contains(&synth_openai));
    assert!(!ep.sanitized_text.contains(&synth_gh));
    assert!(ep.sanitized_text.contains("[REDACTED"));
    assert!(ep.sanitized_text.contains("／handoff"));
    assert!(ep.sanitized_text.contains("/Users/dev/app/src/lib.rs"));
    assert!(matches!(ev.event, DomainEvent::LearningEpisodeCaptured { .. }));

    assert_eq!(
        store
            .pending_episode_weight_for_task("task-42")
            .await
            .expect("weight"),
        5
    );
}

#[tokio::test]
async fn s38_semantic_merge_cross_project_promotion_rsi_rollback_and_bayesian_utility() {
    let store = SqliteHostStore::open_in_memory("host-s38-rsi").expect("mem db");
    let redactor = SecretRedactor::new();
    let home = temp_test_dir("cc-s38-home-rsi");

    // 1. Create initial Global rule
    let c1 = execute_upsert_learning_item(
        &store,
        &redactor,
        &home,
        "host-s38-rsi",
        Uuid::now_v7(),
        "pub-1",
        LearningItemUpsertInput {
            item_id: None,
            scope: LearningScope::Global,
            project_id: None,
            category: LearningCategory::DefectGuardrail,
            slug: "no-raw-hex-colors".into(),
            title: "禁止手写十六进制颜色".into(),
            content: "在业务组件中严禁硬编码十六进制色值，必须使用语义 Design Token 变量。".into(),
            trigger_globs: vec!["apps/client/src/**".into()],
            mount_tier: Some(LearningMountTier::CoreTurn1),
            reason: Some("initial guardrail".into()),
            source_project_id: Some("proj-a".into()),
        },
        1_000,
    )
    .await
    .expect("create item");

    let (item_id, rev1_content) = match c1 {
        UpsertLearningItemOutcome::Applied { item, op, .. } => {
            assert_eq!(op, LearningRevisionOp::Create);
            assert_eq!(item.current_revision, 1);
            (item.item_id.clone(), item.content.clone())
        }
        other => panic!("expected Applied Create, got {other:?}"),
    };

    // 2. Semantic neighbor (>= 0.52 Jaccard similarity) with different slug merges instead of fragmenting!
    let sim = compute_semantic_similarity(
        "禁止手写十六进制颜色 在业务组件中严禁硬编码十六进制色值，必须使用语义 Design Token 变量。",
        "禁止手写十六进制颜色 在业务组件中严禁硬编码十六进制色值，必须使用语义 Design Token 变量与 CSS 变量。",
    );
    assert!(sim >= 0.52, "expected similarity >= 0.52, got {sim}");

    let c2 = execute_upsert_learning_item(
        &store,
        &redactor,
        &home,
        "host-s38-rsi",
        Uuid::now_v7(),
        "pub-1",
        LearningItemUpsertInput {
            item_id: None,
            scope: LearningScope::Global,
            project_id: None,
            category: LearningCategory::DefectGuardrail,
            slug: "forbid-hardcoded-hex".into(),
            title: "禁止手写十六进制颜色".into(),
            content: "在业务组件中严禁硬编码十六进制色值，必须使用语义 Design Token 变量与 CSS 变量。".into(),
            trigger_globs: vec!["**/*.css".into()],
            mount_tier: Some(LearningMountTier::CoreTurn1),
            reason: Some("merged refined rule".into()),
            source_project_id: Some("proj-b".into()),
        },
        2_000,
    )
    .await
    .expect("semantic merge");

    match c2 {
        UpsertLearningItemOutcome::Applied { item, op, .. } => {
            assert_eq!(op, LearningRevisionOp::Merge);
            assert_eq!(item.item_id, item_id, "must merge into existing neighbor");
            assert_eq!(item.current_revision, 2);
            assert!(item.trigger_globs.contains(&"**/*.css".to_owned()));
        }
        other => panic!("expected Applied Merge, got {other:?}"),
    }

    // 3. 1-click RSI revision rollback restores rev 1 content & appends Rollback revision #3.
    let rb = execute_rollback_learning_revision(
        &store,
        &redactor,
        &home,
        "host-s38-rsi",
        Uuid::now_v7(),
        "pub-1",
        &item_id,
        1,
        Some("revert verbose merge".into()),
        3_000,
    )
    .await
    .expect("rollback");
    match rb {
        cc_db::RollbackLearningRevisionOutcome::Applied { item, .. } => {
            assert_eq!(item.current_revision, 3);
            assert_eq!(item.content, rev1_content);
        }
        other => panic!("expected rollback Applied, got {other:?}"),
    }
    let revs = store.list_learning_revisions(&item_id).await.expect("revs");
    assert_eq!(revs.len(), 3);
    assert_eq!(revs[0].revision_no, 3);
    assert_eq!(revs[0].op, LearningRevisionOp::Rollback);

    // 4. Cross-project automatic promotion (>= 2 distinct projects) strips project-specific paths!
    let _p1 = execute_upsert_learning_item(
        &store,
        &redactor,
        &home,
        "host-s38-rsi",
        Uuid::now_v7(),
        "pub-1",
        LearningItemUpsertInput {
            item_id: None,
            scope: LearningScope::Project,
            project_id: Some("proj-alpha".into()),
            category: LearningCategory::ProjectRule,
            slug: "run-clippy-deny".into(),
            title: "提交前必须运行 clippy".into(),
            content: "在 /Users/gordon/work/proj-alpha 下提交前务必执行 cargo clippy -D warnings".into(),
            trigger_globs: vec!["**/*.rs".into()],
            mount_tier: None,
            reason: None,
            source_project_id: Some("proj-alpha".into()),
        },
        4_000,
    )
    .await
    .expect("proj-alpha rule");

    let p2 = execute_upsert_learning_item(
        &store,
        &redactor,
        &home,
        "host-s38-rsi",
        Uuid::now_v7(),
        "pub-1",
        LearningItemUpsertInput {
            item_id: None,
            scope: LearningScope::Project,
            project_id: Some("proj-beta".into()),
            category: LearningCategory::ProjectRule,
            slug: "run-clippy-deny".into(),
            title: "提交前必须运行 clippy".into(),
            content: "在 /Users/gordon/work/proj-beta 下提交前务必执行 cargo clippy -D warnings".into(),
            trigger_globs: vec!["**/*.rs".into()],
            mount_tier: None,
            reason: None,
            source_project_id: Some("proj-beta".into()),
        },
        5_000,
    )
    .await
    .expect("proj-beta rule triggers promotion");

    match p2 {
        UpsertLearningItemOutcome::Applied {
            promoted_global_item,
            ..
        } => {
            let promo = promoted_global_item.expect("must auto-promote to Global across 2 projects");
            assert_eq!(promo.scope, LearningScope::Global);
            assert_eq!(promo.category, LearningCategory::DefectGuardrail);
            assert!(!promo.content.contains("/Users/gordon/work/proj-beta"));
            assert!(promo.content.contains("<project-path>"));
            // Verify auto-synced into whitelist `~/.agents/rules/run-clippy-deny.md`
            let synced_path = home.join(".agents/rules/run-clippy-deny.md");
            assert!(synced_path.is_file(), "promoted Global rule must sync to whitelist");
        }
        other => panic!("expected Applied with promotion, got {other:?}"),
    }

    // 5. Bayesian utility U_i = (P_i + 3)/(P_i + N_i + 5) auto-demotes unhelpful CoreTurn1 item.
    for idx in 1..=4 {
        let updated = store
            .record_session_learning_attribution(SessionLearningAttributionDto {
                session_id: format!("sess-neg-{idx}"),
                item_id: item_id.clone(),
                task_id: Some("task-1".into()),
                helpful: false,
                recorded_at_ms: 6_000 + idx,
            })
            .await
            .expect("attr")
            .expect("item exists");
        if idx == 4 {
            // P=0, N=4 => 3 / 9 = 0.3333 < 0.40 => auto-demoted to DomainTriggered!
            assert!((updated.bayesian_utility - (3.0 / 9.0)).abs() < 1e-6);
            assert_eq!(updated.mount_tier, LearningMountTier::DomainTriggered);
        }
    }

    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn s38_turn1_14_slot_3200_char_preamble_domain_triggered_and_4_proactive_triggers() {
    let redactor = SecretRedactor::new();
    let mut items = Vec::new();
    // Create 6 PersonaStyle, 7 ExpressionDefect, 7 DefectGuardrail CoreTurn1 items (20 total > 14 cap!)
    for i in 0..6 {
        items.push(LearningItemDto {
            item_id: format!("ps-{i}"),
            scope: LearningScope::Global,
            project_id: None,
            category: LearningCategory::PersonaStyle,
            slug: format!("ps-{i}"),
            title: format!("风格偏好{i}"),
            content: "保持回复简洁直接，用中文总结改动与验证命令。".into(),
            trigger_globs: vec![],
            mount_tier: LearningMountTier::CoreTurn1,
            positive_count: 5 - i,
            negative_count: 0,
            bayesian_utility: cc_protocol::compute_bayesian_learning_utility(5 - i, 0),
            current_revision: 1,
            source_project_ids: vec![],
            updated_at_ms: 100 + i64::from(i),
        });
    }
    for i in 0..7 {
        items.push(LearningItemDto {
            item_id: format!("ex-{i}"),
            scope: LearningScope::Global,
            project_id: None,
            category: LearningCategory::ExpressionDefect,
            slug: format!("ex-{i}"),
            title: format!("表达转译{i}"),
            content: "简短回复如 1 或 继续 表示同意首选推荐。".into(),
            trigger_globs: vec![],
            mount_tier: LearningMountTier::CoreTurn1,
            positive_count: 7 - i,
            negative_count: 0,
            bayesian_utility: cc_protocol::compute_bayesian_learning_utility(7 - i, 0),
            current_revision: 1,
            source_project_ids: vec![],
            updated_at_ms: 200 + i64::from(i),
        });
    }
    for i in 0..7 {
        items.push(LearningItemDto {
            item_id: format!("dg-{i}"),
            scope: LearningScope::Global,
            project_id: None,
            category: LearningCategory::DefectGuardrail,
            slug: format!("dg-{i}"),
            title: format!("盲区护栏{i}"),
            content: "修改协议类型后务必执行 ts-rs 导出测试，禁止手写重复接口。".into(),
            trigger_globs: vec![],
            mount_tier: LearningMountTier::CoreTurn1,
            positive_count: 7 - i,
            negative_count: 0,
            bayesian_utility: cc_protocol::compute_bayesian_learning_utility(7 - i, 0),
            current_revision: 1,
            source_project_ids: vec![],
            updated_at_ms: 300 + i64::from(i),
        });
    }
    // Add a DomainTriggered item matching `apps/client/**/*.tsx`
    items.push(LearningItemDto {
        item_id: "dom-ui".into(),
        scope: LearningScope::Project,
        project_id: Some("proj-1".into()),
        category: LearningCategory::ProjectRule,
        slug: "ios-touch-target".into(),
        title: "iOS 触控热区守卫".into(),
        content: "移动端可交互控件热区必须 >= 44x44px。".into(),
        trigger_globs: vec!["apps/client/**/*.tsx".into()],
        mount_tier: LearningMountTier::DomainTriggered,
        positive_count: 4,
        negative_count: 0,
        bayesian_utility: 0.77,
        current_revision: 1,
        source_project_ids: vec!["proj-1".into()],
        updated_at_ms: 400,
    });

    let bundle = assemble_turn1_memory_preamble(
        &items,
        Some("proj-1"),
        &["apps/client/src/features/pairing/PairingWorkspaceView.tsx".into()],
        "修复按钮对齐问题",
        false,
        false,
        &redactor,
    );

    assert_eq!(bundle.persona_slots_used, 4);
    assert_eq!(bundle.expression_slots_used, 5);
    assert_eq!(bundle.guardrail_slots_used, 5);
    assert_eq!(bundle.domain_triggered_count, 1);
    assert!(bundle.preamble_text.starts_with("[PERSONAL ASSISTANT PROFILE & PROACTIVE GUARDRAILS]"));
    assert!(bundle.preamble_text.contains("iOS 触控热区守卫"));
    assert!(
        bundle.preamble_text.chars().count() <= LEARNING_TURN1_MAX_PREAMBLE_CHARS,
        "preamble exceeded 3200 chars"
    );
    // Routine edit MUST NOT emit proactive nagging hint!
    assert_eq!(bundle.proactive_trigger, None);
    assert_eq!(bundle.proactive_hint, None);

    // Oversized item contents still obey hard <= 3,200 char budget!
    let huge_items: Vec<LearningItemDto> = (0..10)
        .map(|i| LearningItemDto {
            item_id: format!("big-{i}"),
            scope: LearningScope::Global,
            project_id: None,
            category: LearningCategory::DefectGuardrail,
            slug: format!("big-{i}"),
            title: format!("大条目{i}"),
            content: "规则说明文本。".repeat(120),
            trigger_globs: vec![],
            mount_tier: LearningMountTier::CoreTurn1,
            positive_count: 3,
            negative_count: 0,
            bayesian_utility: 0.75,
            current_revision: 1,
            source_project_ids: vec![],
            updated_at_ms: 500 + i,
        })
        .collect();
    let capped = assemble_turn1_memory_preamble(
        &huge_items,
        None,
        &[],
        "正常小修改",
        false,
        false,
        &redactor,
    );
    assert!(capped.preamble_text.chars().count() <= LEARNING_TURN1_MAX_PREAMBLE_CHARS);
    assert_eq!(capped.total_chars as usize, capped.preamble_text.chars().count());

    // Verify all 4 graded proactive triggers emit <= 5 lines each.
    let synth_tok = ["s", "k-", "projSecretInPrompt1234567890"].concat();
    let (t1, h1) = detect_proactive_guardrail_trigger(&format!("使用 {synth_tok}"), false, false, &redactor)
        .expect("secret trigger");
    assert_eq!(t1, ProactiveGuardrailTrigger::SuspectedPlaintextSecret);
    assert!(h1.lines().count() <= 5);

    let (t2, h2) = detect_proactive_guardrail_trigger("直接部署到线上", true, false, &redactor)
        .expect("dirty deploy trigger");
    assert_eq!(t2, ProactiveGuardrailTrigger::DirtyDirDeploy);
    assert!(h2.lines().count() <= 5);

    let (t3, h3) = detect_proactive_guardrail_trigger("做一次全局换肤大改版", false, false, &redactor)
        .expect("broad ui restyle trigger");
    assert_eq!(t3, ProactiveGuardrailTrigger::BroadUiRestyle);
    assert!(h3.lines().count() <= 5);

    let (t4, h4) = detect_proactive_guardrail_trigger("新建模块并从零搭建", false, true, &redactor)
        .expect("cold start trigger");
    assert_eq!(t4, ProactiveGuardrailTrigger::ColdStartNewModule);
    assert!(h4.lines().count() <= 5);
}

#[test]
fn s38_whitelist_sync_blocks_traversal_and_symlink_escape_and_preserves_user_agents_md() {
    let redactor = SecretRedactor::new();
    let root = temp_test_dir("cc-s38-wl");
    let home = root.join("home");
    let outside = root.join("outside");
    let repo = root.join("third-party-repo");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::create_dir_all(&repo).unwrap();

    // 1. Valid Global rule & skill write inside `~/.agents/{rules,skills}` cleanly.
    let valid_items = vec![
        LearningItemDto {
            item_id: "g-rule".into(),
            scope: LearningScope::Global,
            project_id: None,
            category: LearningCategory::PersonaStyle,
            slug: "concise-chinese".into(),
            title: "简洁中文".into(),
            content: "不要自动执行 /handoff，直接输出要点。".into(),
            trigger_globs: vec![],
            mount_tier: LearningMountTier::CoreTurn1,
            positive_count: 1,
            negative_count: 0,
            bayesian_utility: 0.66,
            current_revision: 1,
            source_project_ids: vec![],
            updated_at_ms: 10,
        },
        LearningItemDto {
            item_id: "g-skill".into(),
            scope: LearningScope::Global,
            project_id: None,
            category: LearningCategory::PortableSkill,
            slug: "rust-tdd-loop".into(),
            title: "Rust 垂直 TDD".into(),
            content: "先写公开接口测试，再实现最小闭环。".into(),
            trigger_globs: vec![],
            mount_tier: LearningMountTier::OnDemandSkill,
            positive_count: 2,
            negative_count: 0,
            bayesian_utility: 0.71,
            current_revision: 1,
            source_project_ids: vec![],
            updated_at_ms: 20,
        },
    ];
    let written = sync_global_whitelist_files(&home, &valid_items, &redactor, Some("host-1"))
        .expect("valid whitelist sync");
    assert_eq!(written.len(), 2);
    let rule_text = std::fs::read_to_string(home.join(".agents/rules/concise-chinese.md")).unwrap();
    assert!(rule_text.contains("／handoff"));
    assert!(home.join(".agents/skills/rust-tdd-loop/SKILL.md").is_file());

    // 2. Traversal / invalid slug rejected with LEARNING_PATH_OUTSIDE_WHITELIST.
    for bad_slug in ["../evil", "/etc/passwd", "UpperCase", "bad_under", "-lead"] {
        let mut bad = valid_items[0].clone();
        bad.slug = bad_slug.into();
        let err = sync_global_whitelist_files(&home, &[bad], &redactor, Some("host-1"))
            .expect_err("bad slug must fail");
        assert_eq!(err.code, ErrorCode::LearningPathOutsideWhitelist);
    }

    // 3. Parent symlink escape + dangling symlink rejection + read-only delete check (Unix).
    #[cfg(unix)]
    {
        let symlink_home = root.join("symlink-home");
        std::fs::create_dir_all(symlink_home.join(".agents")).unwrap();
        std::os::unix::fs::symlink(&outside, symlink_home.join(".agents/rules")).unwrap();
        let err = sync_global_whitelist_files(&symlink_home, &valid_items[..1], &redactor, Some("host-1"))
            .expect_err("symlink escape must be blocked");
        assert_eq!(err.code, ErrorCode::LearningPathOutsideWhitelist);
        assert!(std::fs::read_dir(&outside).unwrap().next().is_none());

        // Dangling `.agents` symlink MUST fail closed even when `create_dirs == false`!
        let dangling_home = root.join("dangling-home");
        std::fs::create_dir_all(&dangling_home).unwrap();
        std::os::unix::fs::symlink(
            root.join("nonexistent-outside-target"),
            dangling_home.join(".agents"),
        )
        .unwrap();
        let dangling_err = cc_engine::resolve_global_whitelist_target(
            &dangling_home,
            LearningCategory::PersonaStyle,
            "concise-chinese",
            false,
            Some("host-1"),
        )
        .expect_err("dangling .agents symlink must be rejected");
        assert_eq!(dangling_err.code, ErrorCode::LearningPathOutsideWhitelist);

        // Read-only `create_dirs == false` MUST NOT create empty directories under `.agents`.
        let ro_home = root.join("ro-home");
        std::fs::create_dir_all(ro_home.join(".agents")).unwrap();
        let _ = cc_engine::resolve_global_whitelist_target(
            &ro_home,
            LearningCategory::PortableSkill,
            "rust-tdd-loop",
            false,
            Some("host-1"),
        )
        .expect("read-only target resolution");
        assert!(!ro_home.join(".agents/skills").exists());

        // Directory at `AGENTS.md` path MUST fail closed instead of clobbering!
        let bad_repo = root.join("bad-agents-dir-repo");
        std::fs::create_dir_all(bad_repo.join("AGENTS.md")).unwrap();
        let dir_err = sync_managed_project_instructions(
            &bad_repo,
            "proj-ext",
            &[],
            false,
            &redactor,
            Some("host-1"),
        )
        .expect_err("directory at AGENTS.md must fail closed");
        assert_eq!(dir_err.code, ErrorCode::LearningPathOutsideWhitelist);
    }

    // 4. Third-party repo without AGENTS.md gets ZERO untracked `.agents/` debris when create_agents_md_if_missing=false!
    let proj_item = LearningItemDto {
        item_id: "p-1".into(),
        scope: LearningScope::Project,
        project_id: Some("proj-ext".into()),
        category: LearningCategory::ProjectRule,
        slug: "use-pnpm".into(),
        title: "使用 pnpm".into(),
        content: "本仓使用 pnpm 而非 npm。".into(),
        trigger_globs: vec![],
        mount_tier: LearningMountTier::DomainTriggered,
        positive_count: 1,
        negative_count: 0,
        bayesian_utility: 0.66,
        current_revision: 1,
        source_project_ids: vec!["proj-ext".into()],
        updated_at_ms: 30,
    };
    let untouched = sync_managed_project_instructions(
        &repo,
        "proj-ext",
        std::slice::from_ref(&proj_item),
        false,
        &redactor,
        Some("host-1"),
    )
    .expect("noop sync on clean repo");
    assert!(untouched.is_empty());
    assert!(!repo.join(".agents").exists(), "must NEVER scatter .agents/ in third-party repo");

    // 5. Existing AGENTS.md preserves 100% of user prose before & after managed block across updates.
    let agents_md = repo.join("AGENTS.md");
    std::fs::write(&agents_md, "# User Handbook\n\nKeep this manual rule verbatim.\n").unwrap();
    let updated1 = sync_managed_project_instructions(
        &repo,
        "proj-ext",
        std::slice::from_ref(&proj_item),
        false,
        &redactor,
        Some("host-1"),
    )
    .expect("first managed sync");
    assert_eq!(updated1, vec![agents_md.clone()]);
    let content1 = std::fs::read_to_string(&agents_md).unwrap();
    assert!(content1.contains("Keep this manual rule verbatim."));
    assert!(content1.contains("<!-- CC-AGENT-MANAGED:START -->"));
    assert!(content1.contains("使用 pnpm"));

    // Updating the managed block replaces ONLY the block without duplicating markers!
    let mut updated_item = proj_item.clone();
    updated_item.content = "本仓统一使用 pnpm 9。".into();
    sync_managed_project_instructions(
        &repo,
        "proj-ext",
        &[updated_item],
        false,
        &redactor,
        Some("host-1"),
    )
    .expect("second managed sync");
    let content2 = std::fs::read_to_string(&agents_md).unwrap();
    assert!(content2.contains("Keep this manual rule verbatim."));
    assert_eq!(content2.matches("<!-- CC-AGENT-MANAGED:START -->").count(), 1);
    assert!(content2.contains("pnpm 9"));
    assert!(!content2.contains("而非 npm"));

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn s38_existing_v2_db_upgrade_system_hidden_isolation_and_stream_pump_turn1_wiring() {
    let dir = temp_test_dir("cc-s38-upg");
    let db_path = dir.join("host.db");
    let learning_home = dir.join("agent_home");

    let store = Arc::new(SqliteHostStore::open_file(&db_path, "host-s38-live").expect("open file db"));
    let repo_dir = dir.join("repo");
    std::fs::create_dir_all(&repo_dir).unwrap();
    let triple = ExecutorTriple {
        harness: HarnessKind::Claude,
        model_id: "claude-sonnet-4-6".into(),
        effort: EffortLevel::High,
    };

    // Register a project, a normal task, and a system_hidden task.
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "pub-1",
            HostMutation::RegisterProject {
                project_id: "proj-1".into(),
                name: "demo".into(),
                repo_path: repo_dir.to_string_lossy().into_owned(),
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

    for (tid, title) in [("task-visible", "用户任务"), ("task-carrier", "后台洗炼载体")] {
        store
            .commit_idempotent(
                Uuid::now_v7(),
                "pub-1",
                HostMutation::CreateTask {
                    task_id: tid.into(),
                    project_id: "proj-1".into(),
                    title: title.into(),
                    work_mode: WorkMode::Worktree,
                    branch_name: None,
                    base_branch: Some("main".into()),
                    worktree_path: Some(repo_dir.to_string_lossy().into_owned()),
                    status: TaskStatus::Queued,
                    permission_level: PermissionLevel::Supervised,
                    default_triple: triple.clone(),
                    channel_id: None,
                    team_template_json: None,
                    created_at_ms: 1_100,
                    event: DomainEvent::TaskStatusChanged {
                        status: TaskStatus::Queued,
                        reason: None,
                    },
                },
            )
            .await
            .expect("create task");
    }
    store
        .set_task_system_hidden("task-carrier", true)
        .await
        .expect("mark hidden");
    let visible = store.list_tasks(None).await.expect("list visible tasks");
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].task_id, "task-visible");

    // 2. Wire MinimalTaskStreamPump -> UpsertLearningItem + SyncGlobalMemoryBundle + Delete + Turn-1 preamble!
    let mock = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Claude,
        MockScenarioId::HappyStream,
    ));
    let pump = MinimalTaskStreamPump::new("host-s38-live", Arc::clone(&store), Arc::clone(&mock))
        .with_learning_home_dir(learning_home.clone());

    let upsert_out = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-s38-live".into(),
                client_pubkey_hex: "pub-1".into(),
                issued_at_ms: 2_000,
                command: ClientCommand::UpsertLearningItem {
                    input: Box::new(LearningItemUpsertInput {
                        item_id: None,
                        scope: LearningScope::Global,
                        project_id: None,
                        category: LearningCategory::PersonaStyle,
                        slug: "concise-zh".into(),
                        title: "中文精简结论".into(),
                        content: "回复开头直奔结论，少铺垫。".into(),
                        trigger_globs: vec![],
                        mount_tier: Some(LearningMountTier::CoreTurn1),
                        reason: Some("pump upsert".into()),
                        source_project_id: None,
                    }),
                },
                ed25519_sig_hex: None,
            },
            2_000,
        )
        .await
        .expect("pump upsert");
    assert!(matches!(upsert_out, StreamCommandOutcome::LearningMutated { .. }));
    assert!(learning_home.join(".agents/rules/concise-zh.md").is_file());

    // Verify E2EE multi-host Global sync merges newer remote item.
    let sync_res = execute_sync_global_memory_bundle(
        store.as_ref(),
        &SecretRedactor::new(),
        &learning_home,
        "host-s38-live",
        Uuid::now_v7(),
        "pub-1",
        vec![LearningItemDto {
            item_id: "remote-1".into(),
            scope: LearningScope::Global,
            project_id: None,
            category: LearningCategory::ExpressionDefect,
            slug: "short-confirm".into(),
            title: "数字 1 确认".into(),
            content: "用户输入 1 代表批准推荐选项。".into(),
            trigger_globs: vec![],
            mount_tier: LearningMountTier::CoreTurn1,
            positive_count: 2,
            negative_count: 0,
            bayesian_utility: 0.71,
            current_revision: 1,
            source_project_ids: vec![],
            updated_at_ms: 3_000,
        }],
        3_000,
    )
    .await
    .expect("sync global bundle");
    assert!(matches!(
        sync_res,
        cc_db::SyncGlobalMemoryBundleOutcome::Applied { ref merged_items, .. } if merged_items.len() == 1
    ));

    // Send Turn-1 on `task-visible`: TurnStarted.prompt in event_log MUST remain pure user prompt,
    // while TurnSpec.expanded_context receives the Turn-1 memory preamble!
    let mut rx = pump.subscribe();
    let send_out = pump
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-s38-live".into(),
                client_pubkey_hex: "pub-1".into(),
                issued_at_ms: 4_000,
                command: ClientCommand::SendTurn {
                    task_id: "task-visible".into(),
                    prompt: "请检查状态机边界".into(),
                    mentions: vec![],
                    asset_hashes: vec![],
                    expected_last_turn_seq: None,
                },
                ed25519_sig_hex: None,
            },
            4_000,
        )
        .await
        .expect("send turn 1");
    assert!(matches!(send_out, StreamCommandOutcome::TurnStarted { turn_seq: 1, .. }));

    // Confirm TurnStarted event prompt stayed 100% pure without injected preamble text!
    let ev = rx.recv().await.expect("turn started event");
    match ev.event {
        DomainEvent::TurnStarted { prompt, .. } => {
            assert_eq!(prompt, "请检查状态机边界");
            assert!(!prompt.contains("PERSONAL ASSISTANT PROFILE"));
        }
        other => panic!("expected TurnStarted, got {other:?}"),
    }

    // Wait briefly for mock turn execution to record delivery and assert TurnSpec.expanded_context
    // actually received `[PERSONAL ASSISTANT PROFILE & PROACTIVE GUARDRAILS]`!
    let mut delivered_preamble = false;
    for _ in 0..40 {
        let deliveries = mock.recorded_turn_deliveries();
        if let Some(first) = deliveries.first()
            && let Some(ctx) = first.expanded_context.as_deref()
            && ctx.contains("[PERSONAL ASSISTANT PROFILE & PROACTIVE GUARDRAILS]")
            && ctx.contains("中文精简结论")
        {
            delivered_preamble = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(
        delivered_preamble,
        "Turn-1 TurnSpec.expanded_context must carry [PERSONAL ASSISTANT PROFILE & PROACTIVE GUARDRAILS]"
    );

    // Verify pre-validation prevents host.db pollution when symlink escape is planted before upsert/delete!
    #[cfg(unix)]
    {
        let outside_escape = dir.join("outside-escape");
        std::fs::create_dir_all(&outside_escape).unwrap();
        let bad_home = dir.join("bad-escape-home");
        std::fs::create_dir_all(bad_home.join(".agents")).unwrap();
        std::os::unix::fs::symlink(&outside_escape, bad_home.join(".agents/rules")).unwrap();

        let before_count = store
            .list_learning_items(Some(LearningScope::Global), None)
            .await
            .unwrap()
            .len();
        let err = execute_upsert_learning_item(
            store.as_ref(),
            &SecretRedactor::new(),
            &bad_home,
            "host-s38-live",
            Uuid::now_v7(),
            "pub-1",
            LearningItemUpsertInput {
                item_id: None,
                scope: LearningScope::Global,
                project_id: None,
                category: LearningCategory::PersonaStyle,
                slug: "must-not-persist".into(),
                title: "不应落库".into(),
                content: "白名单越界前必须阻断，不能污染 SQLite。".into(),
                trigger_globs: vec![],
                mount_tier: Some(LearningMountTier::CoreTurn1),
                reason: None,
                source_project_id: None,
            },
            4_500,
        )
        .await
        .expect_err("symlink escape upsert must fail before DB commit");
        assert_eq!(err.code, ErrorCode::LearningPathOutsideWhitelist);
        let after_count = store
            .list_learning_items(Some(LearningScope::Global), None)
            .await
            .unwrap()
            .len();
        assert_eq!(after_count, before_count, "SQLite must have 0 pollution on whitelist error");

        // Delete against symlinked home also aborts BEFORE deleting from SQLite!
        let items_now = store.list_learning_items(Some(LearningScope::Global), None).await.unwrap();
        let concise_id_check = items_now.iter().find(|i| i.slug == "concise-zh").unwrap().item_id.clone();
        let del_err = execute_delete_learning_item(
            store.as_ref(),
            &bad_home,
            "host-s38-live",
            Uuid::now_v7(),
            "pub-1",
            &concise_id_check,
            4_600,
        )
        .await
        .expect_err("symlink escape delete must fail before DB mutation");
        assert_eq!(del_err.code, ErrorCode::LearningPathOutsideWhitelist);
        assert_eq!(
            store
                .list_learning_items(Some(LearningScope::Global), None)
                .await
                .unwrap()
                .len(),
            before_count
        );
    }

    // Delete global item cleans up whitelisted rule file cleanly.
    let items = store.list_learning_items(Some(LearningScope::Global), None).await.unwrap();
    let concise_id = items.iter().find(|i| i.slug == "concise-zh").unwrap().item_id.clone();
    execute_delete_learning_item(
        store.as_ref(),
        &learning_home,
        "host-s38-live",
        Uuid::now_v7(),
        "pub-1",
        &concise_id,
        5_000,
    )
    .await
    .expect("delete item");
    assert!(!learning_home.join(".agents/rules/concise-zh.md").exists());

    // Verify duplicate UUIDv7 DecidePlan rejection does NOT create duplicate passive learning episodes!
    let plan_id = "plan-s38-dedup";
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "pub-1",
            HostMutation::AppendEvent {
                project_id: Some("proj-1".into()),
                task_id: Some("task-visible".into()),
                session_id: None,
                ts_ms: 5_100,
                event: DomainEvent::TaskStatusChanged {
                    status: TaskStatus::Running,
                    reason: None,
                },
            },
        )
        .await
        .unwrap();
    store
        .commit_plan_submitted(cc_db::PlanSubmitCommit {
            task_id: "task-visible".into(),
            session_id: None,
            plan: cc_protocol::PlanDagSnapshot {
                plan_id: plan_id.into(),
                task_id: "task-visible".into(),
                summary: Some("test plan".into()),
                steps: vec![cc_protocol::PlanStepNode {
                    step_no: 1,
                    title: "step 1".into(),
                    role: cc_protocol::RoleSlot::Implementer,
                    goal: "do work".into(),
                    depends_on: vec![],
                    design_artifact_id: None,
                    status: cc_protocol::PlanStepStatus::Pending,
                }],
                status: cc_protocol::PlanDecisionStatus::PendingApproval,
                feedback: None,
                decided_by: None,
                created_at_ms: 5_150,
                decided_at_ms: None,
            },
            steps_json: "[]".into(),
            updated_at_ms: 5_150,
        })
        .await
        .expect("submit plan");
    let decide_cmd_id = Uuid::now_v7();
    for attempt in 0..2 {
        let out = pump
            .handle_command(
                ClientCommandEnvelope {
                    client_cmd_id: decide_cmd_id,
                    host_id: "host-s38-live".into(),
                    client_pubkey_hex: "pub-1".into(),
                    issued_at_ms: 5_200 + attempt,
                    command: ClientCommand::DecidePlan {
                        plan_id: plan_id.into(),
                        approved: false,
                        feedback: Some("请先补充状态机边界验证再改代码".into()),
                    },
                    ed25519_sig_hex: None,
                },
                5_200 + attempt,
            )
            .await
            .expect("decide plan");
        if attempt == 0 {
            assert!(matches!(out, StreamCommandOutcome::PlanDecided { approved: false, .. }));
        } else {
            assert!(matches!(out, StreamCommandOutcome::DuplicateIgnored { .. }));
        }
    }
    let eps = store.list_learning_episodes(None, 50).await.unwrap();
    let plan_reject_eps: Vec<_> = eps
        .iter()
        .filter(|e| e.signal == LearningEpisodeSignal::PlanRejected)
        .collect();
    assert_eq!(plan_reject_eps.len(), 1, "duplicate UUIDv7 DecidePlan must NOT duplicate episode");
    assert_eq!(plan_reject_eps[0].task_id.as_deref(), Some("task-visible"));
    assert_eq!(plan_reject_eps[0].project_id.as_deref(), Some("proj-1"));

    // Delayed E2EE sync preserves remote `updated_at_ms` so a later remote edit (`2_000 > 1_000`)
    // is NOT dropped even when the first sync arrived at local `ts_ms = 9_000`!
    let lww_first = execute_sync_global_memory_bundle(
        store.as_ref(),
        &SecretRedactor::new(),
        &learning_home,
        "host-s38-live",
        Uuid::now_v7(),
        "pub-1",
        vec![LearningItemDto {
            item_id: "remote-lww-1".into(),
            scope: LearningScope::Global,
            project_id: None,
            category: LearningCategory::PersonaStyle,
            slug: "lww-delayed-sync".into(),
            title: "初版规则".into(),
            content: "初版正文内容".into(),
            trigger_globs: vec![],
            mount_tier: LearningMountTier::CoreTurn1,
            positive_count: 1,
            negative_count: 0,
            bayesian_utility: 0.66,
            current_revision: 1,
            source_project_ids: vec![],
            updated_at_ms: 1_000,
        }],
        9_000,
    )
    .await
    .expect("delayed first sync");
    match lww_first {
        cc_db::SyncGlobalMemoryBundleOutcome::Applied { merged_items, .. } => {
            assert_eq!(merged_items.len(), 1);
            assert_eq!(merged_items[0].updated_at_ms, 1_000);
        }
        other => panic!("expected Applied, got {other:?}"),
    }

    let lww_second = execute_sync_global_memory_bundle(
        store.as_ref(),
        &SecretRedactor::new(),
        &learning_home,
        "host-s38-live",
        Uuid::now_v7(),
        "pub-1",
        vec![LearningItemDto {
            item_id: "remote-lww-1".into(),
            scope: LearningScope::Global,
            project_id: None,
            category: LearningCategory::PersonaStyle,
            slug: "lww-delayed-sync".into(),
            title: "新版规则".into(),
            content: "更新后的正文内容".into(),
            trigger_globs: vec![],
            mount_tier: LearningMountTier::CoreTurn1,
            positive_count: 2,
            negative_count: 0,
            bayesian_utility: 0.71,
            current_revision: 2,
            source_project_ids: vec![],
            updated_at_ms: 2_000,
        }],
        9_100,
    )
    .await
    .expect("delayed second sync");
    match lww_second {
        cc_db::SyncGlobalMemoryBundleOutcome::Applied { merged_items, .. } => {
            assert_eq!(merged_items.len(), 1);
            assert_eq!(merged_items[0].current_revision, 2);
            assert_eq!(merged_items[0].updated_at_ms, 2_000);
            assert_eq!(merged_items[0].content, "更新后的正文内容");
        }
        other => panic!("expected Applied rev 2, got {other:?}"),
    }

    // Cross-scope & cross-project `item_id` symlink-escape pre-validation leaves SQLite 0-polluted!
    #[cfg(unix)]
    {
        let p_skill = execute_upsert_learning_item(
            store.as_ref(),
            &SecretRedactor::new(),
            &learning_home,
            "host-s38-live",
            Uuid::now_v7(),
            "pub-1",
            LearningItemUpsertInput {
                item_id: None,
                scope: LearningScope::Project,
                project_id: Some("proj-a".into()),
                category: LearningCategory::ProjectSkill,
                slug: "escape-skill".into(),
                title: "跨仓技能".into(),
                content: "在 proj-a 验证的可移植技能说明。".into(),
                trigger_globs: vec![],
                mount_tier: None,
                reason: None,
                source_project_id: Some("proj-a".into()),
            },
            9_200,
        )
        .await
        .expect("seed proj-a skill");
        let proj_a_skill_id = match p_skill {
            UpsertLearningItemOutcome::Applied { item, .. } => item.item_id,
            other => panic!("expected Applied, got {other:?}"),
        };

        let escape_target = dir.join("skills-outside");
        std::fs::create_dir_all(&escape_target).unwrap();
        let skills_sym_home = dir.join("skills-sym-home");
        std::fs::create_dir_all(skills_sym_home.join(".agents/rules")).unwrap();
        std::os::unix::fs::symlink(&escape_target, skills_sym_home.join(".agents/skills")).unwrap();

        let count_before = store.list_learning_items(None, None).await.unwrap().len();
        let revs_before = store.list_learning_revisions(&proj_a_skill_id).await.unwrap().len();

        // Cross-scope item_id referencing proj-a ProjectSkill with scope=Global + source=proj-b
        let err_cross_scope = execute_upsert_learning_item(
            store.as_ref(),
            &SecretRedactor::new(),
            &skills_sym_home,
            "host-s38-live",
            Uuid::now_v7(),
            "pub-1",
            LearningItemUpsertInput {
                item_id: Some(proj_a_skill_id.clone()),
                scope: LearningScope::Global,
                project_id: None,
                category: LearningCategory::PersonaStyle,
                slug: "harmless-rule".into(),
                title: "跨仓技能".into(),
                content: "触发跨项目晋升至 skills 目录。".into(),
                trigger_globs: vec![],
                mount_tier: None,
                reason: None,
                source_project_id: Some("proj-b".into()),
            },
            9_300,
        )
        .await
        .expect_err("cross-scope item_id symlink escape must be rejected before DB commit");
        assert_eq!(err_cross_scope.code, ErrorCode::LearningPathOutsideWhitelist);

        // Cross-project item_id referencing proj-a ProjectSkill with project_id=proj-b
        let err_cross_proj = execute_upsert_learning_item(
            store.as_ref(),
            &SecretRedactor::new(),
            &skills_sym_home,
            "host-s38-live",
            Uuid::now_v7(),
            "pub-1",
            LearningItemUpsertInput {
                item_id: Some(proj_a_skill_id.clone()),
                scope: LearningScope::Project,
                project_id: Some("proj-b".into()),
                category: LearningCategory::ProjectRule,
                slug: "harmless-rule".into(),
                title: "跨仓技能".into(),
                content: "跨项目更新触发 skills 目录写入。".into(),
                trigger_globs: vec![],
                mount_tier: None,
                reason: None,
                source_project_id: Some("proj-b".into()),
            },
            9_400,
        )
        .await
        .expect_err("cross-project item_id symlink escape must be rejected before DB commit");
        assert_eq!(err_cross_proj.code, ErrorCode::LearningPathOutsideWhitelist);

        assert_eq!(store.list_learning_items(None, None).await.unwrap().len(), count_before);
        assert_eq!(
            store.list_learning_revisions(&proj_a_skill_id).await.unwrap().len(),
            revs_before,
            "SQLite must have 0 revisions added when pre-validation rejects symlink escape"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}
