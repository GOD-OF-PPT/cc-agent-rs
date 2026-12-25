//! S-31 vertical benchmark & concurrency test for L2 `SqliteClientReplicaStore`:
//! - Verifies 0 synchronous triggers on `replica_events` (`SR-04`).
//! - Seeds 100,000 cross-host events (`MacBook-Pro` + `Win11-Workstation`), flushes async
//!   `replica_events_fts` (`tokenize='trigram'`), and measures P95 query latency `< 10 ms`
//!   while concurrent writer batches execute with `SQLITE_BUSY == 0`.
//! - Verifies `< 3`-char fallback, FTS5 special punctuation escaping, match-centered snippet
//!   windowing, and post-limit `task_title` / `host_alias` enrichment (`S-31` §一 #1 & §六 `6.2`).

use cc_db::{
    CLIENT_REPLICA_SCHEMA_SQL, ClientReplicaStore, SqliteClientReplicaStore, build_matched_snippet,
};
use cc_protocol::{
    DisposalPolicy, DomainEvent, EffortLevel, EventEnvelope, ExecutorTriple, HarnessKind,
    HostSummary, PermissionLevel, TaskDetail, TaskStatus, WorkMode,
};
use std::time::Instant;
use uuid::Uuid;

fn temp_replica_path(label: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join("cc-agent-rs-s31-db-tests");
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir.join(format!("{label}-{}.db", Uuid::now_v7().simple()))
}

