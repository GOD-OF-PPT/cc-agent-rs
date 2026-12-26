//! Vertical TDD integration suite for `S-39` System 1 Three-Tier Model Rotation Distillation,
//! Zero-Output Zero-Discard Guard, Single-Flight Concurrency, Hidden Carrier Auto-Handoff (`>= 8` turns),
//! 3 Trigger Evaluators & Composer *MGM* Routing Suggestions (`FD-8 §8.2`).

use cc_adapters::{MockScenarioId, ScriptedMockHarness};
use cc_crypto::SecretRedactor;
use cc_db::{HostMutation, HostStore, SqliteHostStore};
use cc_engine::{
    CronClock, DistillationSlotAttempt, DistillationSlotCandidate, DistillationSlotRunner,
    ManualCronClock, MinimalTaskStreamPump, StreamCommandOutcome, compute_mgm_routing_suggestion,
    ingest_learning_episode, select_distillation_candidates, should_trigger_cron_distillation,
    should_trigger_idle_weight_distillation, validate_self_evolution_config,
};
use cc_protocol::{
    AppError, ClientCommand, ClientCommandEnvelope, DistillationRunStatus, DomainEvent,
    EffortLevel, ErrorCode, ExecutorTriple, HarnessKind, LEARNING_DISTILLATION_HANDOFF_TURNS,
    LearningCategory, LearningEpisodeDto, LearningEpisodeSignal, LearningEpisodeStatus,
    LearningItemUpsertInput, LearningMountTier, LearningScope, QuotaHealth,
    QuotaSnapshotDto, SelfEvolutionConfigDto, TaskStatus,
};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::Mutex;
use uuid::Uuid;

fn temp_test_dir(prefix: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "{prefix}-{}",
        &Uuid::now_v7().simple().to_string()[..8]
    ));
    std::fs::create_dir_all(&dir).expect("mkdir temp dir");
    dir
}

#[derive(Clone)]
enum ScriptedSlotBehavior {
    FailRateLimit,
    ZeroOutputNoTriage,
    ZeroOutputExplicitTriage,
    UpsertOne { slug: String, title: String },
}

struct ScriptedDistillationRunner {
    behaviors: Mutex<Vec<ScriptedSlotBehavior>>,
    calls: AtomicUsize,
    delay_ms: u64,
    observed_tiers: Mutex<Vec<(u8, HarnessKind, u32, bool)>>,
}

impl ScriptedDistillationRunner {
    fn new(behaviors: Vec<ScriptedSlotBehavior>, delay_ms: u64) -> Self {
        Self {
            behaviors: Mutex::new(behaviors),
            calls: AtomicUsize::new(0),
            delay_ms,
            observed_tiers: Mutex::new(Vec::new()),
        }
    }

    fn call_count(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl DistillationSlotRunner for ScriptedDistillationRunner {
    fn execute_slot<'a>(
        &'a self,
        candidate: &'a DistillationSlotCandidate,
        _episodes: &'a [LearningEpisodeDto],
        _carrier_task_id: &'a str,
        carrier_turn_count: u32,
        rotated_handoff: bool,
    ) -> Pin<Box<dyn Future<Output = Result<DistillationSlotAttempt, AppError>> + Send + 'a>> {
        Box::pin(async move {
            let idx = self.calls.fetch_add(1, Ordering::SeqCst);
            self.observed_tiers.lock().await.push((
                candidate.tier,
                candidate.triple.harness,
                carrier_turn_count,
                rotated_handoff,
            ));
            if self.delay_ms > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(self.delay_ms)).await;
            }
            let behavior = {
                let guard = self.behaviors.lock().await;
                guard
                    .get(idx)
                    .or_else(|| guard.last())
                    .cloned()
                    .unwrap_or(ScriptedSlotBehavior::ZeroOutputNoTriage)
            };
            match behavior {
                ScriptedSlotBehavior::FailRateLimit => Err(AppError::from_code(
                    ErrorCode::RateLimitExhausted,
                    None,
                    Some(candidate.triple.harness),
                )),
                ScriptedSlotBehavior::ZeroOutputNoTriage => Ok(DistillationSlotAttempt {
                    upserted_items: Vec::new(),
                    explicitly_triaged: false,
                }),
                ScriptedSlotBehavior::ZeroOutputExplicitTriage => Ok(DistillationSlotAttempt {
                    upserted_items: Vec::new(),
                    explicitly_triaged: true,
                }),
                ScriptedSlotBehavior::UpsertOne { slug, title } => Ok(DistillationSlotAttempt {
                    upserted_items: vec![LearningItemUpsertInput {
                        item_id: None,
                        scope: LearningScope::Global,
                        project_id: None,
                        category: LearningCategory::DefectGuardrail,
                        slug,
                        title,
                        content: "通过三层轮转洗炼沉淀的高信噪比防回归规则。".into(),
                        trigger_globs: vec![],
                        mount_tier: Some(LearningMountTier::CoreTurn1),
                        reason: Some("scripted_distill".into()),
                        source_project_id: None,
                    }],
                    explicitly_triaged: false,
                }),
            }
        })
    }
}

