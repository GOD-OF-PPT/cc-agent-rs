use cc_adapters::{MockScenarioId, MockTurnGate, ScriptedMockHarness};
use cc_crypto::DeviceIdentity;
use cc_db::{HostStore, NewHostEvent, SqliteHostStore};
use cc_engine::{MinimalTaskStreamPump, StreamCommandOutcome};
use cc_protocol::{
    ClientCommand, ClientCommandEnvelope, ConnectionPhase, DomainEvent, EffortLevel, ErrorCode,
    ExecutorTriple, HarnessKind, HostCapabilities, OfflineSkipReason, RouteTier, SteerMode,
    TurnErrorCategory, WIRE_PROTOCOL_MAJOR, WIRE_PROTOCOL_MINOR,
};
use cc_transport::{
    CommandAck, FourTierConfig, FourTierTransportRouter, HostEndpointState, HostTransport,
    Tier0IpcServer,
};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::timeout;
use uuid::Uuid;

fn make_caps() -> HostCapabilities {
    HostCapabilities {
        protocol_major: WIRE_PROTOCOL_MAJOR,
        protocol_minor: WIRE_PROTOCOL_MINOR,
        supports_turn_rollback: true,
        supports_remote_clone: true,
        supports_rmcp_team: true,
        supports_str0m_lan: false,
    }
}

