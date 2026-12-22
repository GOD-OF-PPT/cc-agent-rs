use anyhow::{Result, anyhow, bail};
use rusqlite::{Connection, OpenFlags, params};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

struct WriteItem {
    host_id: &'static str,
    seq: i64,
    session_id: String,
    ts_ms: i64,
    content: String,
}

pub struct Sr04Report {
    pub seed_rows: usize,
    pub seed_ms: f64,
    pub db_size_mib: f64,
    pub concurrent_writes: usize,
    pub batch_commits: usize,
    pub batch_p50_ms: f64,
    pub batch_p99_ms: f64,
    pub per_event_write_ms: f64,
    pub raw_wal_batch_p50_ms: f64,
    pub raw_wal_batch_p99_ms: f64,
    pub concurrent_queries: usize,
    pub fts5_p50_ms: f64,
    pub fts5_p95_ms: f64,
    pub fts5_p99_ms: f64,
    pub short_like_p95_ms: f64,
    pub cursor_replay_p95_ms: f64,
    pub sqlite_busy_count: usize,
    pub cjk_hits_verified: bool,
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() as f64 * p).ceil() as usize)
        .saturating_sub(1)
        .min(sorted.len() - 1);
    sorted[idx]
}

fn open_writer(path: &std::path::Path) -> Result<Connection> {
    let conn = Connection::open(path)?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA busy_timeout = 5000;
         PRAGMA temp_store = MEMORY;
         PRAGMA cache_size = -32000;",
    )?;
    Ok(conn)
}

fn open_reader(path: &std::path::Path) -> Result<Connection> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.execute_batch(
        "PRAGMA busy_timeout = 5000;
         PRAGMA temp_store = MEMORY;
         PRAGMA cache_size = -16000;",
    )?;
    Ok(conn)
}