fn cleanup_db_files(path: &std::path::Path) {
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(format!("{}-wal", path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", path.display()));
}

fn make_task(host_id: &str, project_id: &str, task_id: &str, title: &str, ts_ms: i64) -> TaskDetail {
    TaskDetail {
        host_id: host_id.to_owned(),
        task_id: task_id.to_owned(),
        project_id: project_id.to_owned(),
        title: title.to_owned(),
        work_mode: WorkMode::Worktree,
        status: TaskStatus::Running,
        last_turn_seq: 1,
        permission_level: PermissionLevel::Supervised,
        default_triple: ExecutorTriple {
            harness: HarnessKind::Claude,
            model_id: "claude-opus-5-5".to_owned(),
            effort: EffortLevel::High,
        },
        channel_id: Some("default".to_owned()),
        disposal_policy: DisposalPolicy::CreatePr,
        branch_name: Some(format!("cc/{task_id}")),
        base_branch: Some("main".to_owned()),
        worktree_path: Some(format!("/tmp/wt/{task_id}")),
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
        created_at_ms: ts_ms,
        updated_at_ms: ts_ms,
    }
}

#[test]
fn s31_build_matched_snippet_centers_far_keyword_safely() {
    let prefix = "前置工程日志内容与上下文追踪编号 ".repeat(14); // > 200 chars
    let full = format!("{prefix}目标锚点 ProcessTreeGuard::kill_tree 已安全回收孙进程句柄。后续状态正常。");
    let snippet = build_matched_snippet(&full, "ProcessTreeGuard::kill_tree", 80);
    assert!(
        snippet.contains("ProcessTreeGuard::kill_tree"),
        "snippet must contain matched keyword: {snippet}"
    );
    assert!(snippet.starts_with('…'));
    assert!(snippet.chars().count() <= 82);
}

#[tokio::test]
async fn s31_replica_fts5_100k_under_10ms_and_zero_busy() {
    assert!(
        !CLIENT_REPLICA_SCHEMA_SQL
            .to_ascii_uppercase()
            .contains("CREATE TRIGGER"),
        "replica schema must never mount synchronous FTS5 triggers (SR-04)"
    );

    let path = temp_replica_path("s31-replica-100k");
    let store = SqliteClientReplicaStore::open_file(&path).expect("open file replica");
    let base_ts = 1_760_000_000_000_i64;

    // Seed two Hosts + tasks so enrichment populates host_alias & task_title
    store
        .upsert_host_summary(
            HostSummary {
                host_id: "host-mac".into(),
                alias: "MacBook-Pro".into(),
                os_kind: "macos".into(),
                online: true,
                rtt_ms: Some(1),
                route_tier: Some("tier0_ipc".into()),
                last_event_seq: 0,
                authorized_device_count: 2,
            },
            base_ts,
        )
        .await
        .expect("upsert mac host");
    store
        .upsert_host_summary(
            HostSummary {
                host_id: "host-win11".into(),
                alias: "Win11-Workstation".into(),
                os_kind: "windows".into(),
                online: true,
                rtt_ms: Some(14),
                route_tier: Some("tier2_p2p_quic".into()),
                last_event_seq: 0,
                authorized_device_count: 2,
            },
            base_ts,
        )
        .await
        .expect("upsert win11 host");

    store
        .apply_replica_batch(
            "host-mac",
            vec![EventEnvelope {
                host_id: "host-mac".into(),
                event_seq: 1,
                project_id: Some("proj-mac".into()),
                task_id: Some("task-mac-1".into()),
                session_id: None,
                ts_ms: base_ts + 1,
                causality_cmd_id: None,
                event: DomainEvent::TaskCreated {
                    task: make_task(
                        "host-mac",
                        "proj-mac",
                        "task-mac-1",
                        "Mac 零拷贝 FTS5 与热切回归",
                        base_ts + 1,
                    ),
                },
            }],
        )
        .await
        .expect("seed mac task");
    store
        .apply_replica_batch(
            "host-win11",
            vec![EventEnvelope {
                host_id: "host-win11".into(),
                event_seq: 1,
                project_id: Some("proj-win".into()),
                task_id: Some("task-win-1".into()),
                session_id: None,
                ts_ms: base_ts + 1,
                causality_cmd_id: None,
                event: DomainEvent::TaskCreated {
                    task: make_task(
                        "host-win11",
                        "proj-win",
                        "task-win-1",
                        "Win11 JobObject 孙进程回收守护",
                        base_ts + 1,
                    ),
                },
            }],
        )
        .await
        .expect("seed win task");

    // Seed 100,000 cross-host events (50,000 Mac + 50,000 Win11)
    let per_host_total = 50_000_u64;
    let chunk_size = 5_000_u64;
    for host_idx in 0..2 {
        let (host_id, project_id, task_id) = if host_idx == 0 {
            ("host-mac", "proj-mac", "task-mac-1")
        } else {
            ("host-win11", "proj-win", "task-win-1")
        };

        for chunk_start in (2..=per_host_total + 1).step_by(chunk_size as usize) {
            let chunk_end = (chunk_start + chunk_size - 1).min(per_host_total + 1);
            let mut batch = Vec::with_capacity((chunk_end - chunk_start + 1) as usize);
            for seq in chunk_start..=chunk_end {
                let text = if seq == 25_000 && host_idx == 0 {
                    format!(
                        "{}核心锚点：无损热切换契约与 replica_events_fts_bench_50000 校验完成 (foo:bar*)",
                        "常规编译流式输出与缓存日志片段 · ".repeat(10)
                    )
                } else if seq == 38_000 && host_idx == 1 {
                    format!(
                        "{}核心锚点：Win11 孙进程回收与句柄隔离 ProcessTreeGuard::kill_tree 验证通过",
                        "常规推理日志流与状态同步片段 · ".repeat(10)
                    )
                } else if seq >= per_host_total - 20 {
                    format!("最新增量缓存同步文件 src/native_shell_{seq}.rs 校验完毕")
                } else {
                    format!("worker event tick #{seq} on {host_id} status ok")
                };
                batch.push(EventEnvelope {
                    host_id: host_id.into(),
                    event_seq: seq,
                    project_id: Some(project_id.into()),
                    task_id: Some(task_id.into()),
                    session_id: Some("sess-bench".into()),
                    ts_ms: base_ts + (seq as i64) * 10 + host_idx,
                    causality_cmd_id: None,
                    event: DomainEvent::MessageCompleted {
                        full_text: text,
                        tps: 72.0,
                    },
                });
            }
            store
                .apply_replica_batch(host_id, batch)
                .await
                .expect("bulk replica batch");
        }
    }

    // Flush async FTS5 indexer to 0 lag (no synchronous triggers)
    let _indexed = store.flush_fts().await.expect("flush replica fts");
    let lag = store.fts_lag_count().await.expect("fts lag");
    assert_eq!(lag, 0, "async replica FTS5 indexer must reach 0 lag");
    assert_eq!(store.busy_count(), 0, "bulk ingestion must hit SQLITE_BUSY == 0");

    // Warm prepared statements once before measuring P95
    let warm_hits = store
        .search_events("无损热切换契约", None, None, 20)
        .await
        .expect("warmup query");
    assert_eq!(warm_hits.len(), 1);
    assert_eq!(warm_hits[0].host_alias.as_deref(), Some("MacBook-Pro"));
    assert_eq!(
        warm_hits[0].task_title.as_deref(),
        Some("Mac 零拷贝 FTS5 与热切回归")
    );
    assert!(
        warm_hits[0].snippet.contains("无损热切换契约"),
        "snippet must center around far match: {}",
        warm_hits[0].snippet
    );

    // Concurrent background writes while running 20 FTS5 trigram queries
    let writer_store = store.clone();
    let writer_handle = tokio::spawn(async move {
        for i in 1..=20_u64 {
            let seq = per_host_total + 1 + i;
            let _ = writer_store
                .apply_replica_batch(
                    "host-mac",
                    vec![EventEnvelope {
                        host_id: "host-mac".into(),
                        event_seq: seq,
                        project_id: Some("proj-mac".into()),
                        task_id: Some("task-mac-1".into()),
                        session_id: Some("sess-live".into()),
                        ts_ms: base_ts + 900_000 + i as i64,
                        causality_cmd_id: None,
                        event: DomainEvent::MessageDelta {
                            text: format!("concurrent write tick {i}"),
                        },
                    }],
                )
                .await;
        }
    });

    let queries = [
        "孙进程回收与句柄隔离",
        "无损热切换契约",
        "ProcessTreeGuard::kill_tree",
        "replica_events_fts_bench_50000",
    ];
    let mut latencies_ms = Vec::with_capacity(20);
    for _ in 0..5 {
        for q in queries {
            let t0 = Instant::now();
            let hits = store
                .search_events(q, None, None, 20)
                .await
                .expect("replica fts query");
            latencies_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
            assert!(!hits.is_empty(), "expected hits for '{q}'");
        }
    }
    writer_handle.await.expect("writer join");
    assert_eq!(
        store.busy_count(),
        0,
        "concurrent WAL writes + FTS5 queries must maintain SQLITE_BUSY == 0"
    );

    latencies_ms.sort_by(|a, b| a.total_cmp(b));
    let p95_idx = ((latencies_ms.len() as f64 * 0.95).ceil() as usize)
        .saturating_sub(1)
        .min(latencies_ms.len() - 1);
    let p95_ms = latencies_ms[p95_idx];
    assert!(
        p95_ms < 10.0,
        "100k replica_events_fts P95 {p95_ms:.2} ms exceeded 10.0 ms SR-04 budget (samples={latencies_ms:?})"
    );

    // Host-scoped filter & enrichment on Win11
    let win_hits = store
        .search_events("ProcessTreeGuard::kill_tree", Some("host-win11"), None, 10)
        .await
        .expect("win scoped fts");
    assert_eq!(win_hits.len(), 1);
    assert_eq!(win_hits[0].host_id, "host-win11");
    assert_eq!(win_hits[0].host_alias.as_deref(), Some("Win11-Workstation"));
    assert_eq!(
        win_hits[0].task_title.as_deref(),
        Some("Win11 JobObject 孙进程回收守护")
    );
    assert_eq!(
        store
            .search_events("ProcessTreeGuard::kill_tree", Some("host-mac"), None, 10)
            .await
            .expect("mac scoped empty")
            .len(),
        0
    );

    // < 3-char fallback & FTS5 punctuation safety
    let short_cjk = store
        .search_events("缓存", None, None, 10)
        .await
        .expect("short cjk");
    assert!(!short_cjk.is_empty());
    let short_ascii = store
        .search_events("rs", None, None, 10)
        .await
        .expect("short ascii");
    assert!(!short_ascii.is_empty());
    let special = store
        .search_events("foo:bar*", None, None, 10)
        .await
        .expect("special fts chars");
    assert_eq!(special.len(), 1);

    drop(store);
    cleanup_db_files(&path);
}