fn make_cmd(
    host_id: &str,
    client_pubkey_hex: &str,
    cmd_id: Uuid,
    command: ClientCommand,
) -> ClientCommandEnvelope {
    ClientCommandEnvelope {
        client_cmd_id: cmd_id,
        host_id: host_id.to_owned(),
        client_pubkey_hex: client_pubkey_hex.to_owned(),
        issued_at_ms: 1_760_000_000_000,
        command,
        ed25519_sig_hex: None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn scenario_06_happy_stream_steer_interrupt_over_36b_aead_with_vps_stopped() {
    let db_path = std::env::temp_dir().join(format!("cc-s06-happy-{}.db", Uuid::now_v7()));
    let store =
        Arc::new(SqliteHostStore::open_file(&db_path, "host-mac-01").expect("open host db"));
    let harness = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Codex,
        MockScenarioId::HappyStream,
    ));
    let gate = MockTurnGate::new();
    harness.set_thinking_gate(Some(Arc::clone(&gate)));

    let pump = Arc::new(MinimalTaskStreamPump::new(
        "host-mac-01",
        Arc::clone(&store),
        Arc::clone(&harness),
    ));

    // Wire real Tier-0 IPC server over 36B AEAD WireFrame with VPS completely unreachable
    let host_identity = DeviceIdentity::from_seeds([0x31; 32], [0x32; 32]);
    let client_identity = DeviceIdentity::from_seeds([0x41; 32], [0x42; 32]);
    let pump_for_handler = Arc::clone(&pump);
    let rt_handle = tokio::runtime::Handle::current();

    let host_state = Arc::new(HostEndpointState::new(
        "host-mac-01",
        "MacBook-Pro-M4",
        host_identity.clone(),
        make_caps(),
        Arc::new(move |env| {
            let pump_c = Arc::clone(&pump_for_handler);
            let cmd_id = env.client_cmd_id;
            let res = tokio::task::block_in_place(|| {
                rt_handle.block_on(async move { pump_c.handle_command(env, 1_760_000_000_000).await })
            });
            match res {
                Ok(StreamCommandOutcome::TurnStarted { event_seq, .. })
                | Ok(StreamCommandOutcome::SkippedStale { event_seq, .. })
                | Ok(StreamCommandOutcome::SessionReset { event_seq, .. })
                | Ok(StreamCommandOutcome::ApprovalResolved { event_seq, .. })
                | Ok(StreamCommandOutcome::SessionTrustRevoked { event_seq })
                | Ok(StreamCommandOutcome::DiffCommentUpdated { event_seq, .. })
                | Ok(StreamCommandOutcome::DiffCommentsBatchSubmitted { event_seq, .. })
                | Ok(StreamCommandOutcome::TurnRolledBack { event_seq, .. })
                | Ok(StreamCommandOutcome::TaskDisposed { event_seq, .. })
                | Ok(StreamCommandOutcome::ExecutorSwitched { event_seq, .. })
                | Ok(StreamCommandOutcome::SafeSwitchbackCancelled { event_seq, .. })
                | Ok(StreamCommandOutcome::ExternalSessionTakenOver { event_seq, .. })
                | Ok(StreamCommandOutcome::ExternalSessionReleased { event_seq, .. })
                | Ok(StreamCommandOutcome::ExternalSessionDeltaSynced { event_seq, .. })
                | Ok(StreamCommandOutcome::GoalControlled { event_seq, .. })
                | Ok(StreamCommandOutcome::PlanDecided { event_seq, .. })
                | Ok(StreamCommandOutcome::TeamTemplateUpserted { event_seq, .. })
                | Ok(StreamCommandOutcome::TeamTemplateDeleted { event_seq, .. })
                | Ok(StreamCommandOutcome::AgentsMdSyncDecided { event_seq, .. })
                | Ok(StreamCommandOutcome::SupervisorTriggered { event_seq, .. })
                | Ok(StreamCommandOutcome::SupervisorEscalationResolved { event_seq, .. })
                | Ok(StreamCommandOutcome::DesignAssetProduced { event_seq, .. })
                | Ok(StreamCommandOutcome::DesignAssetDecided { event_seq, .. })
                | Ok(StreamCommandOutcome::CronJobUpserted { event_seq, .. })
                | Ok(StreamCommandOutcome::CronJobEnabledChanged { event_seq, .. })
                | Ok(StreamCommandOutcome::CronJobDeleted { event_seq, .. })
                | Ok(StreamCommandOutcome::CronJobTriggered { event_seq, .. })
                | Ok(StreamCommandOutcome::TaskMuteUpdated { event_seq, .. })
                | Ok(StreamCommandOutcome::TaskArchived { event_seq, .. })
                | Ok(StreamCommandOutcome::WorktreeGcExecuted { event_seq, .. })
                | Ok(StreamCommandOutcome::SecurityPostureUpdated { event_seq, .. })
                | Ok(StreamCommandOutcome::V1ProjectsImported { event_seq, .. })
                | Ok(StreamCommandOutcome::CutoverSignOffUpdated { event_seq, .. })
                | Ok(StreamCommandOutcome::LearningMutated { event_seq })
                | Ok(StreamCommandOutcome::SelfEvolutionConfigUpdated { event_seq })
                | Ok(StreamCommandOutcome::OptimizationMutated { event_seq }) => Ok((
                    CommandAck {
                        client_cmd_id: cmd_id,
                        queued_offline: false,
                        result_seq: Some(event_seq),
                        already_consumed: false,
                    },
                    vec![],
                )),
                Ok(StreamCommandOutcome::MemoryDistillationFinished { event_seq, .. }) => Ok((
                    CommandAck {
                        client_cmd_id: cmd_id,
                        queued_offline: false,
                        result_seq: event_seq,
                        already_consumed: false,
                    },
                    vec![],
                )),
                Ok(StreamCommandOutcome::DuplicateIgnored { result_seq }) => Ok((
                    CommandAck {
                        client_cmd_id: cmd_id,
                        queued_offline: false,
                        result_seq: Some(result_seq),
                        already_consumed: false,
                    },
                    vec![],
                )),
                Ok(StreamCommandOutcome::Steered { .. })
                | Ok(StreamCommandOutcome::Interrupted { .. }) => Ok((
                    CommandAck {
                        client_cmd_id: cmd_id,
                        queued_offline: false,
                        result_seq: None,
                        already_consumed: false,
                    },
                    vec![],
                )),
                Err(app_err) => Err(app_err),
            }
        }),
    ));

    // Bridge MinimalTaskStreamPump broadcast events directly into Tier-0 IPC HostEndpointState
    let mut pump_rx = pump.subscribe();
    let host_state_for_pump = Arc::clone(&host_state);
    let forwarder = tokio::spawn(async move {
        while let Ok(ev) = pump_rx.recv().await {
            host_state_for_pump.push_event(ev).await;
        }
    });

    let sock_path = std::env::temp_dir().join(format!("cc-s06-ipc-{}.sock", Uuid::now_v7()));
    let _ipc_server = Tier0IpcServer::bind(&sock_path, Arc::clone(&host_state))
        .await
        .expect("bind ipc");

    let mut cfg = FourTierConfig::new(
        "host-mac-01",
        "MacBook-Pro-M4",
        client_identity.clone(),
        host_identity.x25519_pubkey_bytes(),
        host_identity.target_key_prefix(),
    );
    cfg.ipc_socket_path = Some(sock_path.clone());
    // Intentionally point relay to unreachable dead port to prove VPS downtime has 0 impact on Tier-0 IPC
    cfg.relay_ws_url = Some("ws://127.0.0.1:1/ws/e2ee".to_owned());

    let router = FourTierTransportRouter::new(cfg);
    let route_state = router.reconnect_now().await.expect("connect tier0 ipc");
    assert_eq!(route_state.route_tier, RouteTier::Tier0Ipc);
    assert_eq!(route_state.phase, ConnectionPhase::Ready);
    assert!(!route_state.relay_reachable);

    let mut stream_rx = router.subscribe_events(0).await.expect("subscribe events");

    // 1. SendTurn over 36B AEAD Tier-0 IPC
    let turn1_cmd = make_cmd(
        "host-mac-01",
        &client_identity.ed25519_pubkey_hex(),
        Uuid::now_v7(),
        ClientCommand::SendTurn {
            task_id: "task-default".to_owned(),
            prompt: "请验证无气泡工程流与粘性追底锁".to_owned(),
            mentions: vec![],
            asset_hashes: vec![],
            expected_last_turn_seq: Some(0),
        },
    );
    let ack = router.send_command(turn1_cmd).await.expect("send turn 1");
    assert!(!ack.queued_offline);
    assert_eq!(ack.result_seq, Some(1));

    // Wait deterministically until MockTurnGate confirms we are mid-thinking (> 5 lines emitted)
    timeout(Duration::from_secs(3), gate.wait_entered_thinking())
        .await
        .expect("entered thinking");
    assert!(pump.is_task_running("task-default").await);

    // 2. Mid-turn SteerTurn over 36B AEAD Tier-0 IPC
    let steer_cmd = make_cmd(
        "host-mac-01",
        &client_identity.ed25519_pubkey_hex(),
        Uuid::now_v7(),
        ClientCommand::SteerTurn {
            task_id: "task-default".to_owned(),
            text: "补充 Rust 边界单测".to_owned(),
            force_preempt: false,
        },
    );
    router.send_command(steer_cmd).await.expect("send steer");
    gate.release();

    // Collect full turn 1 stream until TurnCompleted
    let mut received = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let ev = timeout(
            deadline.saturating_duration_since(tokio::time::Instant::now()),
            stream_rx.recv(),
        )
        .await
        .expect("event before timeout")
        .expect("stream open");
        let is_done = matches!(ev.event, DomainEvent::TurnCompleted { turn_seq: 1, .. });
        received.push(ev);
        if is_done {
            break;
        }
    }

    // Verify monotonic event_seq and every required stream primitive
    for pair in received.windows(2) {
        assert!(pair[1].event_seq > pair[0].event_seq);
    }
    assert!(received.iter().any(|e| matches!(
        &e.event,
        DomainEvent::TurnStarted { turn_seq: 1, prompt, .. } if prompt.contains("粘性追底锁")
    )));
    assert!(received.iter().any(|e| matches!(
        &e.event,
        DomainEvent::TurnSteered { turn_seq: 1, mode: SteerMode::NativeLive, text, .. } if text == "补充 Rust 边界单测"
    )));
    assert!(received.iter().any(|e| matches!(
        &e.event,
        DomainEvent::ThinkingCompleted { summary_lines: 18, duration_ms: 3200 }
    )));
    assert!(received.iter().any(|e| matches!(
        &e.event,
        DomainEvent::MessageCompleted { full_text, tps } if full_text.contains("```rust") && (*tps - 74.6).abs() < 0.01
    )));

    // Confirm SQLite WAL persisted exact same monotonic event_seq sequence
    let replayed = store.replay_since(0, 500).await.expect("replay_since");
    assert_eq!(replayed.len(), received.len());
    assert!(!pump.is_task_running("task-default").await);

    // 3. InterruptTask on Idle returns structured ErrorCode::TaskAlreadyIdle
    let idle_interrupt_err = pump
        .handle_command(
            make_cmd(
                "host-mac-01",
                &client_identity.ed25519_pubkey_hex(),
                Uuid::now_v7(),
                ClientCommand::InterruptTask {
                    task_id: "task-default".to_owned(),
                },
            ),
            1_760_000_005_000,
        )
        .await
        .expect_err("interrupt idle must return TaskAlreadyIdle");
    assert_eq!(idle_interrupt_err.code, ErrorCode::TaskAlreadyIdle);

    // 4. Turn 2 mid-thinking InterruptTask cleanly stops stream and returns to Idle
    let gate2 = MockTurnGate::new();
    harness.set_thinking_gate(Some(Arc::clone(&gate2)));
    let turn2_cmd = make_cmd(
        "host-mac-01",
        &client_identity.ed25519_pubkey_hex(),
        Uuid::now_v7(),
        ClientCommand::SendTurn {
            task_id: "task-default".to_owned(),
            prompt: "验证中断控制".to_owned(),
            mentions: vec![],
            asset_hashes: vec![],
            expected_last_turn_seq: Some(1),
        },
    );
    router.send_command(turn2_cmd).await.expect("send turn 2");
    timeout(Duration::from_secs(3), gate2.wait_entered_thinking())
        .await
        .expect("turn 2 thinking");

    let interrupt_cmd = make_cmd(
        "host-mac-01",
        &client_identity.ed25519_pubkey_hex(),
        Uuid::now_v7(),
        ClientCommand::InterruptTask {
            task_id: "task-default".to_owned(),
        },
    );
    router
        .send_command(interrupt_cmd)
        .await
        .expect("interrupt turn 2");

    let mut saw_turn2_done = false;
    let deadline2 = tokio::time::Instant::now() + Duration::from_secs(3);
    while !saw_turn2_done {
        let ev = timeout(
            deadline2.saturating_duration_since(tokio::time::Instant::now()),
            stream_rx.recv(),
        )
        .await
        .expect("turn 2 completion")
        .expect("stream open");
        if matches!(ev.event, DomainEvent::TurnCompleted { turn_seq: 2, .. }) {
            saw_turn2_done = true;
        }
    }
    assert!(!pump.is_task_running("task-default").await);

    forwarder.abort();
    let _ = std::fs::remove_file(&sock_path);
    let _ = std::fs::remove_file(&db_path);
}

