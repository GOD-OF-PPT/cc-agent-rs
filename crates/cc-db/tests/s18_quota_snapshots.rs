use cc_db::{
    ClientReplicaStore, CommitOutcome, HostMutation, HostStore, NewHostEvent,
    SqliteClientReplicaStore, SqliteHostStore,
};
use cc_protocol::{DomainEvent, HarnessKind, QuotaHealth};
use uuid::Uuid;

#[tokio::test]
async fn host_and_replica_project_and_query_quota_snapshots_atomically() {
    let host_store = SqliteHostStore::open_in_memory("host-s18-mac").expect("open host store");
    let replica = SqliteClientReplicaStore::open_in_memory().expect("open replica store");

    // 1. System event path (`append_system_events`) upserts `quota_snapshots` and clamps NaN / >100%
    let batch1 = host_store
        .append_system_events(vec![
            NewHostEvent {
                project_id: None,
                task_id: None,
                session_id: None,
                ts_ms: 1_760_000_001_000,
                causality_cmd_id: None,
                event: DomainEvent::QuotaUpdated {
                    harness: HarnessKind::Codex,
                    channel_id: "default".to_owned(),
                    usage_pct: 72.5,
                    health: QuotaHealth::Healthy,
                    resets_at_ms: Some(1_760_003_600_000),
                },
            },
            NewHostEvent {
                project_id: None,
                task_id: None,
                session_id: None,
                ts_ms: 1_760_000_002_000,
                causality_cmd_id: None,
                event: DomainEvent::QuotaUpdated {
                    harness: HarnessKind::Codex,
                    channel_id: "default".to_owned(),
                    usage_pct: 145.0,
                    health: QuotaHealth::Exhausted,
                    resets_at_ms: Some(1_760_007_200_000),
                },
            },
            NewHostEvent {
                project_id: None,
                task_id: None,
                session_id: None,
                ts_ms: 1_760_000_003_000,
                causality_cmd_id: None,
                event: DomainEvent::QuotaUpdated {
                    harness: HarnessKind::Claude,
                    channel_id: "sub-b".to_owned(),
                    usage_pct: f32::NAN,
                    health: QuotaHealth::Healthy,
                    resets_at_ms: None,
                },
            },
        ])
        .await
        .expect("append quota events");

    assert_eq!(batch1.len(), 3);

    // 2. Idempotent `HostMutation::AppendEvent` path also upserts `quota_snapshots`
    let commit = host_store
        .commit_idempotent(
            Uuid::now_v7(),
            "client-pub-hex",
            HostMutation::AppendEvent {
                project_id: None,
                task_id: None,
                session_id: None,
                ts_ms: 1_760_000_004_000,
                event: DomainEvent::QuotaUpdated {
                    harness: HarnessKind::Droid,
                    channel_id: "default".to_owned(),
                    usage_pct: 84.0,
                    health: QuotaHealth::Warning,
                    resets_at_ms: Some(1_760_009_000_000),
                },
            },
        )
        .await
        .expect("commit quota event");

    let env4 = match commit {
        CommitOutcome::Applied { envelope } => *envelope,
        other => panic!("expected Applied, got {other:?}"),
    };

    let host_quotas = host_store
        .list_quota_snapshots()
        .await
        .expect("list_quota_snapshots");
    assert_eq!(host_quotas.len(), 3);

    // Sorted by harness ASC, channel_id ASC ("claude", "codex", "droid")
    assert_eq!(host_quotas[0].harness, HarnessKind::Claude);
    assert_eq!(host_quotas[0].channel_id, "sub-b");
    assert_eq!(host_quotas[0].usage_pct, 0.0);
    assert_eq!(host_quotas[0].health, QuotaHealth::Healthy);

    assert_eq!(host_quotas[1].harness, HarnessKind::Codex);
    assert_eq!(host_quotas[1].channel_id, "default");
    assert_eq!(host_quotas[1].usage_pct, 100.0);
    assert_eq!(host_quotas[1].health, QuotaHealth::Exhausted);
    assert_eq!(host_quotas[1].resets_at_ms, Some(1_760_007_200_000));
    assert_eq!(host_quotas[1].updated_at_ms, 1_760_000_002_000);

    assert_eq!(host_quotas[2].harness, HarnessKind::Droid);
    assert_eq!(host_quotas[2].usage_pct, 84.0);
    assert_eq!(host_quotas[2].health, QuotaHealth::Warning);

    // 3. Multi-host replica isolation & projection
    let mut all_events = batch1;
    all_events.push(env4);
    replica
        .apply_replica_batch("host-s18-mac", all_events)
        .await
        .expect("apply replica batch host-mac");
    let win_quotas = replica
        .list_quotas("host-s18-win")
        .await
        .expect("list win quotas");
    assert!(win_quotas.is_empty());

    let mac_quotas = replica
        .list_quotas("host-s18-mac")
        .await
        .expect("list mac quotas");
    assert_eq!(mac_quotas.len(), 3);
    assert_eq!(mac_quotas[1].harness, HarnessKind::Codex);
    assert_eq!(mac_quotas[1].usage_pct, 100.0);
    assert_eq!(mac_quotas[1].health, QuotaHealth::Exhausted);
    assert_eq!(mac_quotas[2].harness, HarnessKind::Droid);
    assert_eq!(mac_quotas[2].usage_pct, 84.0);
}