pub fn run() -> Result<Sr04Report> {
    let dir = tempfile::tempdir()?;
    let db_path = dir.path().join("cc_daemon_spike.db");

    // 1. Initialize schema + FTS5 trigram index
    let mut writer_conn = open_writer(&db_path)?;
    writer_conn.execute_batch(
        "CREATE TABLE events (
            rowid INTEGER PRIMARY KEY AUTOINCREMENT,
            host_id TEXT NOT NULL,
            seq INTEGER NOT NULL,
            session_id TEXT NOT NULL,
            ts_ms INTEGER NOT NULL,
            content TEXT NOT NULL,
            UNIQUE(host_id, seq)
        );
        CREATE INDEX idx_events_host_seq ON events(host_id, seq);
        CREATE VIRTUAL TABLE events_fts USING fts5(
            content,
            content='events',
            content_rowid='rowid',
            tokenize='trigram'
        );
        CREATE TRIGGER events_ai AFTER INSERT ON events BEGIN
            INSERT INTO events_fts(rowid, content) VALUES (new.rowid, new.content);
        END;",
    )?;

    // 2. Seed 100,000 mixed CJK / English / Rust code rows
    let seed_rows = 100_000usize;
    let t_seed = Instant::now();
    {
        let tx = writer_conn.transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO events(host_id, seq, session_id, ts_ms, content) VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for i in 1..=seed_rows {
                let content = match i {
                    10_001 | 50_001 | 95_001 => format!(
                        "任务 #{} 触发了孙进程回收机制并执行 killpg 清理全部孤儿进程",
                        i
                    ),
                    20_002 | 60_002 | 96_002 => format!(
                        "完成 AgentHarness 无损热切换 (Claude -> Codex)，保留 seq={} 游标",
                        i
                    ),
                    30_003 | 70_003 => format!(
                        "Windows JobObject configured with JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE for task_{}",
                        i
                    ),
                    40_004 | 80_004 => format!(
                        "Desktop IPC streaming via tauri::ipc::Channel zero-copy ring buffer seq={}",
                        i
                    ),
                    _ => match i % 5 {
                        0 => format!(
                            "fn dispatch_turn_{}(ctx: &TaskContext) -> Result<()> {{ tracing::info!(\"turn ok\"); Ok(()) }}",
                            i
                        ),
                        1 => format!(
                            "分析多工作区 Worktree 状态，文件 crates/cc-daemon/src/mod_{}.rs 通过 cargo check",
                            i % 200
                        ),
                        2 => format!(
                            "tool_result: cargo test --workspace passed ({} assertions, 0 warnings)",
                            i % 64 + 1
                        ),
                        3 => format!(
                            "diff hunk @@ -{},7 +{},9 @@ pub struct RelayFrame {{ pub seq: u64 }}",
                            i % 500,
                            i % 500
                        ),
                        _ => format!(
                            "双模客户端同步完成: host-mac-01 since_seq={} latency=0.4ms",
                            i
                        ),
                    },
                };
                let sess = format!("sess-{:02}", i % 10);
                stmt.execute(params![
                    "host-mac-01",
                    i as i64,
                    sess,
                    1_760_000_000_000i64 + i as i64,
                    content
                ])?;
            }
        }
        tx.commit()?;
    }
    let seed_ms = t_seed.elapsed().as_secs_f64() * 1000.0;

    // Checkpoint WAL once after initial bulk load to inspect baseline disk footprint
    writer_conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
    let db_bytes = std::fs::metadata(&db_path)?.len();
    let db_size_mib = db_bytes as f64 / (1024.0 * 1024.0);

    // 3. Dedicated Single-Writer Actor thread + 4 Read-Only connections under 10 writers + 8 readers concurrency
    let (tx_write, rx_write) = mpsc::sync_channel::<WriteItem>(4096);
    let busy_count = Arc::new(AtomicUsize::new(0));
    let busy_writer = busy_count.clone();

    let writer_handle = thread::spawn(move || -> Result<(Vec<f64>, usize)> {
        let mut batch_latencies = Vec::new();
        let mut total_written = 0usize;
        let mut batch = Vec::with_capacity(256);

        while let Ok(first) = rx_write.recv() {
            batch.clear();
            batch.push(first);
            while batch.len() < 256 {
                match rx_write.try_recv() {
                    Ok(item) => batch.push(item),
                    Err(_) => break,
                }
            }
            let t0 = Instant::now();
            let res: rusqlite::Result<()> = (|| {
                let tx = writer_conn.transaction_with_behavior(
                    rusqlite::TransactionBehavior::Immediate,
                )?;
                {
                    let mut stmt = tx.prepare_cached(
                        "INSERT INTO events(host_id, seq, session_id, ts_ms, content) VALUES (?1, ?2, ?3, ?4, ?5)",
                    )?;
                    for item in &batch {
                        stmt.execute(params![
                            item.host_id,
                            item.seq,
                            item.session_id,
                            item.ts_ms,
                            item.content
                        ])?;
                    }
                }
                tx.commit()?;
                Ok(())
            })();

            match res {
                Ok(()) => {
                    batch_latencies.push(t0.elapsed().as_secs_f64() * 1000.0);
                    total_written += batch.len();
                }
                Err(e) => {
                    if let rusqlite::Error::SqliteFailure(err, _) = e
                        && (err.code == rusqlite::ErrorCode::DatabaseBusy
                            || err.code == rusqlite::ErrorCode::DatabaseLocked)
                    {
                        busy_writer.fetch_add(1, Ordering::Relaxed);
                    }
                    return Err(anyhow!("writer actor error: {e}"));
                }
            }
        }
        Ok((batch_latencies, total_written))
    });

    // Spawn 10 concurrent session writer threads (500 events each = 5,000 live concurrent writes)
    let writes_per_session = 500usize;
    let session_count = 10usize;
    let next_seq = Arc::new(AtomicUsize::new(seed_rows + 1));
    let mut writer_threads = Vec::with_capacity(session_count);
    for s in 0..session_count {
        let tx = tx_write.clone();
        let seq_gen = next_seq.clone();
        writer_threads.push(thread::spawn(move || {
            for k in 0..writes_per_session {
                let seq = seq_gen.fetch_add(1, Ordering::Relaxed) as i64;
                let item = WriteItem {
                    host_id: "host-mac-01",
                    seq,
                    session_id: format!("live-sess-{s:02}"),
                    ts_ms: 1_760_000_500_000 + seq,
                    content: format!(
                        "并发会话 #{s} 第 {k} 条增量日志：验证 SQLite WAL 与无损热切换吞吐 seq={seq}"
                    ),
                };
                tx.send(item).expect("writer channel closed early");
                if k % 25 == 0 {
                    thread::sleep(Duration::from_micros(200));
                }
            }
        }));
    }
    drop(tx_write); // Actor exits once all 10 producers finish

    // Build 4 shared read-only connections wrapped in Mutex (connection pool of 4) for 8 concurrent readers
    let mut pool = Vec::with_capacity(4);
    for _ in 0..4 {
        pool.push(Arc::new(std::sync::Mutex::new(open_reader(&db_path)?)));
    }
    let pool = Arc::new(pool);

    let fts_queries = [
        "孙进程回收",
        "无损热切换",
        "JOB_OBJECT_LIMIT",
        "tauri::ipc::Channel",
    ];

    let mut reader_threads = Vec::with_capacity(8);
    for r in 0..8 {
        let pool = pool.clone();
        let busy_reader = busy_count.clone();
        reader_threads.push(thread::spawn(move || -> Result<(Vec<f64>, Vec<f64>, Vec<f64>, bool)> {
            let mut fts_lats = Vec::with_capacity(50);
            let mut like_lats = Vec::with_capacity(20);
            let mut cursor_lats = Vec::with_capacity(20);
            let mut all_hits_ok = true;

            for i in 0..50 {
                let conn_arc = &pool[(r + i) % 4];
                let conn = conn_arc.lock().unwrap();

                // 1. FTS5 trigram query
                let q = fts_queries[(r + i) % fts_queries.len()];
                let t0 = Instant::now();
                let res: rusqlite::Result<i64> = conn.query_row(
                    "SELECT COUNT(*) FROM events_fts WHERE events_fts MATCH ?1",
                    params![format!("\"{q}\"")],
                    |row| row.get(0),
                );
                match res {
                    Ok(cnt) => {
                        fts_lats.push(t0.elapsed().as_secs_f64() * 1000.0);
                        if cnt < 2 {
                            all_hits_ok = false;
                        }
                    }
                    Err(e) => {
                        if let rusqlite::Error::SqliteFailure(err, _) = e
                            && (err.code == rusqlite::ErrorCode::DatabaseBusy
                                || err.code == rusqlite::ErrorCode::DatabaseLocked)
                        {
                            busy_reader.fetch_add(1, Ordering::Relaxed);
                        }
                        return Err(anyhow!("reader FTS error: {e}"));
                    }
                }

                // 2. <3-char controlled LIKE fallback on recent 5,000-event window
                if i % 3 == 0 {
                    let t1 = Instant::now();
                    let _cnt: i64 = conn.query_row(
                        "SELECT COUNT(*) FROM (SELECT content FROM events WHERE host_id = 'host-mac-01' ORDER BY seq DESC LIMIT 5000) WHERE content LIKE '%热切%'",
                        [],
                        |row| row.get(0),
                    )?;
                    like_lats.push(t1.elapsed().as_secs_f64() * 1000.0);
                }

                // 3. (host_id, since_seq) cursor replay
                if i % 3 == 1 {
                    let t2 = Instant::now();
                    let mut stmt = conn.prepare_cached(
                        "SELECT seq, content FROM events WHERE host_id = ?1 AND seq > ?2 ORDER BY seq ASC LIMIT 200",
                    )?;
                    let rows = stmt.query_map(params!["host-mac-01", 99_500i64], |row| {
                        Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
                    })?;
                    let count = rows.count();
                    cursor_lats.push(t2.elapsed().as_secs_f64() * 1000.0);
                    if count == 0 {
                        all_hits_ok = false;
                    }
                }
            }
            Ok((fts_lats, like_lats, cursor_lats, all_hits_ok))
        }));
    }

    for wt in writer_threads {
        wt.join().map_err(|_| anyhow!("writer producer panicked"))?;
    }
    let (mut batch_lats, total_written) = writer_handle
        .join()
        .map_err(|_| anyhow!("writer actor panicked"))??;

    let mut all_fts_lats = Vec::new();
    let mut all_like_lats = Vec::new();
    let mut all_cursor_lats = Vec::new();
    let mut cjk_hits_verified = true;

    for rt in reader_threads {
        let (f, l, c, ok) = rt.join().map_err(|_| anyhow!("reader thread panicked"))??;
        all_fts_lats.extend(f);
        all_like_lats.extend(l);
        all_cursor_lats.extend(c);
        cjk_hits_verified &= ok;
    }

    batch_lats.sort_by(|a, b| a.total_cmp(b));
    all_fts_lats.sort_by(|a, b| a.total_cmp(b));
    all_like_lats.sort_by(|a, b| a.total_cmp(b));
    all_cursor_lats.sort_by(|a, b| a.total_cmp(b));

    let total_batch_ms: f64 = batch_lats.iter().sum();
    let per_event_write_ms = total_batch_ms / (total_written.max(1) as f64);
    let sqlite_busy_count = busy_count.load(Ordering::Relaxed);
    let fts5_p95_ms = percentile(&all_fts_lats, 0.95);

    // 4. Decoupled live event_log WAL micro-batch benchmark (200 commits x 10 events, NO sync FTS5 trigger)
    let mut raw_conn = open_writer(&db_path)?;
    raw_conn.execute_batch(
        "CREATE TABLE event_log_raw (
            seq INTEGER PRIMARY KEY AUTOINCREMENT,
            host_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            payload TEXT NOT NULL
        );",
    )?;
    let mut raw_batch_lats = Vec::with_capacity(200);
    for b in 0..200usize {
        let t0 = Instant::now();
        let tx = raw_conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO event_log_raw(host_id, session_id, payload) VALUES (?1, ?2, ?3)",
            )?;
            for k in 0..10usize {
                stmt.execute(params![
                    "host-mac-01",
                    format!("sess-{:02}", k),
                    format!("streaming delta chunk b={b} k={k} ok")
                ])?;
            }
        }
        tx.commit()?;
        raw_batch_lats.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    raw_batch_lats.sort_by(|a, b| a.total_cmp(b));
    let raw_wal_batch_p50_ms = percentile(&raw_batch_lats, 0.50);
    let raw_wal_batch_p99_ms = percentile(&raw_batch_lats, 0.99);

    if sqlite_busy_count != 0 {
        bail!("SR-04 Pass Gate FAILED: SQLITE_BUSY count = {sqlite_busy_count}");
    }
    if raw_wal_batch_p50_ms >= 1.0 {
        bail!("SR-04 Pass Gate FAILED: decoupled WAL batch P50 {raw_wal_batch_p50_ms:.3} ms >= 1.0 ms");
    }
    if fts5_p95_ms >= 10.0 {
        bail!("SR-04 Pass Gate FAILED: FTS5 P95 {fts5_p95_ms:.2} ms >= 10 ms");
    }
    if !cjk_hits_verified {
        bail!("SR-04 Pass Gate FAILED: CJK/trigram search hits missing");
    }

    Ok(Sr04Report {
        seed_rows,
        seed_ms,
        db_size_mib,
        concurrent_writes: total_written,
        batch_commits: batch_lats.len(),
        batch_p50_ms: percentile(&batch_lats, 0.50),
        batch_p99_ms: percentile(&batch_lats, 0.99),
        per_event_write_ms,
        raw_wal_batch_p50_ms,
        raw_wal_batch_p99_ms,
        concurrent_queries: all_fts_lats.len() + all_like_lats.len() + all_cursor_lats.len(),
        fts5_p50_ms: percentile(&all_fts_lats, 0.50),
        fts5_p95_ms,
        fts5_p99_ms: percentile(&all_fts_lats, 0.99),
        short_like_p95_ms: percentile(&all_like_lats, 0.95),
        cursor_replay_p95_ms: percentile(&all_cursor_lats, 0.95),
        sqlite_busy_count,
        cjk_hits_verified,
    })
}