#[tokio::test]
async fn scenario_06_idempotent_dedup_stale_causality_skip_and_turn_failed() {
    let db_path = std::env::temp_dir().join(format!("cc-s06-guard-{}.db", Uuid::now_v7()));
    let store =
        Arc::new(SqliteHostStore::open_file(&db_path, "host-mac-01").expect("open host db"));
    let harness = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Codex,
        MockScenarioId::ImeAndDraftPersistence,
    ));
    let pump = MinimalTaskStreamPump::new("host-mac-01", Arc::clone(&store), Arc::clone(&harness));
    let mut rx = pump.subscribe();

    // 1. UUIDv7 idempotency: duplicate client_cmd_id executes exactly once
    let shared_cmd_id = Uuid::now_v7();
    let env = make_cmd(
        "host-mac-01",
        "client-a",
        shared_cmd_id,
        ClientCommand::SendTurn {
            task_id: "task-ime".to_owned(),
            prompt: "中文草稿校验 token=sk-9876543210fedcba9876543210fedcba".to_owned(),
            mentions: vec![],
            asset_hashes: vec![],
            expected_last_turn_seq: Some(0),
        },
    );
    let first = pump
        .handle_command(env.clone(), 1_760_000_010_000)
        .await
        .expect("first turn");
    let first_seq = match first {
        StreamCommandOutcome::TurnStarted { turn_seq: 1, event_seq } => event_seq,
        other => panic!("unexpected outcome: {other:?}"),
    };
    let dup = pump
        .handle_command(env, 1_760_000_010_050)
        .await
        .expect("dup turn");
    assert_eq!(
        dup,
        StreamCommandOutcome::DuplicateIgnored {
            result_seq: first_seq
        }
    );

    // Wait for turn 1 completion and verify SecretRedactor scrubbed the prompt
    loop {
        let ev = timeout(Duration::from_secs(3), rx.recv())
            .await
            .expect("recv")
            .expect("broadcast");
        if let DomainEvent::TurnStarted { prompt, .. } = &ev.event {
            assert!(!prompt.contains("sk-9876543210fedcba9876543210fedcba"));
            assert!(prompt.contains("[REDACTED]"));
        }
        if matches!(ev.event, DomainEvent::TurnCompleted { turn_seq: 1, .. }) {
            break;
        }
    }

    // 2. Stale causality offline command (`expected_last_turn_seq = 0 < last_turn_seq = 1`) -> OfflineCommandSkipped with verbatim draft
    let stale_cmd_id = Uuid::now_v7();
    let stale_out = pump
        .handle_command(
            make_cmd(
                "host-mac-01",
                "client-ios",
                stale_cmd_id,
                ClientCommand::SendTurn {
                    task_id: "task-ime".to_owned(),
                    prompt: "请补充离线信箱陈旧指令温和退回草稿单测".to_owned(),
                    mentions: vec![],
                    asset_hashes: vec![],
                    expected_last_turn_seq: Some(0),
                },
            ),
            1_760_000_020_000,
        )
        .await
        .expect("stale skip");
    assert!(matches!(
        stale_out,
        StreamCommandOutcome::SkippedStale {
            reason: OfflineSkipReason::TurnSeqStale,
            ..
        }
    ));

    let skipped_ev = timeout(Duration::from_secs(2), rx.recv())
        .await
        .expect("skipped recv")
        .expect("broadcast");
    assert!(matches!(
        skipped_ev.event,
        DomainEvent::OfflineCommandSkipped {
            client_cmd_id,
            reason: OfflineSkipReason::TurnSeqStale,
            restored_draft: Some(ref draft),
        } if client_cmd_id == stale_cmd_id && draft == "请补充离线信箱陈旧指令温和退回草稿单测"
    ));

    // 3. TurnExecutionFailure emits structured TurnFailed (`ErrorCode::TurnExecutionFailed`, `retryable: true`)
    harness.set_scenario(MockScenarioId::TurnExecutionFailure);
    pump.handle_command(
        make_cmd(
            "host-mac-01",
            "client-a",
            Uuid::now_v7(),
            ClientCommand::SendTurn {
                task_id: "task-ime".to_owned(),
                prompt: "触发可控网络波动失败".to_owned(),
                mentions: vec![],
                asset_hashes: vec![],
                expected_last_turn_seq: Some(1),
            },
        ),
        1_760_000_030_000,
    )
    .await
    .expect("start failing turn");

    loop {
        let ev = timeout(Duration::from_secs(3), rx.recv())
            .await
            .expect("fail recv")
            .expect("broadcast");
        if let DomainEvent::TurnFailed {
            category,
            error,
            retryable,
            ..
        } = ev.event
        {
            assert_eq!(category, TurnErrorCategory::TransientNetwork);
            assert_eq!(error.code, ErrorCode::TurnExecutionFailed);
            assert!(retryable);
            assert!(error.summary.contains("模拟网络波动"));
            break;
        }
    }

    let _ = std::fs::remove_file(&db_path);
}