#[test]
fn s39_three_tier_selection_config_validation_and_mgm_routing_suggestion() {
    let default_triple = ExecutorTriple {
        harness: HarnessKind::Claude,
        model_id: "claude-sonnet-4-6".into(),
        effort: EffortLevel::High,
    };

    // 1. Config validation rejects > 5 fallback slots and invalid 6-field cron.
    let mut bad_cfg = SelfEvolutionConfigDto::default();
    for i in 0..6 {
        bad_cfg.fallback_distillers.push(ExecutorTriple {
            harness: HarnessKind::Codex,
            model_id: format!("gpt-5.{i}"),
            effort: EffortLevel::Medium,
        });
    }
    let err = validate_self_evolution_config(&bad_cfg, Some("host-1")).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidHostSettings);

    let bad_cron = SelfEvolutionConfigDto {
        cron_expr: "0 30 * * * *".into(),
        ..Default::default()
    };
    let cron_err = validate_self_evolution_config(&bad_cron, Some("host-1")).unwrap_err();
    assert_eq!(cron_err.code, ErrorCode::InvalidCronSchedule);

    // 2. 3-tier selection skips primary (>= 95%), keeps Tier 2 fallback (< 95%), and appends Tier 3 healthy spare (< 80%).
    let cfg = SelfEvolutionConfigDto {
        primary_distiller: Some(ExecutorTriple {
            harness: HarnessKind::Claude,
            model_id: "claude-opus-4-6".into(),
            effort: EffortLevel::High,
        }),
        fallback_distillers: vec![ExecutorTriple {
            harness: HarnessKind::Codex,
            model_id: "gpt-5.4".into(),
            effort: EffortLevel::Medium,
        }],
        allow_host_spare_pool: true,
        ..Default::default()
    };
    let quotas = vec![
        QuotaSnapshotDto {
            harness: HarnessKind::Claude,
            channel_id: "default".into(),
            usage_pct: 96.0,
            health: QuotaHealth::Warning,
            resets_at_ms: None,
            updated_at_ms: 1_000,
        },
        QuotaSnapshotDto {
            harness: HarnessKind::Codex,
            channel_id: "default".into(),
            usage_pct: 62.0,
            health: QuotaHealth::Healthy,
            resets_at_ms: None,
            updated_at_ms: 1_000,
        },
        QuotaSnapshotDto {
            harness: HarnessKind::Agy,
            channel_id: "spare-1".into(),
            usage_pct: 25.0,
            health: QuotaHealth::Healthy,
            resets_at_ms: None,
            updated_at_ms: 1_000,
        },
    ];
    let selected = select_distillation_candidates(&cfg, &default_triple, &quotas, None);
    assert_eq!(selected.len(), 2);
    assert_eq!(selected[0].tier, 2);
    assert_eq!(selected[0].triple.harness, HarnessKind::Codex);
    assert_eq!(selected[1].tier, 3);
    assert_eq!(selected[1].triple.harness, HarnessKind::Agy);
    // Primary config binding MUST NEVER be mutated!
    assert_eq!(
        cfg.primary_distiller.as_ref().unwrap().harness,
        HarnessKind::Claude
    );

    // 3. MGM suggestion requires >= 3 samples and recommends healthier/higher win-rate harness.
    let redactor = SecretRedactor::new();
    let too_few = vec![cc_protocol::HarnessRoutingPriorDto {
        domain_key: "rust".into(),
        harness: HarnessKind::Codex,
        model_id: "gpt-5.4".into(),
        rescue_wins: 1,
        golden_oneshots: 1,
        failures: 0,
        win_rate: 1.0,
        updated_at_ms: 2_000,
    }];
    assert!(
        compute_mgm_routing_suggestion(
            &too_few,
            Some("rust"),
            Some(&default_triple),
            &quotas,
            None,
            &redactor
        )
        .is_none()
    );

    let sufficient = vec![cc_protocol::HarnessRoutingPriorDto {
        domain_key: "rust".into(),
        harness: HarnessKind::Codex,
        model_id: "gpt-5.4".into(),
        rescue_wins: 2,
        golden_oneshots: 2,
        failures: 0,
        win_rate: 1.0,
        updated_at_ms: 2_000,
    }];
    let suggestion = compute_mgm_routing_suggestion(
        &sufficient,
        Some("rust"),
        Some(&default_triple),
        &quotas,
        None,
        &redactor,
    )
    .expect("must emit MGM recommendation when samples >= 3");
    assert_eq!(suggestion.recommended_triple.harness, HarnessKind::Codex);
    assert_eq!(suggestion.sample_count, 4);
    assert!((suggestion.win_rate_pct - 100.0).abs() < 0.01);

    // Already on recommended triple -> non-intrusive None!
    assert!(
        compute_mgm_routing_suggestion(
            &sufficient,
            Some("rust"),
            Some(&suggestion.recommended_triple),
            &quotas,
            None,
            &redactor
        )
        .is_none()
    );
}

