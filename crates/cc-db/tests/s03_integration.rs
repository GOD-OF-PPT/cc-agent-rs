use cc_db::{
    CLIENT_REPLICA_SCHEMA_SQL, ClientReplicaStore, CommitOutcome, DbError, HOST_SCHEMA_SQL,
    HostMutation, HostStore, NewHostEvent, SCHEMA_VERSION, SUPPORTED_USER_VERSION,
    SqliteClientReplicaStore, SqliteHostStore,
};
use cc_protocol::{
    ApprovalResolution, AssetState, ClientForm, DomainEvent, EffortLevel, ErrorCode, EventEnvelope,
    ExecutorTriple, HarnessKind, HostSummary, PermissionLevel, QuotaHealth, RiskLevel, RoleSlot,
    TaskStatus, WorkMode,
};
use std::collections::HashSet;
use std::time::Instant;
use uuid::Uuid;

fn temp_db_path(label: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join("cc-agent-rs-db-tests");
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir.join(format!("{label}-{}.db", Uuid::now_v7().simple()))
}

fn cleanup_db_files(path: &std::path::Path) {
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(format!("{}-wal", path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", path.display()));
}

#[test]
fn schema_version_tracks_protocol_major_and_migrations_have_zero_triggers() {
    assert_eq!(SCHEMA_VERSION, 2);
    assert!(
        !HOST_SCHEMA_SQL.to_ascii_uppercase().contains("CREATE TRIGGER"),
        "0001_host_init.sql must never define synchronous FTS5 triggers"
    );
    assert!(
        !CLIENT_REPLICA_SCHEMA_SQL
            .to_ascii_uppercase()
            .contains("CREATE TRIGGER"),
        "0001_client_replica_init.sql must never define synchronous FTS5 triggers"
    );
}

#[tokio::test]
async fn test_03_idempotent_concurrency_zero_busy_and_exact_once_dedup() {
    let path = temp_db_path("idempotent-concurrency");
    let store = SqliteHostStore::open_file(&path, "host-mac-01").expect("open host db");

    // 0. Non-UUIDv7 (e.g. NIL or non-RFC-9562 variant) must be rejected cleanly
    let non_v7 = Uuid::nil();
    let bad_uuid_err = store
        .commit_idempotent(
            non_v7,
            "client-pub-a",
            HostMutation::AppendEvent {
                project_id: None,
                task_id: None,
                session_id: None,
                ts_ms: 1,
                event: DomainEvent::MessageDelta { text: "x".into() },
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(bad_uuid_err, DbError::InvalidArgument(_)));

    // 1. 10 concurrent callers submit the EXACT SAME client_cmd_id -> only 1 Applied, 9 Duplicate
    let shared_cmd = Uuid::now_v7();
    let mut dedup_handles = Vec::new();
    for i in 0..10usize {
        let s = store.clone();
        dedup_handles.push(tokio::spawn(async move {
            s.commit_idempotent(
                shared_cmd,
                "client-pub-a",
                HostMutation::PairAuthorizedClient {
                    client_pubkey_hex: "client-pub-a".into(),
                    x25519_pubkey_hex: "client-x-a".into(),
                    device_alias: format!("Device-{i}"),
                    client_form: ClientForm::DesktopNative,
                    paired_at_ms: 1_760_000_000_000,
                    vapid_sub_json: None,
                },
            )
            .await
            .expect("commit")
        }));
    }

    let mut applied_count = 0usize;
    let mut dup_count = 0usize;
    let mut observed_seq = None;
    for h in dedup_handles {
        match h.await.expect("join") {
            CommitOutcome::Applied { envelope } => {
                applied_count += 1;
                observed_seq = Some(envelope.event_seq);
            }
            CommitOutcome::Duplicate { result_seq } => {
                dup_count += 1;
                assert_eq!(result_seq, 1);
            }
        }
    }
    assert_eq!(applied_count, 1);
    assert_eq!(dup_count, 9);
    assert_eq!(observed_seq, Some(1));
    assert!(store.is_client_authorized("client-pub-a").await.unwrap());

    // 2. 8 concurrent Tokio tasks write 5,000 events (625 each) via unique UUIDv7 commands
    let mut write_handles = Vec::new();
    for worker in 0..8usize {
        let s = store.clone();
        write_handles.push(tokio::spawn(async move {
            for j in 0..625usize {
                let cmd_id = Uuid::now_v7();
                let out = s
                    .commit_idempotent(
                        cmd_id,
                        "client-pub-a",
                        HostMutation::AppendEvent {
                            project_id: Some("proj-1".into()),
                            task_id: Some(format!("task-{}", worker % 4)),
                            session_id: Some(format!("sess-{worker}")),
                            ts_ms: 1_760_000_100_000 + (worker * 1000 + j) as i64,
                            event: DomainEvent::MessageDelta {
                                text: format!("worker-{worker}-msg-{j}"),
                            },
                        },
                    )
                    .await
                    .expect("concurrent commit");
                assert!(matches!(out, CommitOutcome::Applied { .. }));
            }
        }));
    }
    for h in write_handles {
        h.await.expect("writer join");
    }

    assert_eq!(store.busy_count(), 0, "SQLITE_BUSY must be strictly 0");

    // Verify strictly contiguous monotonic sequence 1..=5001 via replay_since
    let mut seen = 0u64;
    let mut cursor = 0u64;
    loop {
        let batch = store.replay_since(cursor, 2000).await.expect("replay");
        if batch.is_empty() {
            break;
        }
        for ev in batch {
            seen += 1;
            assert_eq!(ev.event_seq, seen);
            cursor = ev.event_seq;
        }
    }
    assert_eq!(seen, 5001);

    // 3. Duplicate repo_path -> ProjectPathAlreadyExists
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "client-pub-a",
            HostMutation::RegisterProject {
                project_id: "proj-dup-1".into(),
                name: "Repo".into(),
                repo_path: "/Users/gordon/githome/cc-agent-rs".into(),
                github_repo: None,
                default_branch: "main".into(),
                fallback_chain: Vec::new(),
                created_at_ms: 1,
                event: DomainEvent::HostDoctorUpdated {
                    tools_json: "[]".into(),
                    service_active: true,
                    discovered_models: Vec::new(),
                    channels: Vec::new(),
                },
            },
        )
        .await
        .expect("first register");
    let dup_err = store
        .commit_idempotent(
            Uuid::now_v7(),
            "client-pub-a",
            HostMutation::RegisterProject {
                project_id: "proj-dup-2".into(),
                name: "Repo2".into(),
                repo_path: "/Users/gordon/githome/cc-agent-rs".into(),
                github_repo: None,
                default_branch: "main".into(),
                fallback_chain: Vec::new(),
                created_at_ms: 2,
                event: DomainEvent::HostDoctorUpdated {
                    tools_json: "[]".into(),
                    service_active: true,
                    discovered_models: Vec::new(),
                    channels: Vec::new(),
                },
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(dup_err, DbError::ProjectPathAlreadyExists(_)));
    assert_eq!(
        dup_err.to_app_error(None).code,
        ErrorCode::ProjectPathAlreadyExists
    );

    // 4. main_dir write exclusivity -> WorkspaceMainDirBusy
    let triple = ExecutorTriple {
        harness: HarnessKind::Codex,
        model_id: "gpt-5.4".into(),
        effort: EffortLevel::High,
    };
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "client-pub-a",
            HostMutation::CreateTask {
                task_id: "task-main-1".into(),
                project_id: "proj-dup-1".into(),
                title: "First main task".into(),
                work_mode: WorkMode::MainDir,
                branch_name: Some("main".into()),
                base_branch: Some("main".into()),
                worktree_path: None,
                status: TaskStatus::Running,
                permission_level: PermissionLevel::Supervised,
                default_triple: triple.clone(),
                channel_id: None,
                team_template_json: None,
                created_at_ms: 10,
                event: DomainEvent::MessageDelta {
                    text: "started".into(),
                },
            },
        )
        .await
        .expect("first main_dir task");
    let busy_err = store
        .commit_idempotent(
            Uuid::now_v7(),
            "client-pub-a",
            HostMutation::CreateTask {
                task_id: "task-main-2".into(),
                project_id: "proj-dup-1".into(),
                title: "Conflicting main task".into(),
                work_mode: WorkMode::MainDir,
                branch_name: Some("main".into()),
                base_branch: Some("main".into()),
                worktree_path: None,
                status: TaskStatus::Queued,
                permission_level: PermissionLevel::Supervised,
                default_triple: triple,
                channel_id: None,
                team_template_json: None,
                created_at_ms: 11,
                event: DomainEvent::MessageDelta {
                    text: "blocked".into(),
                },
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(busy_err, DbError::WorkspaceMainDirBusy(_)));
    assert_eq!(
        busy_err.to_app_error(None).code,
        ErrorCode::WorkspaceMainDirBusy
    );

    // 5. RevokeAuthorizedClient + unknown client rejection
    store
        .commit_idempotent(
            Uuid::now_v7(),
            "client-pub-a",
            HostMutation::RevokeAuthorizedClient {
                client_pubkey_hex: "client-pub-a".into(),
                revoked_at_ms: 1_760_000_999_000,
            },
        )
        .await
        .expect("revoke existing client");
    assert!(!store.is_client_authorized("client-pub-a").await.unwrap());

    let missing_revoke = store
        .commit_idempotent(
            Uuid::now_v7(),
            "client-pub-a",
            HostMutation::RevokeAuthorizedClient {
                client_pubkey_hex: "non-existent-key".into(),
                revoked_at_ms: 1_760_000_999_999,
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(missing_revoke, DbError::InvalidArgument(_)));

    drop(store);
    cleanup_db_files(&path);
}

#[tokio::test]
async fn test_03_async_fts5_100k_and_short_query_and_special_symbols() {
    let path = temp_db_path("async-fts5-100k");
    let store = SqliteHostStore::open_file(&path, "host-mac-01").expect("open host db");

    // Bulk-load 100,000 mixed CJK / English / Rust code events in 20 batches of 5,000
    let total_rows = 100_000usize;
    let chunk = 5_000usize;
    for base in (0..total_rows).step_by(chunk) {
        let mut batch = Vec::with_capacity(chunk);
        for offset in 0..chunk {
            let i = base + offset + 1;
            let text = match i {
                10_001 | 50_001 | 95_001 => {
                    format!("任务 #{i} 触发了孙进程回收机制并执行 killpg 清理全部孤儿进程")
                }
                20_002 | 60_002 | 96_002 => {
                    format!("完成 AgentHarness 无损热切换 (Claude -> Codex)，保留 seq={i} 游标")
                }
                99_950 => "本地双端缓存命中与 foo:bar* 特殊符号检索验证 rs".to_owned(),
                _ => match i % 4 {
                    0 => format!("fn dispatch_turn_{i}(ctx: &TaskContext) -> Result<()>"),
                    1 => format!("crates/cc-db/src/mod_{}.rs 通过 cargo clippy 校验", i % 200),
                    2 => format!("tool_result: cargo test passed ({} assertions)", i % 64 + 1),
                    _ => format!("双模客户端同步完成 since_seq={i} latency=0.4ms"),
                },
            };
            batch.push(NewHostEvent {
                project_id: Some("proj-1".into()),
                task_id: Some(format!("task-{:02}", i % 10)),
                session_id: Some("sess-1".into()),
                ts_ms: 1_760_000_000_000 + i as i64,
                causality_cmd_id: None,
                event: DomainEvent::MessageCompleted {
                    full_text: text,
                    tps: 65.0,
                },
            });
        }
        store.append_system_events(batch).await.expect("bulk append");
    }

    // Flush async FTS5 indexer to catch up all 100,000 rows
    let _indexed = store.flush_fts().await.expect("flush fts");
    let lag: u64 = HostStore::fts_lag_count(&store).await.unwrap();
    assert_eq!(lag, 0);
    assert_eq!(store.busy_count(), 0);

    // 1. CJK & English >= 3-char FTS5 trigram queries (measure P95 over 20 runs)
    let queries = [
        "孙进程回收",
        "无损热切换",
        "dispatch_turn_50000",
        "cargo clippy",
    ];
    let mut latencies_ms = Vec::new();
    for _ in 0..5 {
        for q in queries {
            let t0 = Instant::now();
            let hits = store.search_events(q, None, 20).await.expect("fts query");
            latencies_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
            assert!(!hits.is_empty(), "expected hits for query '{q}'");
        }
    }
    latencies_ms.sort_by(|a, b| a.total_cmp(b));
    let p95_idx = ((latencies_ms.len() as f64 * 0.95).ceil() as usize)
        .saturating_sub(1)
        .min(latencies_ms.len() - 1);
    let p95_ms = latencies_ms[p95_idx];
    let threshold_ms = if cfg!(debug_assertions) { 40.0 } else { 10.0 };
    assert!(
        p95_ms < threshold_ms,
        "100k FTS5 P95 {p95_ms:.2}ms exceeded {threshold_ms}ms"
    );

    // 2. < 3-char fallback LIKE ("rs", "缓存") hits cleanly and returns descending order
    let short_cjk = store.search_events("缓存", None, 10).await.expect("short cjk");
    assert!(!short_cjk.is_empty(), "short CJK fallback must hit");
    let short_ascii = store.search_events("rs", None, 10).await.expect("short ascii");
    assert!(!short_ascii.is_empty(), "short ASCII fallback must hit");
    for pair in short_ascii.windows(2) {
        assert!(pair[0].event_seq > pair[1].event_seq);
    }

    // 3. Special FTS5 syntax chars ("foo:bar*") must NOT fail with SQL syntax error
    let special = store
        .search_events("foo:bar*", None, 10)
        .await
        .expect("special fts chars must succeed");
    assert!(!special.is_empty());

    drop(store);
    cleanup_db_files(&path);
}

#[tokio::test]
async fn test_03_before_seq_pagination_no_gaps_no_duplicates() {
    let store = SqliteHostStore::open_in_memory("host-mem").expect("open mem");
    let mut events = Vec::new();
    for i in 1..=250u64 {
        events.push(NewHostEvent {
            project_id: Some("p1".into()),
            task_id: Some("task-page".into()),
            session_id: None,
            ts_ms: 1_760_000_000_000 + i as i64,
            causality_cmd_id: None,
            event: DomainEvent::MessageDelta {
                text: format!("line-{i}"),
            },
        });
    }
    store.append_system_events(events).await.expect("seed");

    let mut collected = Vec::new();
    let mut cursor = u64::MAX;
    loop {
        let page = store
            .fetch_events_before("task-page", cursor, 100)
            .await
            .expect("fetch page");
        if page.is_empty() {
            break;
        }
        for ev in &page {
            if let Some(&prev) = collected.last() {
                assert!(ev.event_seq < prev, "must be strictly descending");
            }
            collected.push(ev.event_seq);
        }
        cursor = page.last().unwrap().event_seq;
    }
    assert_eq!(collected.len(), 250);
    assert_eq!(collected[0], 250);
    assert_eq!(collected[249], 1);
}

#[tokio::test]
async fn test_03_multi_host_replica_isolation_projections_and_host_removal() {
    let path = temp_db_path("replica-isolation");
    let replica = SqliteClientReplicaStore::open_file(&path).expect("open file replica");

    for (host_id, alias, needle) in [
        ("host-mac", "Mac-Studio", "macOS launchd 守护进程就绪"),
        ("host-win11", "Win11-Workstation", "Win11 JobObject 守护进程就绪"),
    ] {
        replica
            .upsert_host_summary(
                HostSummary {
                    host_id: host_id.into(),
                    alias: alias.into(),
                    os_kind: if host_id == "host-mac" {
                        "macos"
                    } else {
                        "windows"
                    }
                    .into(),
                    online: true,
                    rtt_ms: Some(12),
                    route_tier: Some("tier1_lan".into()),
                    last_event_seq: 0,
                    authorized_device_count: 0,
                },
                1_760_000_000_000,
            )
            .await
            .expect("upsert host");

        // Identical task_id ("task-shared") and event_seq (1..=6) across both hosts!
        let batch = vec![
            EventEnvelope {
                host_id: host_id.into(),
                event_seq: 1,
                project_id: Some("proj-1".into()),
                task_id: Some("task-shared".into()),
                session_id: None,
                ts_ms: 1_760_000_000_001,
                causality_cmd_id: None,
                event: DomainEvent::MessageCompleted {
                    full_text: needle.into(),
                    tps: 55.0,
                },
            },
            EventEnvelope {
                host_id: host_id.into(),
                event_seq: 2,
                project_id: None,
                task_id: None,
                session_id: None,
                ts_ms: 1_760_000_000_002,
                causality_cmd_id: None,
                event: DomainEvent::AuthorizedClientUpdated {
                    client_pubkey_hex: "dev-iphone".into(),
                    device_alias: "iPhone 16 Pro".into(),
                    client_form: ClientForm::MobilePwa,
                    revoked: false,
                },
            },
            EventEnvelope {
                host_id: host_id.into(),
                event_seq: 3,
                project_id: Some("proj-1".into()),
                task_id: Some("task-shared".into()),
                session_id: None,
                ts_ms: 1_760_000_000_003,
                causality_cmd_id: None,
                event: DomainEvent::ApprovalRequested {
                    approval_id: "appr-1".into(),
                    risk: RiskLevel::High,
                    tool_name: "bash".into(),
                    input_json: r#"{"cmd":"cargo test"}"#.into(),
                    supports_updated_input: true,
                    session_trust_prefix: Some("cargo test".into()),
                    hibernated: false,
                },
            },
            EventEnvelope {
                host_id: host_id.into(),
                event_seq: 4,
                project_id: Some("proj-1".into()),
                task_id: Some("task-shared".into()),
                session_id: None,
                ts_ms: 1_760_000_000_004,
                causality_cmd_id: None,
                event: DomainEvent::ApprovalResolved {
                    approval_id: "appr-1".into(),
                    decision: ApprovalResolution::AllowOnce,
                    decided_by: "dev-iphone".into(),
                    updated_input_json: None,
                },
            },
            EventEnvelope {
                host_id: host_id.into(),
                event_seq: 5,
                project_id: None,
                task_id: None,
                session_id: None,
                ts_ms: 1_760_000_000_005,
                causality_cmd_id: None,
                event: DomainEvent::QuotaUpdated {
                    harness: HarnessKind::Claude,
                    channel_id: "default".into(),
                    usage_pct: 42.5,
                    health: QuotaHealth::Healthy,
                    resets_at_ms: Some(1_760_005_000_000),
                },
            },
            EventEnvelope {
                host_id: host_id.into(),
                event_seq: 6,
                project_id: Some("proj-1".into()),
                task_id: Some("task-shared".into()),
                session_id: None,
                ts_ms: 1_760_000_000_006,
                causality_cmd_id: None,
                event: DomainEvent::AssetProduced {
                    blake3_hex: "deadbeef".into(),
                    mime: "image/png".into(),
                    width: 800,
                    height: 600,
                    role: RoleSlot::Designer,
                    state: AssetState::Pending,
                    rel_path: None,
                    byte_len: 0,
                    prompt: None,
                },
            },
        ];
        let cursor = replica
            .apply_replica_batch(host_id, batch)
            .await
            .expect("apply batch");
        assert_eq!(cursor, 6);
        assert_eq!(replica.get_sync_cursor(host_id).await.unwrap(), 6);
    }

    replica.flush_fts().await.expect("flush replica fts");
    assert_eq!(ClientReplicaStore::fts_lag_count(&replica).await.unwrap(), 0);

    // Verify authorized_device_count projected from AuthorizedClientUpdated
    let hosts = replica.list_hosts().await.expect("list hosts");
    assert_eq!(hosts.len(), 2);
    assert!(hosts.iter().all(|h| h.authorized_device_count == 1));

    // Revoke dev-iphone at seq 7, then replay stale seq 2 (revoked: false) -> MUST NOT resurrect!
    replica
        .apply_replica_batch(
            "host-mac",
            vec![EventEnvelope {
                host_id: "host-mac".into(),
                event_seq: 7,
                project_id: None,
                task_id: None,
                session_id: None,
                ts_ms: 1_760_000_000_007,
                causality_cmd_id: None,
                event: DomainEvent::AuthorizedClientUpdated {
                    client_pubkey_hex: "dev-iphone".into(),
                    device_alias: "iPhone 16 Pro".into(),
                    client_form: ClientForm::MobilePwa,
                    revoked: true,
                },
            }],
        )
        .await
        .expect("revoke event");
    assert!(
        replica
            .list_authorized_clients("host-mac")
            .await
            .unwrap()
            .is_empty()
    );

    // Replay stale seq 2 + empty batch -> cursor stays 7, revoked client stays revoked!
    let stale_cur = replica
        .apply_replica_batch(
            "host-mac",
            vec![EventEnvelope {
                host_id: "host-mac".into(),
                event_seq: 2,
                project_id: None,
                task_id: None,
                session_id: None,
                ts_ms: 1_760_000_000_002,
                causality_cmd_id: None,
                event: DomainEvent::AuthorizedClientUpdated {
                    client_pubkey_hex: "dev-iphone".into(),
                    device_alias: "iPhone 16 Pro".into(),
                    client_form: ClientForm::MobilePwa,
                    revoked: false,
                },
            }],
        )
        .await
        .expect("stale replay");
    assert_eq!(stale_cur, 7);
    assert!(
        replica
            .list_authorized_clients("host-mac")
            .await
            .unwrap()
            .is_empty(),
        "stale replay must NEVER resurrect revoked device"
    );
    assert_eq!(
        replica.apply_replica_batch("host-mac", vec![]).await.unwrap(),
        7
    );

    // Out-of-range u64 event_seq (> i64::MAX) rejected with InvalidArgument
    let overflow_err = replica
        .apply_replica_batch(
            "host-mac",
            vec![EventEnvelope {
                host_id: "host-mac".into(),
                event_seq: u64::MAX,
                project_id: None,
                task_id: None,
                session_id: None,
                ts_ms: 1_760_000_000_008,
                causality_cmd_id: None,
                event: DomainEvent::MessageDelta { text: "bad".into() },
            }],
        )
        .await
        .unwrap_err();
    assert!(matches!(overflow_err, DbError::InvalidArgument(_)));

    // Global search hits BOTH hosts with zero primary key collisions
    let hits = replica
        .search_events("守护进程就绪", None, None, 20)
        .await
        .expect("global search");
    assert_eq!(hits.len(), 2);
    let hit_hosts: HashSet<&str> = hits.iter().map(|h| h.host_id.as_str()).collect();
    assert!(hit_hosts.contains("host-mac"));
    assert!(hit_hosts.contains("host-win11"));

    // Per-host fetch_events_before stays strictly isolated
    let mac_page = replica
        .fetch_events_before("host-mac", "task-shared", 10, 10)
        .await
        .expect("mac before");
    assert_eq!(mac_page.len(), 4);
    assert!(mac_page.iter().all(|e| e.host_id == "host-mac"));

    // Remove host-win11 -> purges replica_events, FTS entries, projections & sync_cursors cleanly
    replica.remove_host("host-win11").await.expect("remove host");
    let post_hits = replica
        .search_events("守护进程就绪", None, None, 20)
        .await
        .expect("post-remove global search");
    assert_eq!(post_hits.len(), 1);
    assert_eq!(post_hits[0].host_id, "host-mac");
    assert!(
        replica
            .fetch_events_before("host-win11", "task-shared", 10, 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(replica.get_sync_cursor("host-win11").await.unwrap(), 0);

    // Re-pairing host-win11 from seq 1 must succeed without colliding with old rows
    replica
        .apply_replica_batch(
            "host-win11",
            vec![EventEnvelope {
                host_id: "host-win11".into(),
                event_seq: 1,
                project_id: Some("proj-2".into()),
                task_id: Some("task-repaired".into()),
                session_id: None,
                ts_ms: 1_760_000_100_001,
                causality_cmd_id: None,
                event: DomainEvent::MessageCompleted {
                    full_text: "重新配对后的首条消息验证".into(),
                    tps: 50.0,
                },
            }],
        )
        .await
        .expect("re-pair batch");
    replica.flush_fts().await.expect("flush after re-pair");
    let repaired_hits = replica
        .search_events("重新配对后", Some("host-win11"), None, 10)
        .await
        .expect("search re-paired");
    assert_eq!(repaired_hits.len(), 1);

    drop(replica);
    cleanup_db_files(&path);
}

#[tokio::test]
async fn test_03_crash_recovery_fts_catchup_corrupt_payload_and_version_guard() {
    let path = temp_db_path("crash-recovery");
    {
        let store = SqliteHostStore::open_file(&path, "host-crash").expect("open host");
        store
            .append_system_events(vec![NewHostEvent {
                project_id: None,
                task_id: Some("task-rec".into()),
                session_id: None,
                ts_ms: 100,
                causality_cmd_id: None,
                event: DomainEvent::MessageCompleted {
                    full_text: "断电重启水位线追平验证内容".into(),
                    tps: 40.0,
                },
            }])
            .await
            .expect("append");
        store.flush_fts().await.expect("flush");
    }

    // Simulate crash leaving a genuine rmp_serde-encoded unindexed row behind last_indexed_seq
    {
        let payload = rmp_serde::to_vec_named(&DomainEvent::MessageCompleted {
            full_text: "崩溃后遗留未索引日志条目".into(),
            tps: 42.0,
        })
        .expect("encode rmp");
        let conn = rusqlite::Connection::open(&path).expect("raw open");
        conn.execute(
            "INSERT INTO event_log(project_id, task_id, session_id, ts_ms, kind, causality_cmd_id, payload_rmp, searchable_text)
             VALUES (NULL, 'task-rec', NULL, 200, 'message_completed', NULL, ?1, '崩溃后遗留未索引日志条目')",
            rusqlite::params![payload],
        )
        .expect("inject unindexed row");
    }

    // Reopen -> FtsIndexerWorker MUST automatically catch up without calling flush_fts()
    let reopened = SqliteHostStore::open_file(&path, "host-crash").expect("reopen");
    let mut caught_up = false;
    for _ in 0..40 {
        if HostStore::fts_lag_count(&reopened).await.unwrap() == 0 {
            caught_up = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(caught_up, "FtsIndexerWorker must auto-catch-up after restart");
    let hits = reopened
        .search_events("未索引日志", None, 10)
        .await
        .expect("search recovered row");
    assert_eq!(hits.len(), 1);
    let replayed = reopened.replay_since(0, 10).await.expect("replay valid row");
    assert_eq!(replayed.len(), 2);
    drop(reopened);

    // Corrupt payload_rmp blob on disk MUST map to DbError::Corrupted -> ErrorCode::DbCorrupted
    {
        let conn = rusqlite::Connection::open(&path).expect("raw open");
        conn.execute(
            "UPDATE event_log SET payload_rmp = X'FF' WHERE event_seq = 2",
            [],
        )
        .expect("corrupt payload");
    }
    let reopened_corrupt = SqliteHostStore::open_file(&path, "host-crash").expect("reopen corrupt");
    let corrupt_err = reopened_corrupt.replay_since(0, 10).await.unwrap_err();
    assert!(matches!(corrupt_err, DbError::Corrupted(_)));
    assert_eq!(
        corrupt_err.to_app_error(None).code,
        ErrorCode::DbCorrupted
    );
    drop(reopened_corrupt);

    // Newer user_version (> 2) MUST fail cleanly with DbError::MigrationFailed
    {
        let conn = rusqlite::Connection::open(&path).expect("raw open");
        conn.pragma_update(None, "user_version", 99)
            .expect("bump user_version");
    }
    let err = match SqliteHostStore::open_file(&path, "host-crash") {
        Ok(_) => panic!("expected MigrationFailed error for user_version=99"),
        Err(e) => e,
    };
    assert_eq!(
        err,
        DbError::MigrationFailed {
            current: 99,
            supported: SUPPORTED_USER_VERSION
        }
    );
    assert_eq!(err.to_app_error(None).code, ErrorCode::DbMigrationFailed);

    cleanup_db_files(&path);
}