#[tokio::test]
async fn scenario_06_10k_events_backfill_pagination_zero_gaps_zero_busy() {
    let db_path = std::env::temp_dir().join(format!("cc-s06-10k-{}.db", Uuid::now_v7()));
    let store = SqliteHostStore::open_file(&db_path, "host-mac-01").expect("open host db");
    let triple = ExecutorTriple {
        harness: HarnessKind::Codex,
        model_id: "gpt-5.4".to_owned(),
        effort: EffortLevel::High,
    };
    let domain_events = ScriptedMockHarness::build_backfill_events(10_000, &triple);
    assert_eq!(domain_events.len(), 10_000);

    // Insert 10,000 events in 500-event chunks through single-writer SQLite WAL actor (`BUSY == 0`)
    let mut ts = 1_760_000_000_000_i64;
    for chunk in domain_events.chunks(500) {
        let batch: Vec<NewHostEvent> = chunk
            .iter()
            .cloned()
            .map(|event| {
                ts += 1;
                NewHostEvent {
                    project_id: Some("proj-mock".to_owned()),
                    task_id: Some("task-10k".to_owned()),
                    session_id: Some("sess-10k".to_owned()),
                    ts_ms: ts,
                    causality_cmd_id: None,
                    event,
                }
            })
            .collect();
        store
            .append_system_events(batch)
            .await
            .expect("append 500-event chunk");
    }

    // Verify upward lazy pagination `fetch_events_before` across 3 consecutive 100-event pages
    // (`cc-db` returns rows ordered by `event_seq DESC`, so `last()` is the oldest cursor for the next page).
    let page1 = store
        .fetch_events_before("task-10k", 10_001, 100)
        .await
        .expect("page 1");
    assert_eq!(page1.len(), 100);
    assert_eq!(page1.first().unwrap().event_seq, 10_000);
    assert_eq!(page1.last().unwrap().event_seq, 9_901);

    let page2 = store
        .fetch_events_before("task-10k", page1.last().unwrap().event_seq, 100)
        .await
        .expect("page 2");
    assert_eq!(page2.len(), 100);
    assert_eq!(page2.first().unwrap().event_seq, 9_900);
    assert_eq!(page2.last().unwrap().event_seq, 9_801);

    let page3 = store
        .fetch_events_before("task-10k", page2.last().unwrap().event_seq, 100)
        .await
        .expect("page 3");
    assert_eq!(page3.len(), 100);
    assert_eq!(page3.first().unwrap().event_seq, 9_800);
    assert_eq!(page3.last().unwrap().event_seq, 9_701);

    // Exhaust beginning cleanly
    let earliest = store
        .fetch_events_before("task-10k", 1, 100)
        .await
        .expect("earliest empty");
    assert!(earliest.is_empty());

    let _ = std::fs::remove_file(&db_path);
}