#[tokio::test]
async fn s39_zero_discard_guard_rotation_all_exhausted_and_primary_immutability() {
    let dir = temp_test_dir("cc-s39-rot");
    let store = Arc::new(SqliteHostStore::open_in_memory("host-s39-rot").expect("mem db"));
    let redactor = SecretRedactor::new();

    // Seed project + user task so hidden carrier task invisibility is also verified.
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "pub-1",
            HostMutation::RegisterProject {
                project_id: "proj-1".into(),
                name: "demo".into(),
                repo_path: dir.to_string_lossy().into_owned(),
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
        .expect("register proj");

    let primary_triple = ExecutorTriple {
        harness: HarnessKind::Claude,
        model_id: "claude-opus-4-6".into(),
        effort: EffortLevel::High,
    };
    let fallback_triple = ExecutorTriple {
        harness: HarnessKind::Codex,
        model_id: "gpt-5.4".into(),
        effort: EffortLevel::Medium,
    };

    // Configure Primary (Claude) + 1 Fallback (Codex) + spare pool OFF for tight exhaustion control.
    let cfg = SelfEvolutionConfigDto {
        enabled: true,
        primary_distiller: Some(primary_triple.clone()),
        fallback_distillers: vec![fallback_triple.clone()],
        allow_host_spare_pool: false,
        cron_expr: "30 * * * *".into(),
        idle_trigger_secs: 90,
        min_pending_weight: 5,
        auto_sync_global_whitelist: true,
        auto_sync_project_instructions: true,
        updated_at_ms: 1_100,
    };
    store
        .put_self_evolution_config(cfg.clone())
        .await
        .expect("put cfg");

    // Seed a pending episode.
    ingest_learning_episode(
        store.as_ref(),
        &redactor,
        "host-s39-rot",
        Some("proj-1".into()),
        Some("task-u1".into()),
        LearningEpisodeSignal::TurnRollback,
        "修改协议类型后忘记重新生成 ts-rs 导致前端类型漂移",
        1_200,
    )
    .await
    .expect("ingest")
    .expect("persisted");

    // Case 1: Both Tier 1 (ZeroOutputNoTriage) and Tier 2 (FailRateLimit) fail to produce valid output!
    // MUST return DISTILLATION_ALL_MODELS_EXHAUSTED AND leave pending episode 100% untouched!
    let mock = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Claude,
        MockScenarioId::HappyStream,
    ));
    let failing_runner = Arc::new(ScriptedDistillationRunner::new(
        vec![
            ScriptedSlotBehavior::ZeroOutputNoTriage,
            ScriptedSlotBehavior::FailRateLimit,
        ],
        0,
    ));
    let pump_fail = MinimalTaskStreamPump::new("host-s39-rot", Arc::clone(&store), Arc::clone(&mock))
        .with_learning_home_dir(dir.join("home"))
        .with_distiller_runner(failing_runner.clone());

    let err = pump_fail
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-s39-rot".into(),
                client_pubkey_hex: "pub-1".into(),
                issued_at_ms: 2_000,
                command: ClientCommand::TriggerMemoryDistillation { project_id: None },
                ed25519_sig_hex: None,
            },
            2_000,
        )
        .await
        .expect_err("all tiers failed must return DistillationAllModelsExhausted");
    assert_eq!(err.code, ErrorCode::DistillationAllModelsExhausted);
    assert_eq!(failing_runner.call_count(), 2, "must advance from 0-output Tier 1 to Tier 2");

    // Pending episode MUST remain Pending (zero discard!)
    let pending_after_fail = store
        .list_learning_episodes(Some(LearningEpisodeStatus::Pending), 50)
        .await
        .expect("list pending");
    assert_eq!(pending_after_fail.len(), 1);
    assert_eq!(pending_after_fail[0].status, LearningEpisodeStatus::Pending);

    // Hidden carrier task MUST remain invisible in user `list_tasks`!
    assert!(store.list_tasks(None).await.expect("list_tasks").is_empty());

    // Case 2: Tier 1 returns 0 writebacks (no triage) -> auto-advances to Tier 2 which upserts 1 item!
    let recover_runner = Arc::new(ScriptedDistillationRunner::new(
        vec![
            ScriptedSlotBehavior::ZeroOutputNoTriage,
            ScriptedSlotBehavior::UpsertOne {
                slug: "always-export-ts-rs".into(),
                title: "改协议必跑 ts-rs".into(),
            },
        ],
        0,
    ));
    let pump_ok = MinimalTaskStreamPump::new("host-s39-rot", Arc::clone(&store), Arc::clone(&mock))
        .with_learning_home_dir(dir.join("home"))
        .with_distiller_runner(recover_runner.clone());

    let out = pump_ok
        .handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-s39-rot".into(),
                client_pubkey_hex: "pub-1".into(),
                issued_at_ms: 3_000,
                command: ClientCommand::TriggerMemoryDistillation { project_id: None },
                ed25519_sig_hex: None,
            },
            3_000,
        )
        .await
        .expect("fallback tier 2 succeeds");

    match out {
        StreamCommandOutcome::MemoryDistillationFinished { summary, .. } => {
            assert_eq!(summary.status, DistillationRunStatus::Completed);
            assert_eq!(summary.tier_used, 2);
            assert_eq!(summary.selected_triple, Some(fallback_triple));
            assert_eq!(summary.upserted_items, 1);
            assert_eq!(summary.processed_episodes, 1);
            assert_eq!(summary.pending_episodes_remaining, 0);
        }
        other => panic!("expected MemoryDistillationFinished, got {other:?}"),
    }

    // Primary distiller binding MUST remain completely untouched (`Claude`, NOT overwritten to `Codex`)!
    let saved_cfg = store.get_self_evolution_config().await.expect("cfg");
    assert_eq!(saved_cfg.primary_distiller, Some(primary_triple));
    assert!(
        store
            .list_learning_episodes(Some(LearningEpisodeStatus::Pending), 50)
            .await
            .unwrap()
            .is_empty()
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn s39_single_flight_coalescing_8_turn_handoff_and_trigger_evaluators() {
    let dir = temp_test_dir("cc-s39-sf");
    let store = Arc::new(SqliteHostStore::open_in_memory("host-s39-sf").expect("mem db"));
    let redactor = SecretRedactor::new();

    // 1. Single-Flight concurrency coalescing: two concurrent triggers run slot runner ONCE and return identical run_id!
    ingest_learning_episode(
        store.as_ref(),
        &redactor,
        "host-s39-sf",
        None,
        Some("task-sf".into()),
        LearningEpisodeSignal::TurnRollback,
        "并发洗炼去重验证规则",
        1_100,
    )
    .await
    .unwrap();

    let slow_runner = Arc::new(ScriptedDistillationRunner::new(
        vec![ScriptedSlotBehavior::UpsertOne {
            slug: "single-flight-rule".into(),
            title: "单飞锁验证".into(),
        }],
        80,
    ));
    let mock = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Claude,
        MockScenarioId::HappyStream,
    ));
    let pump = MinimalTaskStreamPump::new("host-s39-sf", Arc::clone(&store), Arc::clone(&mock))
        .with_learning_home_dir(dir.join("home"))
        .with_distiller_runner(slow_runner.clone());

    let p1 = pump.clone();
    let p2 = pump.clone();
    let (r1, r2) = tokio::join!(
        p1.handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-s39-sf".into(),
                client_pubkey_hex: "pub-1".into(),
                issued_at_ms: 2_000,
                command: ClientCommand::TriggerMemoryDistillation { project_id: None },
                ed25519_sig_hex: None,
            },
            2_000,
        ),
        p2.handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-s39-sf".into(),
                client_pubkey_hex: "pub-1".into(),
                issued_at_ms: 2_005,
                command: ClientCommand::TriggerMemoryDistillation { project_id: None },
                ed25519_sig_hex: None,
            },
            2_005,
        ),
    );
    let s1 = match r1.expect("r1") {
        StreamCommandOutcome::MemoryDistillationFinished { summary, .. } => summary,
        other => panic!("unexpected r1: {other:?}"),
    };
    let s2 = match r2.expect("r2") {
        StreamCommandOutcome::MemoryDistillationFinished { summary, .. } => summary,
        other => panic!("unexpected r2: {other:?}"),
    };
    assert_eq!(s1.run_id, s2.run_id, "Single-Flight must share identical run_id");
    assert_eq!(slow_runner.call_count(), 1, "Single-Flight must execute slot runner only ONCE");

    // 2. Carrier >= 8-turn auto-handoff rotation check (turns 2..=8 keep same window; turn 9 rotates!).
    let fast_runner = Arc::new(ScriptedDistillationRunner::new(
        vec![ScriptedSlotBehavior::ZeroOutputExplicitTriage],
        0,
    ));
    let pump_rot = MinimalTaskStreamPump::new("host-s39-sf", Arc::clone(&store), Arc::clone(&mock))
        .with_learning_home_dir(dir.join("home"))
        .with_distiller_runner(fast_runner.clone());

    let mut saw_rotation = false;
    for turn in 1..=(LEARNING_DISTILLATION_HANDOFF_TURNS + 1) {
        ingest_learning_episode(
            store.as_ref(),
            &redactor,
            "host-s39-sf",
            None,
            Some("task-rot".into()),
            LearningEpisodeSignal::TurnRollback,
            &format!("轮次 {turn} 测试物料"),
            3_000 + i64::from(turn),
        )
        .await
        .unwrap();
        let out = pump_rot
            .handle_command(
                ClientCommandEnvelope {
                    client_cmd_id: Uuid::now_v7(),
                    host_id: "host-s39-sf".into(),
                    client_pubkey_hex: "pub-1".into(),
                    issued_at_ms: 4_000 + i64::from(turn),
                    command: ClientCommand::TriggerMemoryDistillation { project_id: None },
                    ed25519_sig_hex: None,
                },
                4_000 + i64::from(turn),
            )
            .await
            .expect("rotation turn");
        if let StreamCommandOutcome::MemoryDistillationFinished { summary, .. } = out
            && turn == LEARNING_DISTILLATION_HANDOFF_TURNS + 1
        {
            assert!(summary.rotated_handoff, "turn 9 must trigger >= 8-turn auto handoff");
            assert_eq!(summary.carrier_turn_count, 1);
            saw_rotation = true;
        }
    }
    assert!(saw_rotation);

    // 3. Trigger #2 (weight >= 5 && idle >= 90s) and Trigger #3 (`croner` 30 * * * *).
    let cfg = SelfEvolutionConfigDto::default();
    assert!(!should_trigger_idle_weight_distillation(4, 90, &cfg));
    assert!(!should_trigger_idle_weight_distillation(5, 89, &cfg));
    assert!(should_trigger_idle_weight_distillation(5, 90, &cfg));

    let clock = ManualCronClock::new_utc(1_760_700_600_000); // exact UTC timestamp
    let tz = clock.timezone_mode();
    let t0 = 1_760_700_000_000i64; // 2025-10-17T11:20:00Z
    let t_before_30 = t0 + 5 * 60 * 1000; // 11:25:00Z
    let t_after_30 = t0 + 15 * 60 * 1000; // 11:35:00Z (crossed :30!)
    assert!(!should_trigger_cron_distillation(&cfg, Some(t0), t_before_30, tz));
    assert!(should_trigger_cron_distillation(&cfg, Some(t0), t_after_30, tz));

    // Verify snapshot read API returns clean Turn-1 bundle & config.
    let snap = pump
        .get_self_evolution_snapshot(None, None)
        .await
        .expect("snapshot");
    assert_eq!(snap.host_id, "host-s39-sf");
    assert!(!snap.items.is_empty());

    // 4. Single-Flight future cancellation safety (RAII Drop guard must release in_flight immediately).
    ingest_learning_episode(
        store.as_ref(),
        &redactor,
        "host-s39-sf",
        None,
        Some("task-cancel".into()),
        LearningEpisodeSignal::TurnRollback,
        "取消在途洗炼后不死锁",
        9_100,
    )
    .await
    .unwrap();

    let slow_cancel_runner = Arc::new(ScriptedDistillationRunner::new(
        vec![
            ScriptedSlotBehavior::UpsertOne {
                slug: "cancel-attempt-1".into(),
                title: "会被取消的轮次".into(),
            },
            ScriptedSlotBehavior::UpsertOne {
                slug: "after-cancel-ok".into(),
                title: "取消后立即可重新洗炼".into(),
            },
        ],
        500,
    ));
    let cancel_pump =
        MinimalTaskStreamPump::new("host-s39-sf", Arc::clone(&store), Arc::clone(&mock))
            .with_learning_home_dir(dir.join("home"))
            .with_distiller_runner(slow_cancel_runner);

    let aborted_handle = tokio::spawn({
        let p = cancel_pump.clone();
        async move {
            let _ = p
                .handle_command(
                    ClientCommandEnvelope {
                        client_cmd_id: Uuid::now_v7(),
                        host_id: "host-s39-sf".into(),
                        client_pubkey_hex: "pub-cancel".into(),
                        issued_at_ms: 9_200,
                        command: ClientCommand::TriggerMemoryDistillation { project_id: None },
                        ed25519_sig_hex: None,
                    },
                    9_200,
                )
                .await;
        }
    });
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    aborted_handle.abort();
    let _ = aborted_handle.await;

    // Immediately triggering a fresh run MUST succeed (zero deadlock!) within 2 seconds.
    let post_cancel = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        cancel_pump.handle_command(
            ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-s39-sf".into(),
                client_pubkey_hex: "pub-cancel".into(),
                issued_at_ms: 9_300,
                command: ClientCommand::TriggerMemoryDistillation { project_id: None },
                ed25519_sig_hex: None,
            },
            9_300,
        ),
    )
    .await
    .expect("must not deadlock after leader cancellation")
    .expect("post-cancel run succeeds");
    assert!(matches!(
        post_cancel,
        StreamCommandOutcome::MemoryDistillationFinished { .. }
    ));

    let _ = std::fs::remove_dir_all(&dir);
}