#[tokio::test]
async fn stream_pump_unconditionally_redacts_adapter_error_summaries_before_wal_and_broadcast() {
    use cc_adapters::{
        AdapterCancelToken, AdapterError, EventSink, HarnessAdapter, HarnessCapabilities,
        QuotaSample, SteerReceiver, TurnOutcome, TurnSpec,
    };
    use std::path::Path;

    struct SecretLeakingAdapter;
    impl HarnessAdapter for SecretLeakingAdapter {
        fn kind(&self) -> HarnessKind {
            HarnessKind::Codex
        }
        async fn probe_capabilities(&self) -> Result<HarnessCapabilities, AdapterError> {
            unreachable!()
        }
        async fn run_turn(
            &self,
            _spec: TurnSpec,
            _sink: EventSink,
            _steer_rx: SteerReceiver,
            _cancel: AdapterCancelToken,
        ) -> Result<TurnOutcome, AdapterError> {
            Err(AdapterError::ExecutionFailed {
                detail: "upstream rejected key sk-11223344556677889900aabbccddeeff".to_owned(),
            })
        }
        async fn extract_authoritative_handoff(
            &self,
            _session_anchor: &str,
            _worktree: &Path,
        ) -> Result<Option<String>, AdapterError> {
            Ok(None)
        }
        async fn probe_quota(&self) -> Result<Vec<QuotaSample>, AdapterError> {
            Ok(vec![])
        }
    }

    let db_path = std::env::temp_dir().join(format!("cc-s06-redact-{}.db", Uuid::now_v7()));
    let store = Arc::new(SqliteHostStore::open_file(&db_path, "host-mac-01").expect("open db"));
    let pump = MinimalTaskStreamPump::new(
        "host-mac-01",
        Arc::clone(&store),
        Arc::new(SecretLeakingAdapter),
    );
    let mut rx = pump.subscribe();

    pump.handle_command(
        make_cmd(
            "host-mac-01",
            "client-a",
            Uuid::now_v7(),
            ClientCommand::SendTurn {
                task_id: "task-redact".to_owned(),
                prompt: "trigger adapter error".to_owned(),
                mentions: vec![],
                asset_hashes: vec![],
                expected_last_turn_seq: Some(0),
            },
        ),
        1_760_000_050_000,
    )
    .await
    .expect("send turn");

    loop {
        let ev = timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("recv")
            .expect("broadcast");
        if let DomainEvent::TurnFailed { error, .. } = ev.event {
            assert!(!error.summary.contains("sk-11223344556677889900aabbccddeeff"));
            assert!(error.summary.contains("[REDACTED]"));
            break;
        }
    }

    let persisted = store.replay_since(0, 50).await.expect("replay");
    for env in persisted {
        if let DomainEvent::TurnFailed { error, .. } = env.event {
            assert!(!error.summary.contains("sk-11223344556677889900aabbccddeeff"));
            assert!(error.summary.contains("[REDACTED]"));
        }
    }

    let _ = std::fs::remove_file(&db_path);
}
