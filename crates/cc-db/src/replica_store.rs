use crate::error::{DbError, map_rusqlite_error};
use crate::fts::{build_matched_snippet, escape_fts5_phrase, escape_like_contains};
use crate::host_store::{
    MAX_BEFORE_LIMIT, SHORT_QUERY_SCAN_LIMIT, SUPPORTED_USER_VERSION, StoredCutoverSignOffRecord,
    StoredQuotaSnapshotRecord, client_form_str, disposal_policy_str, parse_client_form,
    parse_disposal_policy, parse_harness_kind, parse_permission_level, parse_quota_health,
    parse_risk_level, parse_task_status, parse_work_mode, permission_level_str, sanitize_usage_pct,
    task_status_str, work_mode_str,
};
use cc_protocol::{
    ApprovalResolution, AssetState, AuthorizedClientSummary, CronJobSummary, DiffCommentItem,
    DomainEvent, EffortLevel, EventEnvelope, ExecutorTriple, ExternalTakeoverInfo, HarnessKind,
    HostSummary, PendingApprovalSummary, PlanDagSnapshot, PlanDecisionStatus, PlanStepNode,
    ProjectSummary, QuotaHealth, RiskLevel, RoleSlot, SearchHit, SupervisorNoteEntry,
    SupervisorStatusSnapshot, TaskAssetSummary, TaskDetail, TaskTeamTopologySnapshot,
    TeamTemplateDto, builtin_team_templates,
};
use rusqlite::{Connection, OpenFlags, TransactionBehavior, params};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

pub const CLIENT_REPLICA_SCHEMA_SQL: &str =
    include_str!("../migrations/0001_client_replica_init.sql");
const REPLICA_CHANNEL_CAPACITY: usize = 2048;
/// Small background FTS chunk size so replica ingestion stays smooth (`S-03` §4.2).
const REPLICA_FTS_BATCH_SIZE: i64 = 256;
/// Larger chunk size used only during explicit deterministic `flush_fts()` calls.
const REPLICA_FTS_FLUSH_BATCH_SIZE: i64 = 4096;

/// L2 Desktop Client Multi-Host Replica Seam (`S-03` §3 & §4.1).
pub trait ClientReplicaStore: Send + Sync + 'static {
    fn apply_replica_batch(
        &self,
        host_id: &str,
        events: Vec<EventEnvelope>,
    ) -> impl Future<Output = Result<u64, DbError>> + Send;

    fn get_sync_cursor(&self, host_id: &str) -> impl Future<Output = Result<u64, DbError>> + Send;

    fn fetch_events_before(
        &self,
        host_id: &str,
        task_id: &str,
        before_seq: u64,
        limit: u32,
    ) -> impl Future<Output = Result<Vec<EventEnvelope>, DbError>> + Send;

    fn search_events(
        &self,
        query: &str,
        host_id: Option<&str>,
        task_id: Option<&str>,
        limit: u32,
    ) -> impl Future<Output = Result<Vec<SearchHit>, DbError>> + Send;

    fn fts_lag_count(&self) -> impl Future<Output = Result<u64, DbError>> + Send;

    fn upsert_host_summary(
        &self,
        summary: HostSummary,
        updated_at_ms: i64,
    ) -> impl Future<Output = Result<(), DbError>> + Send;

    fn list_hosts(&self) -> impl Future<Output = Result<Vec<HostSummary>, DbError>> + Send;

    fn upsert_authorized_clients(
        &self,
        host_id: &str,
        clients: Vec<AuthorizedClientSummary>,
    ) -> impl Future<Output = Result<(), DbError>> + Send;

    fn list_authorized_clients(
        &self,
        host_id: &str,
    ) -> impl Future<Output = Result<Vec<AuthorizedClientSummary>, DbError>> + Send;

    fn list_projects(
        &self,
        host_id: &str,
    ) -> impl Future<Output = Result<Vec<ProjectSummary>, DbError>> + Send;

    fn list_tasks(
        &self,
        host_id: &str,
        project_id: Option<&str>,
    ) -> impl Future<Output = Result<Vec<TaskDetail>, DbError>> + Send;

    fn get_task(
        &self,
        host_id: &str,
        task_id: &str,
    ) -> impl Future<Output = Result<Option<TaskDetail>, DbError>> + Send;

    fn list_diff_comments(
        &self,
        host_id: &str,
        task_id: &str,
    ) -> impl Future<Output = Result<Vec<DiffCommentItem>, DbError>> + Send;

    fn list_quotas(
        &self,
        host_id: &str,
    ) -> impl Future<Output = Result<Vec<StoredQuotaSnapshotRecord>, DbError>> + Send;

    fn list_team_templates(
        &self,
        host_id: &str,
    ) -> impl Future<Output = Result<Vec<TeamTemplateDto>, DbError>> + Send;

    fn list_task_assets(
        &self,
        host_id: &str,
        task_id: &str,
    ) -> impl Future<Output = Result<Vec<TaskAssetSummary>, DbError>> + Send;

    fn list_cron_jobs(
        &self,
        host_id: &str,
        project_id: Option<&str>,
    ) -> impl Future<Output = Result<Vec<CronJobSummary>, DbError>> + Send;

    fn list_pending_approvals(
        &self,
        host_id: &str,
    ) -> impl Future<Output = Result<Vec<PendingApprovalSummary>, DbError>> + Send;

    fn get_latest_cutover_signoff(
        &self,
        host_id: &str,
    ) -> impl Future<Output = Result<Option<StoredCutoverSignOffRecord>, DbError>> + Send;

    fn remove_host(&self, host_id: &str) -> impl Future<Output = Result<(), DbError>> + Send;
}

enum ReplicaCmd {
    ApplyBatch {
        host_id: String,
        events: Vec<EventEnvelope>,
        reply: oneshot::Sender<Result<u64, DbError>>,
    },
    UpsertHost {
        summary: HostSummary,
        updated_at_ms: i64,
        reply: oneshot::Sender<Result<(), DbError>>,
    },
    UpsertAuthorizedClients {
        host_id: String,
        clients: Vec<AuthorizedClientSummary>,
        reply: oneshot::Sender<Result<(), DbError>>,
    },
    RemoveHost {
        host_id: String,
        reply: oneshot::Sender<Result<(), DbError>>,
    },
    IndexFtsBatch {
        max_rows: i64,
        reply: Option<oneshot::Sender<Result<u64, DbError>>>,
    },
    FlushAllFts {
        reply: oneshot::Sender<Result<u64, DbError>>,
    },
}

enum ReplicaLocation {
    File(PathBuf),
    SharedMemoryUri(String),
}

struct ReplicaInner {
    tx: Mutex<Option<mpsc::Sender<ReplicaCmd>>>,
    readers: Vec<Mutex<Connection>>,
    reader_rr: AtomicUsize,
    /// Shared-cache in-memory SQLite (`mode=memory&cache=shared`) cannot use WAL mode and returns
    /// immediate `SQLITE_LOCKED` under concurrent reader+writer access; file-backed WAL leaves
    /// this `None` for 100% lock-free concurrent readers.
    shared_mem_lock: Option<Arc<std::sync::RwLock<()>>>,
    busy_count: Arc<AtomicUsize>,
    fts_notify: Arc<(Mutex<bool>, Condvar)>,
    shutdown: Arc<AtomicBool>,
    writer_handle: Mutex<Option<JoinHandle<()>>>,
    fts_handle: Mutex<Option<JoinHandle<()>>>,
}

struct ReplicaReaderGuard<'a> {
    conn: std::sync::MutexGuard<'a, Connection>,
    _shared_read: Option<std::sync::RwLockReadGuard<'a, ()>>,
}

impl std::ops::Deref for ReplicaReaderGuard<'_> {
    type Target = Connection;

    fn deref(&self) -> &Self::Target {
        &self.conn
    }
}

impl Drop for ReplicaInner {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        {
            let (lock, cvar) = &*self.fts_notify;
            let mut pending = lock.lock().unwrap_or_else(|e| e.into_inner());
            *pending = true;
            cvar.notify_all();
        }
        if let Ok(mut guard) = self.tx.lock() {
            guard.take();
        }
        if let Ok(mut h) = self.fts_handle.lock()
            && let Some(handle) = h.take()
        {
            let _ = handle.join();
        }
        if let Ok(mut h) = self.writer_handle.lock()
            && let Some(handle) = h.take()
        {
            let _ = handle.join();
        }
    }
}

/// Production Desktop Multi-Host SQLite WAL Projection Replica (`~/.cc-agent-rs/client-replica.db`).
#[derive(Clone)]
pub struct SqliteClientReplicaStore {
    inner: Arc<ReplicaInner>,
}

impl SqliteClientReplicaStore {
    pub fn open_file(path: impl AsRef<Path>) -> Result<Self, DbError> {
        Self::open_internal(ReplicaLocation::File(path.as_ref().to_path_buf()))
    }

    pub fn open_in_memory() -> Result<Self, DbError> {
        let uri = format!(
            "file:cc_replica_mem_{}?mode=memory&cache=shared",
            Uuid::now_v7().simple()
        );
        Self::open_internal(ReplicaLocation::SharedMemoryUri(uri))
    }

    fn open_internal(location: ReplicaLocation) -> Result<Self, DbError> {
        let mut writer_conn = open_replica_writer(&location)?;
        migrate_replica(&mut writer_conn)?;

        let mut readers = Vec::with_capacity(4);
        for _ in 0..4 {
            readers.push(Mutex::new(open_replica_reader(&location)?));
        }

        let (tx, rx) = mpsc::channel::<ReplicaCmd>(REPLICA_CHANNEL_CAPACITY);
        let shared_mem_lock = match location {
            ReplicaLocation::SharedMemoryUri(_) => Some(Arc::new(std::sync::RwLock::new(()))),
            ReplicaLocation::File(_) => None,
        };
        let busy_count = Arc::new(AtomicUsize::new(0));
        let fts_notify = Arc::new((Mutex::new(true), Condvar::new()));
        let shutdown = Arc::new(AtomicBool::new(false));

        let w_busy = Arc::clone(&busy_count);
        let w_notify = Arc::clone(&fts_notify);
        let w_shared_lock = shared_mem_lock.clone();
        let writer_handle = thread::Builder::new()
            .name("cc-db-replica-writer".into())
            .spawn(move || run_replica_writer(writer_conn, rx, w_busy, w_notify, w_shared_lock))
            .map_err(|e| DbError::WriteFailed(format!("spawn replica writer: {e}")))?;

        let f_tx = tx.clone();
        let f_notify = Arc::clone(&fts_notify);
        let f_shutdown = Arc::clone(&shutdown);
        let fts_handle = match thread::Builder::new()
            .name("cc-db-replica-fts".into())
            .spawn(move || run_replica_fts_worker(f_tx, f_notify, f_shutdown))
        {
            Ok(h) => h,
            Err(e) => {
                drop(tx);
                let _ = writer_handle.join();
                return Err(DbError::WriteFailed(format!("spawn replica fts: {e}")));
            }
        };

        Ok(Self {
            inner: Arc::new(ReplicaInner {
                tx: Mutex::new(Some(tx)),
                readers,
                reader_rr: AtomicUsize::new(0),
                shared_mem_lock,
                busy_count,
                fts_notify,
                shutdown,
                writer_handle: Mutex::new(Some(writer_handle)),
                fts_handle: Mutex::new(Some(fts_handle)),
            }),
        })
    }

    pub fn busy_count(&self) -> usize {
        self.inner.busy_count.load(Ordering::Relaxed)
    }

    pub async fn flush_fts(&self) -> Result<u64, DbError> {
        let (tx, rx) = oneshot::channel();
        self.send_cmd(ReplicaCmd::FlushAllFts { reply: tx }).await?;
        rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn send_cmd(&self, cmd: ReplicaCmd) -> Result<(), DbError> {
        let sender = {
            let guard = self.inner.tx.lock().map_err(|_| DbError::ActorClosed)?;
            guard.clone().ok_or(DbError::ActorClosed)?
        };
        sender.send(cmd).await.map_err(|_| DbError::ActorClosed)
    }
}

impl ReplicaInner {
    fn acquire_reader(&self) -> Result<ReplicaReaderGuard<'_>, DbError> {
        let shared_read = match &self.shared_mem_lock {
            Some(lock) => Some(
                lock.read()
                    .map_err(|_| DbError::WriteFailed("replica shared mem lock poisoned".into()))?,
            ),
            None => None,
        };
        let idx = self.reader_rr.fetch_add(1, Ordering::Relaxed) % self.readers.len();
        let conn = self.readers[idx]
            .lock()
            .map_err(|_| DbError::WriteFailed("replica reader lock poisoned".into()))?;
        Ok(ReplicaReaderGuard {
            conn,
            _shared_read: shared_read,
        })
    }
}

impl ClientReplicaStore for SqliteClientReplicaStore {
    async fn apply_replica_batch(
        &self,
        host_id: &str,
        events: Vec<EventEnvelope>,
    ) -> Result<u64, DbError> {
        let (tx, rx) = oneshot::channel();
        self.send_cmd(ReplicaCmd::ApplyBatch {
            host_id: host_id.to_owned(),
            events,
            reply: tx,
        })
        .await?;
        rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn get_sync_cursor(&self, host_id: &str) -> Result<u64, DbError> {
        let inner = Arc::clone(&self.inner);
        let host_id = host_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let res: rusqlite::Result<i64> = conn.query_row(
                "SELECT last_event_seq FROM sync_cursors WHERE host_id = ?1",
                params![host_id],
                |r| r.get(0),
            );
            match res {
                Ok(v) => u64::try_from(v)
                    .map_err(|_| DbError::Corrupted(format!("negative sync_cursor {v}"))),
                Err(rusqlite::Error::QueryReturnedNoRows) => Ok(0),
                Err(e) => Err(map_rusqlite_error(e)),
            }
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("get_sync_cursor join: {e}")))?
    }

    async fn fetch_events_before(
        &self,
        host_id: &str,
        task_id: &str,
        before_seq: u64,
        limit: u32,
    ) -> Result<Vec<EventEnvelope>, DbError> {
        if limit == 0 || limit > MAX_BEFORE_LIMIT {
            return Err(DbError::InvalidArgument(format!(
                "fetch_events_before limit must be in 1..={MAX_BEFORE_LIMIT}, got {limit}"
            )));
        }
        let inner = Arc::clone(&self.inner);
        let host_id = host_id.to_owned();
        let task_id = task_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT host_id, event_seq, project_id, task_id, session_id, ts_ms, causality_cmd_id, payload_rmp
                     FROM replica_events
                     WHERE host_id = ?1 AND task_id = ?2 AND event_seq < ?3
                     ORDER BY event_seq DESC
                     LIMIT ?4",
                )
                .map_err(map_rusqlite_error)?;
            let before_i64 = before_seq.min(i64::MAX as u64) as i64;
            let rows = stmt
                .query_map(
                    params![host_id, task_id, before_i64, limit as i64],
                    parse_replica_event_row,
                )
                .map_err(map_rusqlite_error)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(map_rusqlite_error)?);
            }
            Ok(out)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("replica fetch_events_before join: {e}")))?
    }

    async fn search_events(
        &self,
        query: &str,
        host_id: Option<&str>,
        task_id: Option<&str>,
        limit: u32,
    ) -> Result<Vec<SearchHit>, DbError> {
        let trimmed = query.trim().to_owned();
        if trimmed.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let inner = Arc::clone(&self.inner);
        let host_id = host_id.map(str::to_owned);
        let task_id = task_id.map(str::to_owned);
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut hits = Vec::new();
            if trimmed.chars().count() >= 3 {
                let phrase = escape_fts5_phrase(&trimmed);
                match (host_id, task_id) {
                    (Some(hid), Some(tid)) => {
                        let mut stmt = conn
                            .prepare_cached(
                                "SELECT e.host_id, e.event_seq, e.project_id, e.task_id, e.kind, e.ts_ms, e.searchable_text
                                 FROM replica_events_fts f
                                 JOIN replica_events e ON e.rowid = f.rowid
                                 WHERE replica_events_fts MATCH ?1 AND e.host_id = ?2 AND e.task_id = ?3
                                 ORDER BY f.rowid DESC
                                 LIMIT ?4",
                            )
                            .map_err(map_rusqlite_error)?;
                        let rows = stmt
                            .query_map(params![phrase, hid, tid, limit as i64], |row| {
                                parse_replica_search_hit(&trimmed, row)
                            })
                            .map_err(map_rusqlite_error)?;
                        for row in rows {
                            hits.push(row.map_err(map_rusqlite_error)?);
                        }
                    }
                    (Some(hid), None) => {
                        let mut stmt = conn
                            .prepare_cached(
                                "SELECT e.host_id, e.event_seq, e.project_id, e.task_id, e.kind, e.ts_ms, e.searchable_text
                                 FROM replica_events_fts f
                                 JOIN replica_events e ON e.rowid = f.rowid
                                 WHERE replica_events_fts MATCH ?1 AND e.host_id = ?2
                                 ORDER BY f.rowid DESC
                                 LIMIT ?3",
                            )
                            .map_err(map_rusqlite_error)?;
                        let rows = stmt
                            .query_map(params![phrase, hid, limit as i64], |row| {
                                parse_replica_search_hit(&trimmed, row)
                            })
                            .map_err(map_rusqlite_error)?;
                        for row in rows {
                            hits.push(row.map_err(map_rusqlite_error)?);
                        }
                    }
                    (None, Some(tid)) => {
                        let mut stmt = conn
                            .prepare_cached(
                                "SELECT e.host_id, e.event_seq, e.project_id, e.task_id, e.kind, e.ts_ms, e.searchable_text
                                 FROM replica_events_fts f
                                 JOIN replica_events e ON e.rowid = f.rowid
                                 WHERE replica_events_fts MATCH ?1 AND e.task_id = ?2
                                 ORDER BY f.rowid DESC
                                 LIMIT ?3",
                            )
                            .map_err(map_rusqlite_error)?;
                        let rows = stmt
                            .query_map(params![phrase, tid, limit as i64], |row| {
                                parse_replica_search_hit(&trimmed, row)
                            })
                            .map_err(map_rusqlite_error)?;
                        for row in rows {
                            hits.push(row.map_err(map_rusqlite_error)?);
                        }
                    }
                    (None, None) => {
                        let mut stmt = conn
                            .prepare_cached(
                                "SELECT e.host_id, e.event_seq, e.project_id, e.task_id, e.kind, e.ts_ms, e.searchable_text
                                 FROM replica_events_fts f
                                 JOIN replica_events e ON e.rowid = f.rowid
                                 WHERE replica_events_fts MATCH ?1
                                 ORDER BY f.rowid DESC
                                 LIMIT ?2",
                            )
                            .map_err(map_rusqlite_error)?;
                        let rows = stmt
                            .query_map(params![phrase, limit as i64], |row| {
                                parse_replica_search_hit(&trimmed, row)
                            })
                            .map_err(map_rusqlite_error)?;
                        for row in rows {
                            hits.push(row.map_err(map_rusqlite_error)?);
                        }
                    }
                }
            } else {
                let pattern = escape_like_contains(&trimmed);
                match (host_id, task_id) {
                    (Some(hid), Some(tid)) => {
                        let mut stmt = conn
                            .prepare_cached(
                                "SELECT host_id, event_seq, project_id, task_id, kind, ts_ms, searchable_text
                                 FROM (
                                   SELECT rowid, host_id, event_seq, project_id, task_id, kind, ts_ms, searchable_text
                                   FROM replica_events
                                   WHERE host_id = ?2 AND task_id = ?3
                                   ORDER BY event_seq DESC
                                   LIMIT ?4
                                 )
                                 WHERE searchable_text IS NOT NULL
                                   AND searchable_text LIKE ?1 ESCAPE '\\'
                                 ORDER BY event_seq DESC
                                 LIMIT ?5",
                            )
                            .map_err(map_rusqlite_error)?;
                        let rows = stmt
                            .query_map(
                                params![pattern, hid, tid, SHORT_QUERY_SCAN_LIMIT, limit as i64],
                                |row| parse_replica_search_hit(&trimmed, row),
                            )
                            .map_err(map_rusqlite_error)?;
                        for row in rows {
                            hits.push(row.map_err(map_rusqlite_error)?);
                        }
                    }
                    (Some(hid), None) => {
                        let mut stmt = conn
                            .prepare_cached(
                                "SELECT host_id, event_seq, project_id, task_id, kind, ts_ms, searchable_text
                                 FROM (
                                   SELECT rowid, host_id, event_seq, project_id, task_id, kind, ts_ms, searchable_text
                                   FROM replica_events
                                   WHERE host_id = ?2
                                   ORDER BY event_seq DESC
                                   LIMIT ?3
                                 )
                                 WHERE searchable_text IS NOT NULL
                                   AND searchable_text LIKE ?1 ESCAPE '\\'
                                 ORDER BY event_seq DESC
                                 LIMIT ?4",
                            )
                            .map_err(map_rusqlite_error)?;
                        let rows = stmt
                            .query_map(
                                params![pattern, hid, SHORT_QUERY_SCAN_LIMIT, limit as i64],
                                |row| parse_replica_search_hit(&trimmed, row),
                            )
                            .map_err(map_rusqlite_error)?;
                        for row in rows {
                            hits.push(row.map_err(map_rusqlite_error)?);
                        }
                    }
                    (None, Some(tid)) => {
                        let mut stmt = conn
                            .prepare_cached(
                                "SELECT host_id, event_seq, project_id, task_id, kind, ts_ms, searchable_text
                                 FROM (
                                   SELECT rowid, host_id, event_seq, project_id, task_id, kind, ts_ms, searchable_text
                                   FROM replica_events
                                   WHERE task_id = ?2
                                   ORDER BY rowid DESC
                                   LIMIT ?3
                                 )
                                 WHERE searchable_text IS NOT NULL
                                   AND searchable_text LIKE ?1 ESCAPE '\\'
                                 ORDER BY rowid DESC
                                 LIMIT ?4",
                            )
                            .map_err(map_rusqlite_error)?;
                        let rows = stmt
                            .query_map(
                                params![pattern, tid, SHORT_QUERY_SCAN_LIMIT, limit as i64],
                                |row| parse_replica_search_hit(&trimmed, row),
                            )
                            .map_err(map_rusqlite_error)?;
                        for row in rows {
                            hits.push(row.map_err(map_rusqlite_error)?);
                        }
                    }
                    (None, None) => {
                        let mut stmt = conn
                            .prepare_cached(
                                "SELECT host_id, event_seq, project_id, task_id, kind, ts_ms, searchable_text
                                 FROM (
                                   SELECT rowid, host_id, event_seq, project_id, task_id, kind, ts_ms, searchable_text
                                   FROM replica_events
                                   ORDER BY rowid DESC
                                   LIMIT ?2
                                 )
                                 WHERE searchable_text IS NOT NULL
                                   AND searchable_text LIKE ?1 ESCAPE '\\'
                                 ORDER BY rowid DESC
                                 LIMIT ?3",
                            )
                            .map_err(map_rusqlite_error)?;
                        let rows = stmt
                            .query_map(
                                params![pattern, SHORT_QUERY_SCAN_LIMIT, limit as i64],
                                |row| parse_replica_search_hit(&trimmed, row),
                            )
                            .map_err(map_rusqlite_error)?;
                        for row in rows {
                            hits.push(row.map_err(map_rusqlite_error)?);
                        }
                    }
                }
            }

            enrich_replica_search_hits(&conn, &mut hits)?;
            Ok(hits)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("replica search_events join: {e}")))?
        .inspect_err(|err| {
            if is_sqlite_busy_db_error(err) {
                self.inner.busy_count.fetch_add(1, Ordering::Relaxed);
            }
        })
    }

    async fn fts_lag_count(&self) -> Result<u64, DbError> {
        let inner = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let max_rowid: i64 = conn
                .query_row("SELECT COALESCE(MAX(rowid), 0) FROM replica_events", [], |r| {
                    r.get(0)
                })
                .map_err(map_rusqlite_error)?;
            let indexed: i64 = conn
                .query_row(
                    "SELECT last_indexed_rowid FROM replica_fts_index_state WHERE id = 1",
                    [],
                    |r| r.get(0),
                )
                .map_err(map_rusqlite_error)?;
            Ok(max_rowid.saturating_sub(indexed).max(0) as u64)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("replica fts_lag_count join: {e}")))?
    }

    async fn upsert_host_summary(
        &self,
        summary: HostSummary,
        updated_at_ms: i64,
    ) -> Result<(), DbError> {
        let _ = i64::try_from(summary.last_event_seq)
            .map_err(|_| DbError::InvalidArgument("last_event_seq exceeds i64::MAX".into()))?;
        let (tx, rx) = oneshot::channel();
        self.send_cmd(ReplicaCmd::UpsertHost {
            summary,
            updated_at_ms,
            reply: tx,
        })
        .await?;
        rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn list_hosts(&self) -> Result<Vec<HostSummary>, DbError> {
        let inner = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT host_id, alias, os_kind, online, rtt_ms, route_tier, last_event_seq, authorized_device_count
                     FROM replica_hosts
                     ORDER BY alias ASC",
                )
                .map_err(map_rusqlite_error)?;
            let rows = stmt
                .query_map([], |r| {
                    let rtt: Option<i64> = r.get(4)?;
                    let last_seq: i64 = r.get(6)?;
                    let dev_count: i64 = r.get(7)?;
                    Ok(HostSummary {
                        host_id: r.get(0)?,
                        alias: r.get(1)?,
                        os_kind: r.get(2)?,
                        online: r.get::<_, i64>(3)? != 0,
                        rtt_ms: rtt.and_then(|v| u32::try_from(v).ok()),
                        route_tier: r.get(5)?,
                        last_event_seq: last_seq.max(0) as u64,
                        authorized_device_count: u32::try_from(dev_count).unwrap_or(0),
                    })
                })
                .map_err(map_rusqlite_error)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(map_rusqlite_error)?);
            }
            Ok(out)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("list_hosts join: {e}")))?
    }

    async fn upsert_authorized_clients(
        &self,
        host_id: &str,
        clients: Vec<AuthorizedClientSummary>,
    ) -> Result<(), DbError> {
        let (tx, rx) = oneshot::channel();
        self.send_cmd(ReplicaCmd::UpsertAuthorizedClients {
            host_id: host_id.to_owned(),
            clients,
            reply: tx,
        })
        .await?;
        rx.await.map_err(|_| DbError::ActorClosed)?
    }

    async fn list_authorized_clients(
        &self,
        host_id: &str,
    ) -> Result<Vec<AuthorizedClientSummary>, DbError> {
        let inner = Arc::clone(&self.inner);
        let host_id = host_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT client_pubkey_hex, x25519_pubkey_hex, device_alias, client_form, paired_at_ms, revoked_at_ms, is_current_device
                     FROM replica_authorized_clients
                     WHERE host_id = ?1 AND revoked_at_ms IS NULL
                     ORDER BY paired_at_ms ASC",
                )
                .map_err(map_rusqlite_error)?;
            let rows = stmt
                .query_map(params![host_id], |r| {
                    let form_str: String = r.get(3)?;
                    Ok(AuthorizedClientSummary {
                        client_pubkey_hex: r.get(0)?,
                        x25519_pubkey_hex: r.get(1)?,
                        device_alias: r.get(2)?,
                        client_form: parse_client_form(&form_str),
                        paired_at_ms: r.get(4)?,
                        revoked_at_ms: r.get(5)?,
                        is_current_device: r.get::<_, i64>(6)? != 0,
                    })
                })
                .map_err(map_rusqlite_error)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(map_rusqlite_error)?);
            }
            Ok(out)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("replica list_authorized_clients join: {e}")))?
    }

    async fn list_projects(&self, host_id: &str) -> Result<Vec<ProjectSummary>, DbError> {
        let inner = Arc::clone(&self.inner);
        let host_id = host_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT project_id, name, repo_path, default_branch, updated_at_ms
                     FROM replica_projects
                     WHERE host_id = ?1
                     ORDER BY updated_at_ms ASC, project_id ASC",
                )
                .map_err(map_rusqlite_error)?;
            let mut base_rows: Vec<(String, String, String, String, i64)> = Vec::new();
            let iter = stmt
                .query_map(params![host_id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })
                .map_err(map_rusqlite_error)?;
            for item in iter {
                base_rows.push(item.map_err(map_rusqlite_error)?);
            }

            let mut detail_stmt = conn
                .prepare_cached(
                    "SELECT payload_rmp
                     FROM replica_events
                     WHERE host_id = ?1 AND project_id = ?2
                       AND kind IN ('project_registered', 'project_updated')
                     ORDER BY event_seq DESC
                     LIMIT 1",
                )
                .map_err(map_rusqlite_error)?;

            let mut out = Vec::with_capacity(base_rows.len());
            for (project_id, name, repo_path, default_branch, updated_at_ms) in base_rows {
                let enriched = match detail_stmt
                    .query_row(params![host_id, project_id], |r| r.get::<_, Vec<u8>>(0))
                {
                    Ok(blob) => match rmp_serde::from_slice::<DomainEvent>(&blob) {
                        Ok(
                            DomainEvent::ProjectRegistered { project }
                            | DomainEvent::ProjectUpdated { project },
                        ) => Some(project),
                        _ => None,
                    },
                    Err(rusqlite::Error::QueryReturnedNoRows) => None,
                    Err(e) => return Err(map_rusqlite_error(e)),
                };
                out.push(enriched.unwrap_or(ProjectSummary {
                    project_id,
                    name,
                    repo_path,
                    github_repo: None,
                    default_branch,
                    safe_commands: Vec::new(),
                    deploy_command: None,
                    max_concurrent: 3,
                    fallback_chain: Vec::new(),
                    created_at_ms: updated_at_ms,
                }));
            }
            Ok(out)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("replica list_projects join: {e}")))?
    }

    async fn list_tasks(
        &self,
        host_id: &str,
        project_id: Option<&str>,
    ) -> Result<Vec<TaskDetail>, DbError> {
        let inner = Arc::clone(&self.inner);
        let host_id = host_id.to_owned();
        let project_filter = project_id.map(str::to_owned);
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut base_rows: Vec<TaskDetail> = Vec::new();
            if let Some(pid) = project_filter {
                let mut stmt = conn
                    .prepare_cached(
                        "SELECT task_id, project_id, title, work_mode, status, last_turn_seq, permission_level, default_triple_json, disposal_policy, updated_at_ms
                         FROM replica_tasks
                         WHERE host_id = ?1 AND project_id = ?2
                         ORDER BY updated_at_ms DESC, task_id DESC",
                    )
                    .map_err(map_rusqlite_error)?;
                let iter = stmt
                    .query_map(params![host_id, pid], |r| parse_replica_task_row(&host_id, r))
                    .map_err(map_rusqlite_error)?;
                for row in iter {
                    base_rows.push(row.map_err(map_rusqlite_error)?);
                }
            } else {
                let mut stmt = conn
                    .prepare_cached(
                        "SELECT task_id, project_id, title, work_mode, status, last_turn_seq, permission_level, default_triple_json, disposal_policy, updated_at_ms
                         FROM replica_tasks
                         WHERE host_id = ?1
                         ORDER BY updated_at_ms DESC, task_id DESC",
                    )
                    .map_err(map_rusqlite_error)?;
                let iter = stmt
                    .query_map(params![host_id], |r| parse_replica_task_row(&host_id, r))
                    .map_err(map_rusqlite_error)?;
                for row in iter {
                    base_rows.push(row.map_err(map_rusqlite_error)?);
                }
            }

            enrich_replica_tasks_from_events(&conn, &host_id, &mut base_rows)?;
            base_rows.sort_by(|a, b| {
                b.created_at_ms
                    .cmp(&a.created_at_ms)
                    .then_with(|| b.task_id.cmp(&a.task_id))
            });
            Ok(base_rows)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("replica list_tasks join: {e}")))?
    }

    async fn get_task(
        &self,
        host_id: &str,
        task_id: &str,
    ) -> Result<Option<TaskDetail>, DbError> {
        let inner = Arc::clone(&self.inner);
        let host_id = host_id.to_owned();
        let task_id = task_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT task_id, project_id, title, work_mode, status, last_turn_seq, permission_level, default_triple_json, disposal_policy, updated_at_ms
                     FROM replica_tasks
                     WHERE host_id = ?1 AND task_id = ?2",
                )
                .map_err(map_rusqlite_error)?;
            let found = match stmt.query_row(params![host_id, task_id], |r| {
                parse_replica_task_row(&host_id, r)
            }) {
                Ok(t) => Some(t),
                Err(rusqlite::Error::QueryReturnedNoRows) => None,
                Err(e) => return Err(map_rusqlite_error(e)),
            };
            if let Some(mut task) = found {
                let mut vec = vec![task];
                enrich_replica_tasks_from_events(&conn, &host_id, &mut vec)?;
                task = vec.remove(0);
                Ok(Some(task))
            } else {
                Ok(None)
            }
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("replica get_task join: {e}")))?
    }

    async fn list_diff_comments(
        &self,
        host_id: &str,
        task_id: &str,
    ) -> Result<Vec<DiffCommentItem>, DbError> {
        let inner = Arc::clone(&self.inner);
        let hid = host_id.to_owned();
        let tid = task_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT payload_rmp
                     FROM replica_events
                     WHERE host_id = ?1 AND task_id = ?2 AND kind = 'diff_comments_updated'
                     ORDER BY event_seq DESC
                     LIMIT 1",
                )
                .map_err(map_rusqlite_error)?;
            match stmt.query_row(params![hid, tid], |r| r.get::<_, Vec<u8>>(0)) {
                Ok(blob) => match rmp_serde::from_slice::<DomainEvent>(&blob) {
                    Ok(DomainEvent::DiffCommentsUpdated { comments }) => Ok(comments),
                    _ => Ok(Vec::new()),
                },
                Err(rusqlite::Error::QueryReturnedNoRows) => Ok(Vec::new()),
                Err(e) => Err(map_rusqlite_error(e)),
            }
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("replica list_diff_comments join: {e}")))?
    }

    async fn list_quotas(&self, host_id: &str) -> Result<Vec<StoredQuotaSnapshotRecord>, DbError> {
        let inner = Arc::clone(&self.inner);
        let hid = host_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT harness, channel_id, usage_pct, health, resets_at_ms, updated_at_ms
                     FROM replica_quotas
                     WHERE host_id = ?1
                     ORDER BY harness ASC, channel_id ASC",
                )
                .map_err(map_rusqlite_error)?;
            let rows = stmt
                .query_map(params![hid], |row| {
                    let harness_s: String = row.get(0)?;
                    let usage_f64: f64 = row.get(2)?;
                    let health_s: String = row.get(3)?;
                    Ok(StoredQuotaSnapshotRecord {
                        harness: parse_harness_kind(&harness_s),
                        channel_id: row.get(1)?,
                        usage_pct: sanitize_usage_pct(usage_f64 as f32),
                        health: parse_quota_health(&health_s),
                        resets_at_ms: row.get(4)?,
                        raw_meta_json: "{}".to_owned(),
                        updated_at_ms: row.get(5)?,
                    })
                })
                .map_err(map_rusqlite_error)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(map_rusqlite_error)?);
            }
            Ok(out)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("replica list_quotas join: {e}")))?
    }

    async fn list_team_templates(&self, host_id: &str) -> Result<Vec<TeamTemplateDto>, DbError> {
        let inner = Arc::clone(&self.inner);
        let hid = host_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT payload_rmp
                     FROM replica_events
                     WHERE host_id = ?1 AND kind = 'team_templates_updated'
                     ORDER BY event_seq DESC
                     LIMIT 1",
                )
                .map_err(map_rusqlite_error)?;
            match stmt.query_row(params![hid], |r| r.get::<_, Vec<u8>>(0)) {
                Ok(blob) => match rmp_serde::from_slice::<DomainEvent>(&blob) {
                    Ok(DomainEvent::TeamTemplatesUpdated { templates })
                        if !templates.is_empty() =>
                    {
                        Ok(templates)
                    }
                    _ => Ok(builtin_team_templates()),
                },
                Err(rusqlite::Error::QueryReturnedNoRows) => Ok(builtin_team_templates()),
                Err(e) => Err(map_rusqlite_error(e)),
            }
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("replica list_team_templates join: {e}")))?
    }

    async fn list_task_assets(
        &self,
        host_id: &str,
        task_id: &str,
    ) -> Result<Vec<TaskAssetSummary>, DbError> {
        let inner = Arc::clone(&self.inner);
        let hid = host_id.to_owned();
        let tid = task_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;

            // Fold `replica_events` for `asset_produced` to enrich `rel_path`, `byte_len`, `role`, `prompt`
            // without any SQLite schema migration (`S-27` §五).
            #[derive(Clone)]
            struct EventAssetMeta {
                role: RoleSlot,
                rel_path: Option<String>,
                byte_len: u64,
                prompt: Option<String>,
            }
            let mut meta_map: std::collections::HashMap<String, EventAssetMeta> =
                std::collections::HashMap::new();
            {
                let mut ev_stmt = conn
                    .prepare_cached(
                        "SELECT payload_rmp
                         FROM replica_events
                         WHERE host_id = ?1 AND task_id = ?2 AND kind = 'asset_produced'
                         ORDER BY event_seq ASC",
                    )
                    .map_err(map_rusqlite_error)?;
                let ev_rows = ev_stmt
                    .query_map(params![hid, tid], |r| r.get::<_, Vec<u8>>(0))
                    .map_err(map_rusqlite_error)?;
                for row in ev_rows {
                    let blob = row.map_err(map_rusqlite_error)?;
                    if let Ok(DomainEvent::AssetProduced {
                        blake3_hex,
                        role,
                        rel_path,
                        byte_len,
                        prompt,
                        ..
                    }) = rmp_serde::from_slice::<DomainEvent>(&blob)
                    {
                        let entry = meta_map.entry(blake3_hex).or_insert_with(|| EventAssetMeta {
                            role: role.clone(),
                            rel_path: None,
                            byte_len: 0,
                            prompt: None,
                        });
                        entry.role = role;
                        if let Some(rp) = rel_path
                            && !rp.trim().is_empty()
                        {
                            entry.rel_path = Some(rp);
                        }
                        if byte_len > 0 {
                            entry.byte_len = byte_len;
                        }
                        if let Some(p) = prompt
                            && !p.trim().is_empty()
                        {
                            entry.prompt = Some(p);
                        }
                    }
                }
            }

            let mut stmt = conn
                .prepare_cached(
                    "SELECT blake3_hex, mime, width, height, state, created_at_ms
                     FROM replica_assets
                     WHERE host_id = ?1 AND task_id = ?2
                     ORDER BY created_at_ms DESC, blake3_hex ASC",
                )
                .map_err(map_rusqlite_error)?;
            let rows = stmt
                .query_map(params![hid, tid], |r| {
                    let blake3_hex: String = r.get(0)?;
                    let mime: String = r.get(1)?;
                    let width: Option<i64> = r.get(2)?;
                    let height: Option<i64> = r.get(3)?;
                    let state_str: String = r.get(4)?;
                    let created_at_ms: i64 = r.get(5)?;
                    Ok((blake3_hex, mime, width, height, state_str, created_at_ms))
                })
                .map_err(map_rusqlite_error)?;

            let mut out = Vec::new();
            for row in rows {
                let (blake3_hex, mime, width_opt, height_opt, state_str, created_at_ms) =
                    row.map_err(map_rusqlite_error)?;
                let state = match state_str.as_str() {
                    "pending" => AssetState::Pending,
                    "adopted" => AssetState::Adopted,
                    "rejected" => AssetState::Rejected,
                    _ => AssetState::Ready,
                };
                let default_ext = match mime.to_ascii_lowercase().as_str() {
                    "image/jpeg" => "jpg",
                    "image/webp" => "webp",
                    _ => "png",
                };
                let meta = meta_map.get(&blake3_hex);
                let rel_path = meta
                    .and_then(|m| m.rel_path.clone())
                    .unwrap_or_else(|| format!(".agents/task/assets/{blake3_hex}.{default_ext}"));
                let role = meta
                    .map(|m| m.role.clone())
                    .unwrap_or(RoleSlot::Designer);
                let is_local_ref = matches!(&role, RoleSlot::Custom(s) if s == "local_reference");
                let kind = if state == AssetState::Ready && rel_path.contains("/input-") && !is_local_ref
                {
                    "user_input_image".to_owned()
                } else {
                    "design_mockup".to_owned()
                };
                out.push(TaskAssetSummary {
                    task_id: tid.clone(),
                    blake3_hex,
                    kind,
                    mime,
                    rel_path,
                    byte_len: meta.map(|m| m.byte_len).unwrap_or(0),
                    width: width_opt.unwrap_or(0).max(0) as u32,
                    height: height_opt.unwrap_or(0).max(0) as u32,
                    role,
                    state,
                    prompt: meta.and_then(|m| m.prompt.clone()),
                    created_at_ms,
                });
            }
            Ok(out)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("replica list_task_assets join: {e}")))?
    }

    async fn list_cron_jobs(
        &self,
        host_id: &str,
        project_id: Option<&str>,
    ) -> Result<Vec<CronJobSummary>, DbError> {
        let inner = Arc::clone(&self.inner);
        let hid = host_id.to_owned();
        let pid_filter = project_id.map(str::to_owned);
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT event_seq, payload_rmp
                     FROM replica_events
                     WHERE host_id = ?1 AND kind = 'cron_jobs_updated'
                     ORDER BY event_seq DESC
                     LIMIT 1",
                )
                .map_err(map_rusqlite_error)?;
            let (base_seq, mut jobs) = match stmt.query_row(params![&hid], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?))
            }) {
                Ok((seq, blob)) => match rmp_serde::from_slice::<DomainEvent>(&blob) {
                    Ok(DomainEvent::CronJobsUpdated { jobs }) => (seq, jobs),
                    _ => (seq, Vec::new()),
                },
                Err(rusqlite::Error::QueryReturnedNoRows) => (0i64, Vec::new()),
                Err(e) => return Err(map_rusqlite_error(e)),
            };

            if !jobs.is_empty() {
                let mut fired_stmt = conn
                    .prepare_cached(
                        "SELECT payload_rmp
                         FROM replica_events
                         WHERE host_id = ?1 AND kind = 'cron_job_fired' AND event_seq > ?2
                         ORDER BY event_seq ASC",
                    )
                    .map_err(map_rusqlite_error)?;
                let fired_rows = fired_stmt
                    .query_map(params![&hid, base_seq], |r| r.get::<_, Vec<u8>>(0))
                    .map_err(map_rusqlite_error)?;
                for row in fired_rows {
                    let blob = row.map_err(map_rusqlite_error)?;
                    if let Ok(DomainEvent::CronJobFired { cron_id, run }) =
                        rmp_serde::from_slice::<DomainEvent>(&blob)
                        && let Some(job) = jobs.iter_mut().find(|j| j.cron_id == cron_id)
                        && !job.payload.recent_runs.iter().any(|r| r.run_id == run.run_id)
                    {
                        job.run_count = job.run_count.saturating_add(1);
                        job.last_fired_at_ms = Some(run.fired_at_ms);
                        job.payload.recent_runs.insert(0, run);
                        job.payload.recent_runs.truncate(20);
                        if job.max_runs.is_some_and(|max| job.run_count >= max) {
                            job.enabled = false;
                            job.next_fire_at_ms = None;
                        }
                    }
                }
            }

            if let Some(pid) = pid_filter.as_deref() {
                jobs.retain(|j| j.project_id == pid);
            }
            Ok(jobs)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("replica list_cron_jobs join: {e}")))?
    }

    async fn list_pending_approvals(
        &self,
        host_id: &str,
    ) -> Result<Vec<PendingApprovalSummary>, DbError> {
        let inner = Arc::clone(&self.inner);
        let hid = host_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT approval_id, task_id, risk_level, tool_name, input_json, created_at_ms
                     FROM replica_approvals
                     WHERE host_id = ?1 AND status = 'pending'
                     ORDER BY created_at_ms ASC, approval_id ASC",
                )
                .map_err(map_rusqlite_error)?;
            let mut ev_stmt = conn
                .prepare_cached(
                    "SELECT session_id, payload_rmp
                     FROM replica_events
                     WHERE host_id = ?1 AND task_id = ?2
                       AND kind IN ('approval_requested', 'approval_hibernated')
                     ORDER BY event_seq ASC",
                )
                .map_err(map_rusqlite_error)?;

            let mut out = Vec::new();
            let rows = stmt
                .query_map(params![&hid], |r| {
                    let risk_s: String = r.get(2)?;
                    Ok(PendingApprovalSummary {
                        approval_id: r.get(0)?,
                        task_id: r.get(1)?,
                        session_id: String::new(),
                        risk: parse_risk_level(&risk_s),
                        tool_name: r.get(3)?,
                        input_json: r.get(4)?,
                        supports_updated_input: false,
                        session_trust_prefix: None,
                        hibernated: false,
                        created_at_ms: r.get(5)?,
                    })
                })
                .map_err(map_rusqlite_error)?;
            for row in rows {
                let mut item = row.map_err(map_rusqlite_error)?;
                let ev_rows = ev_stmt
                    .query_map(params![&hid, &item.task_id], |r| {
                        Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Vec<u8>>(1)?))
                    })
                    .map_err(map_rusqlite_error)?;
                for ev_row in ev_rows {
                    let (sess_opt, blob) = ev_row.map_err(map_rusqlite_error)?;
                    match rmp_serde::from_slice::<DomainEvent>(&blob) {
                        Ok(DomainEvent::ApprovalRequested {
                            approval_id,
                            supports_updated_input,
                            session_trust_prefix,
                            hibernated,
                            ..
                        }) if approval_id == item.approval_id => {
                            if let Some(sess) = sess_opt {
                                item.session_id = sess;
                            }
                            item.supports_updated_input = supports_updated_input;
                            item.session_trust_prefix = session_trust_prefix;
                            item.hibernated = hibernated;
                        }
                        Ok(DomainEvent::ApprovalHibernated { approval_id })
                            if approval_id == item.approval_id =>
                        {
                            item.hibernated = true;
                        }
                        _ => {}
                    }
                }
                out.push(item);
            }
            Ok(out)
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("replica list_pending_approvals join: {e}")))?
    }

    async fn get_latest_cutover_signoff(
        &self,
        host_id: &str,
    ) -> Result<Option<StoredCutoverSignOffRecord>, DbError> {
        let inner = Arc::clone(&self.inner);
        let hid = host_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let conn = inner.acquire_reader()?;
            let mut stmt = conn
                .prepare_cached(
                    "SELECT payload_rmp
                     FROM replica_events
                     WHERE host_id = ?1 AND kind = 'cutover_sign_off_updated'
                     ORDER BY event_seq DESC
                     LIMIT 1",
                )
                .map_err(map_rusqlite_error)?;
            match stmt.query_row(params![&hid], |r| r.get::<_, Vec<u8>>(0)) {
                Ok(blob) => {
                    if let Ok(DomainEvent::CutoverSignOffUpdated {
                        signed_off_at_ms,
                        checklist_digest_blake3,
                        note,
                    }) = rmp_serde::from_slice::<DomainEvent>(&blob)
                    {
                        Ok(Some(StoredCutoverSignOffRecord {
                            signed_off_at_ms,
                            checklist_digest_blake3,
                            note,
                            signed_by_client_pubkey: None,
                        }))
                    } else {
                        Ok(None)
                    }
                }
                Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
                Err(e) => Err(map_rusqlite_error(e)),
            }
        })
        .await
        .map_err(|e| DbError::WriteFailed(format!("replica get_latest_cutover_signoff join: {e}")))?
    }

    async fn remove_host(&self, host_id: &str) -> Result<(), DbError> {
        let (tx, rx) = oneshot::channel();
        self.send_cmd(ReplicaCmd::RemoveHost {
            host_id: host_id.to_owned(),
            reply: tx,
        })
        .await?;
        rx.await.map_err(|_| DbError::ActorClosed)?
    }
}

fn parse_replica_task_row(host_id: &str, row: &rusqlite::Row<'_>) -> rusqlite::Result<TaskDetail> {
    let work_mode_s: String = row.get(3)?;
    let status_s: String = row.get(4)?;
    let last_turn_i64: i64 = row.get(5)?;
    let perm_s: String = row.get(6)?;
    let triple_json: String = row.get(7)?;
    let disposal_s: String = row.get(8)?;
    let updated_at_ms: i64 = row.get(9)?;
    let default_triple: ExecutorTriple =
        serde_json::from_str(&triple_json).unwrap_or(ExecutorTriple {
            harness: HarnessKind::Claude,
            model_id: "claude-sonnet-4-6".to_owned(),
            effort: EffortLevel::High,
        });
    Ok(TaskDetail {
        host_id: host_id.to_owned(),
        task_id: row.get(0)?,
        project_id: row.get(1)?,
        title: row.get(2)?,
        work_mode: parse_work_mode(&work_mode_s),
        status: parse_task_status(&status_s),
        last_turn_seq: u32::try_from(last_turn_i64).unwrap_or(0),
        permission_level: parse_permission_level(&perm_s),
        default_triple,
        channel_id: Some("default".to_owned()),
        disposal_policy: parse_disposal_policy(&disposal_s),
        branch_name: None,
        base_branch: None,
        worktree_path: None,
        pending_approval_count: 0,
        session_trust_rules: Vec::new(),
        checkpoints: None,
        safe_switchback: None,
        external_takeover: None,
        goal_state: None,
        active_plan: None,
        team_topology: None,
        muted_until_ms: None,
        archived_at_ms: None,
        created_at_ms: updated_at_ms,
        updated_at_ms,
    })
}

fn enrich_replica_tasks_from_events(
    conn: &Connection,
    host_id: &str,
    tasks: &mut [TaskDetail],
) -> Result<(), DbError> {
    let mut detail_stmt = conn
        .prepare_cached(
            "SELECT payload_rmp
             FROM replica_events
             WHERE host_id = ?1 AND task_id = ?2 AND kind = 'task_created'
             ORDER BY event_seq DESC
             LIMIT 1",
        )
        .map_err(map_rusqlite_error)?;
    let mut pending_stmt = conn
        .prepare_cached(
            "SELECT COUNT(*)
             FROM replica_approvals
             WHERE host_id = ?1 AND task_id = ?2 AND status = 'pending'",
        )
        .map_err(map_rusqlite_error)?;
    let mut trust_stmt = conn
        .prepare_cached(
            "SELECT payload_rmp
             FROM replica_events
             WHERE host_id = ?1 AND task_id = ?2 AND kind = 'session_trust_updated'
             ORDER BY event_seq DESC
             LIMIT 1",
        )
        .map_err(map_rusqlite_error)?;
    let mut switch_stmt = conn
        .prepare_cached(
            "SELECT payload_rmp
             FROM replica_events
             WHERE host_id = ?1 AND task_id = ?2 AND kind = 'executor_switched'
             ORDER BY event_seq DESC
             LIMIT 1",
        )
        .map_err(map_rusqlite_error)?;
    let mut switchback_stmt = conn
        .prepare_cached(
            "SELECT payload_rmp
             FROM replica_events
             WHERE host_id = ?1 AND task_id = ?2 AND kind = 'safe_switchback_updated'
             ORDER BY event_seq DESC
             LIMIT 1",
        )
        .map_err(map_rusqlite_error)?;
    let mut external_sync_stmt = conn
        .prepare_cached(
            "SELECT payload_rmp
             FROM replica_events
             WHERE host_id = ?1 AND task_id = ?2 AND kind = 'external_session_synced'
             ORDER BY event_seq DESC
             LIMIT 1",
        )
        .map_err(map_rusqlite_error)?;
    let mut goal_stmt = conn
        .prepare_cached(
            "SELECT payload_rmp
             FROM replica_events
             WHERE host_id = ?1 AND task_id = ?2 AND kind = 'goal_iterated'
             ORDER BY event_seq DESC
             LIMIT 1",
        )
        .map_err(map_rusqlite_error)?;
    let mut plan_sub_stmt = conn
        .prepare_cached(
            "SELECT event_seq, ts_ms, payload_rmp
             FROM replica_events
             WHERE host_id = ?1 AND task_id = ?2 AND kind = 'plan_submitted'
             ORDER BY event_seq DESC
             LIMIT 1",
        )
        .map_err(map_rusqlite_error)?;
    let mut plan_dec_stmt = conn
        .prepare_cached(
            "SELECT event_seq, ts_ms, payload_rmp
             FROM replica_events
             WHERE host_id = ?1 AND task_id = ?2 AND kind = 'plan_decided'
             ORDER BY event_seq DESC
             LIMIT 8",
        )
        .map_err(map_rusqlite_error)?;
    let mut team_topo_stmt = conn
        .prepare_cached(
            "SELECT event_seq, payload_rmp
             FROM replica_events
             WHERE host_id = ?1 AND task_id = ?2 AND kind = 'team_topology_updated'
             ORDER BY event_seq DESC
             LIMIT 1",
        )
        .map_err(map_rusqlite_error)?;
    let mut agents_prop_stmt = conn
        .prepare_cached(
            "SELECT event_seq, payload_rmp
             FROM replica_events
             WHERE host_id = ?1 AND task_id = ?2 AND kind = 'agents_md_sync_proposed'
             ORDER BY event_seq ASC",
        )
        .map_err(map_rusqlite_error)?;
    let mut agents_dec_stmt = conn
        .prepare_cached(
            "SELECT event_seq, payload_rmp
             FROM replica_events
             WHERE host_id = ?1 AND task_id = ?2 AND kind = 'agents_md_sync_decided'
             ORDER BY event_seq ASC",
        )
        .map_err(map_rusqlite_error)?;
    let mut sup_note_stmt = conn
        .prepare_cached(
            "SELECT event_seq, ts_ms, payload_rmp
             FROM replica_events
             WHERE host_id = ?1 AND task_id = ?2 AND kind = 'supervisor_noted'
             ORDER BY event_seq ASC",
        )
        .map_err(map_rusqlite_error)?;
    let mut mute_stmt = conn
        .prepare_cached(
            "SELECT payload_rmp
             FROM replica_events
             WHERE host_id = ?1 AND task_id = ?2 AND kind = 'task_mute_updated'
             ORDER BY event_seq DESC
             LIMIT 1",
        )
        .map_err(map_rusqlite_error)?;
    let mut archive_stmt = conn
        .prepare_cached(
            "SELECT ts_ms, payload_rmp
             FROM replica_events
             WHERE host_id = ?1 AND task_id = ?2 AND kind = 'task_archived'
             ORDER BY event_seq DESC
             LIMIT 1",
        )
        .map_err(map_rusqlite_error)?;
    let mut gc_stmt = conn
        .prepare_cached(
            "SELECT payload_rmp
             FROM replica_events
             WHERE host_id = ?1 AND kind = 'worktree_gc_executed'
             ORDER BY event_seq ASC",
        )
        .map_err(map_rusqlite_error)?;

    let mut gc_cleaned_task_ids = std::collections::HashSet::<String>::new();
    {
        let rows = gc_stmt
            .query_map(params![host_id], |r| r.get::<_, Vec<u8>>(0))
            .map_err(map_rusqlite_error)?;
        for row in rows {
            if let Ok(blob) = row
                && let Ok(DomainEvent::WorktreeGcExecuted {
                    cleaned_task_ids, ..
                }) = rmp_serde::from_slice::<DomainEvent>(&blob)
            {
                for tid in cleaned_task_ids {
                    gc_cleaned_task_ids.insert(tid);
                }
            }
        }
    }

    for task in tasks {
        match detail_stmt.query_row(params![host_id, task.task_id], |r| r.get::<_, Vec<u8>>(0)) {
            Ok(blob) => {
                if let Ok(DomainEvent::TaskCreated { task: created }) =
                    rmp_serde::from_slice::<DomainEvent>(&blob)
                {
                    task.branch_name = created.branch_name;
                    task.base_branch = created.base_branch;
                    task.worktree_path = created.worktree_path;
                    task.channel_id = created
                        .channel_id
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty())
                        .or_else(|| Some("default".to_owned()));
                    task.session_trust_rules = created.session_trust_rules;
                    task.safe_switchback = created.safe_switchback;
                    task.external_takeover = created.external_takeover;
                    task.goal_state = created.goal_state;
                    task.active_plan = created.active_plan;
                    task.team_topology = created.team_topology;
                    task.muted_until_ms = created.muted_until_ms;
                    task.archived_at_ms = created.archived_at_ms;
                    task.created_at_ms = created.created_at_ms;
                }
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }

        if gc_cleaned_task_ids.contains(&task.task_id) {
            task.worktree_path = None;
        }

        match mute_stmt.query_row(params![host_id, task.task_id], |r| r.get::<_, Vec<u8>>(0)) {
            Ok(blob) => {
                if let Ok(DomainEvent::TaskMuteUpdated { muted_until_ms }) =
                    rmp_serde::from_slice::<DomainEvent>(&blob)
                {
                    task.muted_until_ms = muted_until_ms;
                }
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }

        match archive_stmt.query_row(params![host_id, task.task_id], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?))
        }) {
            Ok((ev_ts_ms, blob)) => {
                if let Ok(DomainEvent::TaskArchived {
                    archived,
                    archived_at_ms,
                }) = rmp_serde::from_slice::<DomainEvent>(&blob)
                {
                    task.archived_at_ms = if archived {
                        archived_at_ms.or(Some(ev_ts_ms))
                    } else {
                        None
                    };
                }
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }

        if let Ok(cnt) =
            pending_stmt.query_row(params![host_id, task.task_id], |r| r.get::<_, i64>(0))
        {
            task.pending_approval_count = u32::try_from(cnt).unwrap_or(0);
        }

        match trust_stmt.query_row(params![host_id, task.task_id], |r| r.get::<_, Vec<u8>>(0)) {
            Ok(blob) => {
                if let Ok(DomainEvent::SessionTrustUpdated { rules }) =
                    rmp_serde::from_slice::<DomainEvent>(&blob)
                {
                    task.session_trust_rules = rules;
                }
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }

        match switch_stmt.query_row(params![host_id, task.task_id], |r| r.get::<_, Vec<u8>>(0)) {
            Ok(blob) => {
                if let Ok(DomainEvent::ExecutorSwitched { to, channel_id, .. }) =
                    rmp_serde::from_slice::<DomainEvent>(&blob)
                {
                    task.default_triple = to;
                    task.channel_id = channel_id
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty())
                        .or_else(|| Some("default".to_owned()));
                }
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }

        match switchback_stmt.query_row(params![host_id, task.task_id], |r| r.get::<_, Vec<u8>>(0))
        {
            Ok(blob) => {
                if let Ok(DomainEvent::SafeSwitchbackUpdated { state }) =
                    rmp_serde::from_slice::<DomainEvent>(&blob)
                {
                    task.safe_switchback = state.map(Box::new);
                }
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }

        match external_sync_stmt
            .query_row(params![host_id, task.task_id], |r| r.get::<_, Vec<u8>>(0))
        {
            Ok(blob) => {
                if let Ok(DomainEvent::ExternalSessionSynced {
                    external_id,
                    harness,
                    released,
                    resume_command,
                    ..
                }) = rmp_serde::from_slice::<DomainEvent>(&blob)
                {
                    let prev_cursor = task
                        .external_takeover
                        .as_ref()
                        .map(|e| e.synced_cursor_bytes)
                        .unwrap_or(0);
                    let prev_cmd = task
                        .external_takeover
                        .as_ref()
                        .map(|e| e.resume_command.clone())
                        .unwrap_or_default();
                    task.external_takeover = Some(Box::new(ExternalTakeoverInfo {
                        external_id,
                        harness,
                        released,
                        resume_command: resume_command.unwrap_or(prev_cmd),
                        synced_cursor_bytes: prev_cursor,
                    }));
                }
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }

        match goal_stmt.query_row(params![host_id, task.task_id], |r| r.get::<_, Vec<u8>>(0)) {
            Ok(blob) => {
                if let Ok(DomainEvent::GoalIterated {
                    goal_state: Some(gs),
                    ..
                }) = rmp_serde::from_slice::<DomainEvent>(&blob)
                {
                    task.goal_state = Some(gs);
                }
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }

        let mut submitted_seq: i64 = -1;
        match plan_sub_stmt.query_row(params![host_id, task.task_id], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, Vec<u8>>(2)?))
        }) {
            Ok((seq, ts_ms, blob)) => {
                if let Ok(DomainEvent::PlanSubmitted {
                    plan_id,
                    steps_json,
                    summary,
                    plan,
                }) = rmp_serde::from_slice::<DomainEvent>(&blob)
                {
                    submitted_seq = seq;
                    let hydrated = if let Some(p) = plan {
                        p
                    } else {
                        let steps: Vec<PlanStepNode> =
                            serde_json::from_str(&steps_json).unwrap_or_default();
                        Box::new(PlanDagSnapshot {
                            plan_id,
                            task_id: task.task_id.clone(),
                            summary,
                            steps,
                            status: PlanDecisionStatus::PendingApproval,
                            feedback: None,
                            decided_by: None,
                            created_at_ms: ts_ms,
                            decided_at_ms: None,
                        })
                    };
                    task.active_plan = Some(hydrated);
                }
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }

        if let Some(active) = task.active_plan.as_deref_mut() {
            let dec_rows = plan_dec_stmt
                .query_map(params![host_id, task.task_id], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, Vec<u8>>(2)?))
                })
                .map_err(map_rusqlite_error)?;
            for dec_row in dec_rows {
                let (seq, ts_ms, blob) = dec_row.map_err(map_rusqlite_error)?;
                if seq < submitted_seq {
                    break;
                }
                if let Ok(DomainEvent::PlanDecided {
                    plan_id,
                    approved,
                    feedback,
                    decided_by,
                }) = rmp_serde::from_slice::<DomainEvent>(&blob)
                    && plan_id == active.plan_id
                {
                    active.status = if approved {
                        PlanDecisionStatus::Approved
                    } else {
                        PlanDecisionStatus::RevisionRequested
                    };
                    active.feedback = feedback;
                    active.decided_by = decided_by;
                    active.decided_at_ms = Some(ts_ms);
                    break;
                }
            }
        }

        let mut topo_seq: i64 = -1;
        match team_topo_stmt.query_row(params![host_id, task.task_id], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?))
        }) {
            Ok((seq, blob)) => {
                if let Ok(DomainEvent::TeamTopologyUpdated { topology }) =
                    rmp_serde::from_slice::<DomainEvent>(&blob)
                {
                    topo_seq = seq;
                    task.team_topology = Some(topology);
                }
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(map_rusqlite_error(e)),
        }

        let prop_rows = agents_prop_stmt
            .query_map(params![host_id, task.task_id], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?))
            })
            .map_err(map_rusqlite_error)?;
        for prop_row in prop_rows {
            let (seq, blob) = prop_row.map_err(map_rusqlite_error)?;
            if seq <= topo_seq {
                continue;
            }
            if let Ok(DomainEvent::AgentsMdSyncProposed { proposal }) =
                rmp_serde::from_slice::<DomainEvent>(&blob)
            {
                let topo = task.team_topology.get_or_insert_with(|| {
                    Box::new(TaskTeamTopologySnapshot {
                        template_id: cc_protocol::BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID.to_owned(),
                        template_name: "旗舰 5 角色团队".to_owned(),
                        roles: Vec::new(),
                        subtasks: Vec::new(),
                        agents_md_proposals: Vec::new(),
                        supervisor: None,
                    })
                });
                if let Some(existing) = topo
                    .agents_md_proposals
                    .iter_mut()
                    .find(|p| p.proposal_id == proposal.proposal_id)
                {
                    *existing = *proposal;
                } else {
                    topo.agents_md_proposals.push(*proposal);
                }
            }
        }

        if let Some(topo) = task.team_topology.as_deref_mut() {
            let dec_rows = agents_dec_stmt
                .query_map(params![host_id, task.task_id], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?))
                })
                .map_err(map_rusqlite_error)?;
            for dec_row in dec_rows {
                let (seq, blob) = dec_row.map_err(map_rusqlite_error)?;
                if seq <= topo_seq {
                    continue;
                }
                if let Ok(DomainEvent::AgentsMdSyncDecided {
                    proposal_id,
                    approved,
                    decided_by,
                }) = rmp_serde::from_slice::<DomainEvent>(&blob)
                    && let Some(existing) = topo
                        .agents_md_proposals
                        .iter_mut()
                        .find(|p| p.proposal_id == proposal_id)
                {
                    existing.status = if approved {
                        PlanDecisionStatus::Approved
                    } else {
                        PlanDecisionStatus::RevisionRequested
                    };
                    existing.decided_by = decided_by;
                }
            }
        }

        // Fold any `supervisor_noted` events newer than the latest `team_topology_updated` snapshot (`S-26` §五).
        let sup_rows = sup_note_stmt
            .query_map(params![host_id, task.task_id], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                ))
            })
            .map_err(map_rusqlite_error)?;
        for sup_row in sup_rows {
            let (seq, ts_ms, blob) = sup_row.map_err(map_rusqlite_error)?;
            if seq <= topo_seq {
                continue;
            }
            if let Ok(DomainEvent::SupervisorNoted {
                trigger,
                note,
                escalated,
                escalation,
            }) = rmp_serde::from_slice::<DomainEvent>(&blob)
            {
                let topo = task.team_topology.get_or_insert_with(|| {
                    Box::new(TaskTeamTopologySnapshot {
                        template_id: cc_protocol::BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID.to_owned(),
                        template_name: "旗舰 5 角色团队".to_owned(),
                        roles: Vec::new(),
                        subtasks: Vec::new(),
                        agents_md_proposals: Vec::new(),
                        supervisor: None,
                    })
                });
                let sup = topo.supervisor.get_or_insert(SupervisorStatusSnapshot {
                    active_flight: false,
                    zero_resident_process: true,
                    last_inspected_event_seq: seq.max(0) as u64,
                    last_wakeup_at_ms: Some(ts_ms),
                    next_periodic_check_at_ms: None,
                    stall_deadline_at_ms: None,
                    shared_quota_throttled: false,
                    coalesced_pending_triggers: 0,
                    active_escalation: None,
                    recent_notes: Vec::new(),
                });
                sup.last_inspected_event_seq = sup.last_inspected_event_seq.max(seq.max(0) as u64);
                sup.last_wakeup_at_ms = Some(ts_ms);
                let note_id = format!("sn-seq-{seq}");
                if !sup.recent_notes.iter().any(|n| n.note_id == note_id) {
                    sup.recent_notes.push(SupervisorNoteEntry {
                        note_id,
                        trigger,
                        summary: note,
                        escalated,
                        created_at_ms: ts_ms,
                    });
                    if sup.recent_notes.len() > 200 {
                        let excess = sup.recent_notes.len() - 200;
                        sup.recent_notes.drain(0..excess);
                    }
                }
                if escalated && let Some(esc) = escalation {
                    sup.active_escalation = Some(esc);
                }
            }
        }
    }
    Ok(())
}

fn parse_replica_search_hit(
    query: &str,
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<SearchHit> {
    let seq: i64 = row.get(1)?;
    let text: String = row.get::<_, Option<String>>(6)?.unwrap_or_default();
    Ok(SearchHit {
        host_id: row.get(0)?,
        event_seq: seq.max(0) as u64,
        project_id: row.get(2)?,
        task_id: row.get(3)?,
        kind: row.get(4)?,
        ts_ms: row.get(5)?,
        snippet: build_matched_snippet(&text, query, 140),
        task_title: None,
        host_alias: None,
    })
}

fn enrich_replica_search_hits(conn: &Connection, hits: &mut [SearchHit]) -> Result<(), DbError> {
    if hits.is_empty() {
        return Ok(());
    }
    let mut host_stmt = conn
        .prepare_cached("SELECT alias FROM replica_hosts WHERE host_id = ?1")
        .map_err(map_rusqlite_error)?;
    let mut task_stmt = conn
        .prepare_cached("SELECT title FROM replica_tasks WHERE host_id = ?1 AND task_id = ?2")
        .map_err(map_rusqlite_error)?;
    let mut host_cache: std::collections::BTreeMap<String, Option<String>> =
        std::collections::BTreeMap::new();
    let mut task_cache: std::collections::BTreeMap<(String, String), Option<String>> =
        std::collections::BTreeMap::new();

    for hit in hits.iter_mut() {
        if let Some(cached) = host_cache.get(&hit.host_id) {
            hit.host_alias = cached.clone();
        } else {
            let fetched =
                match host_stmt.query_row(params![&hit.host_id], |r| r.get::<_, String>(0)) {
                    Ok(alias) => Some(alias),
                    Err(rusqlite::Error::QueryReturnedNoRows) => None,
                    Err(e) => return Err(map_rusqlite_error(e)),
                };
            host_cache.insert(hit.host_id.clone(), fetched.clone());
            hit.host_alias = fetched;
        }

        if let Some(ref task_id) = hit.task_id {
            let key = (hit.host_id.clone(), task_id.clone());
            if let Some(cached) = task_cache.get(&key) {
                hit.task_title = cached.clone();
            } else {
                let fetched = match task_stmt
                    .query_row(params![&hit.host_id, task_id], |r| r.get::<_, String>(0))
                {
                    Ok(title) => Some(title),
                    Err(rusqlite::Error::QueryReturnedNoRows) => None,
                    Err(e) => return Err(map_rusqlite_error(e)),
                };
                task_cache.insert(key, fetched.clone());
                hit.task_title = fetched;
            }
        }
    }
    Ok(())
}

fn open_replica_writer(location: &ReplicaLocation) -> Result<Connection, DbError> {
    let conn = match location {
        ReplicaLocation::File(path) => {
            if let Some(parent) = path.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent)
                    .map_err(|e| DbError::WriteFailed(format!("create replica dir: {e}")))?;
            }
            Connection::open(path).map_err(map_rusqlite_error)?
        }
        ReplicaLocation::SharedMemoryUri(uri) => Connection::open_with_flags(
            uri,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_URI,
        )
        .map_err(map_rusqlite_error)?,
    };
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;
         PRAGMA temp_store = MEMORY;
         PRAGMA cache_size = -32000;",
    )
    .map_err(map_rusqlite_error)?;
    Ok(conn)
}

fn open_replica_reader(location: &ReplicaLocation) -> Result<Connection, DbError> {
    let conn = match location {
        ReplicaLocation::File(path) => Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(map_rusqlite_error)?,
        ReplicaLocation::SharedMemoryUri(uri) => Connection::open_with_flags(
            uri,
            OpenFlags::SQLITE_OPEN_READ_ONLY
                | OpenFlags::SQLITE_OPEN_URI
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(map_rusqlite_error)?,
    };
    conn.execute_batch(
        "PRAGMA busy_timeout = 5000;
         PRAGMA temp_store = MEMORY;
         PRAGMA cache_size = -16000;",
    )
    .map_err(map_rusqlite_error)?;
    Ok(conn)
}

fn migrate_replica(conn: &mut Connection) -> Result<(), DbError> {
    let version: i32 = conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .map_err(map_rusqlite_error)?;
    if version > SUPPORTED_USER_VERSION {
        return Err(DbError::MigrationFailed {
            current: version,
            supported: SUPPORTED_USER_VERSION,
        });
    }
    conn.execute_batch(CLIENT_REPLICA_SCHEMA_SQL)
        .map_err(map_rusqlite_error)?;
    if version < SUPPORTED_USER_VERSION {
        conn.pragma_update(None, "user_version", SUPPORTED_USER_VERSION)
            .map_err(map_rusqlite_error)?;
    }
    Ok(())
}

fn run_replica_writer(
    mut conn: Connection,
    mut rx: mpsc::Receiver<ReplicaCmd>,
    busy_count: Arc<AtomicUsize>,
    fts_notify: Arc<(Mutex<bool>, Condvar)>,
    shared_mem_lock: Option<Arc<std::sync::RwLock<()>>>,
) {
    while let Some(cmd) = rx.blocking_recv() {
        let _write_guard = shared_mem_lock
            .as_ref()
            .map(|l| l.write().unwrap_or_else(|e| e.into_inner()));
        match cmd {
            ReplicaCmd::ApplyBatch {
                host_id,
                events,
                reply,
            } => {
                let (res, appended) =
                    apply_replica_batch_tx(&mut conn, &host_id, events, &busy_count);
                if let Err(ref err) = res
                    && is_sqlite_busy_db_error(err)
                {
                    busy_count.fetch_add(1, Ordering::Relaxed);
                }
                if appended {
                    let (lock, cvar) = &*fts_notify;
                    let mut pending = lock.lock().unwrap_or_else(|e| e.into_inner());
                    *pending = true;
                    cvar.notify_one();
                }
                let _ = reply.send(res);
            }
            ReplicaCmd::UpsertHost {
                summary,
                updated_at_ms,
                reply,
            } => {
                let res = (|| -> Result<(), DbError> {
                    let seq_i64 = i64::try_from(summary.last_event_seq).map_err(|_| {
                        DbError::InvalidArgument("last_event_seq exceeds i64::MAX".into())
                    })?;
                    conn.execute(
                        "INSERT INTO replica_hosts(host_id, alias, os_kind, online, rtt_ms, route_tier, last_event_seq, authorized_device_count, updated_at_ms)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                         ON CONFLICT(host_id) DO UPDATE SET
                           alias = excluded.alias,
                           os_kind = excluded.os_kind,
                           online = excluded.online,
                           rtt_ms = excluded.rtt_ms,
                           route_tier = excluded.route_tier,
                           last_event_seq = MAX(replica_hosts.last_event_seq, excluded.last_event_seq),
                           authorized_device_count = excluded.authorized_device_count,
                           updated_at_ms = excluded.updated_at_ms",
                        params![
                            summary.host_id,
                            summary.alias,
                            summary.os_kind,
                            i64::from(summary.online),
                            summary.rtt_ms.map(i64::from),
                            summary.route_tier,
                            seq_i64,
                            i64::from(summary.authorized_device_count),
                            updated_at_ms
                        ],
                    )
                    .map(|_| ())
                    .map_err(map_rusqlite_error)
                })();
                let _ = reply.send(res);
            }
            ReplicaCmd::UpsertAuthorizedClients {
                host_id,
                clients,
                reply,
            } => {
                let res = (|| -> Result<(), DbError> {
                    let tx = conn
                        .transaction_with_behavior(TransactionBehavior::Immediate)
                        .map_err(map_rusqlite_error)?;
                    tx.execute(
                        "DELETE FROM replica_authorized_clients WHERE host_id = ?1",
                        params![host_id],
                    )
                    .map_err(map_rusqlite_error)?;
                    {
                        let mut stmt = tx
                            .prepare_cached(
                                "INSERT INTO replica_authorized_clients(host_id, client_pubkey_hex, x25519_pubkey_hex, device_alias, client_form, paired_at_ms, revoked_at_ms, is_current_device)
                                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                            )
                            .map_err(map_rusqlite_error)?;
                        for c in &clients {
                            stmt.execute(params![
                                host_id,
                                c.client_pubkey_hex,
                                c.x25519_pubkey_hex,
                                c.device_alias,
                                client_form_str(c.client_form),
                                c.paired_at_ms,
                                c.revoked_at_ms,
                                i64::from(c.is_current_device)
                            ])
                            .map_err(map_rusqlite_error)?;
                        }
                    }
                    let active_count =
                        clients.iter().filter(|c| c.revoked_at_ms.is_none()).count() as i64;
                    tx.execute(
                        "UPDATE replica_hosts SET authorized_device_count = ?1 WHERE host_id = ?2",
                        params![active_count, host_id],
                    )
                    .map_err(map_rusqlite_error)?;
                    tx.commit().map_err(map_rusqlite_error)?;
                    Ok(())
                })();
                let _ = reply.send(res);
            }
            ReplicaCmd::RemoveHost { host_id, reply } => {
                let res = remove_host_tx(&mut conn, &host_id);
                let _ = reply.send(res);
            }
            ReplicaCmd::IndexFtsBatch { max_rows, reply } => {
                let res = index_replica_fts_batch(&mut conn, max_rows, &busy_count);
                if let Some(ch) = reply {
                    let _ = ch.send(res);
                }
            }
            ReplicaCmd::FlushAllFts { reply } => {
                let mut total = 0u64;
                let mut err = None;
                loop {
                    match index_replica_fts_batch(
                        &mut conn,
                        REPLICA_FTS_FLUSH_BATCH_SIZE,
                        &busy_count,
                    ) {
                        Ok(0) => break,
                        Ok(n) => total += n,
                        Err(e) => {
                            err = Some(e);
                            break;
                        }
                    }
                }
                let _ = reply.send(match err {
                    Some(e) => Err(e),
                    None => Ok(total),
                });
            }
        }
    }
}

fn remove_host_tx(conn: &mut Connection, host_id: &str) -> Result<(), DbError> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(map_rusqlite_error)?;

    // Purge external-content FTS5 entries for rows already indexed before deleting replica_events.
    let last_indexed_rowid: i64 = tx
        .query_row(
            "SELECT last_indexed_rowid FROM replica_fts_index_state WHERE id = 1",
            [],
            |r| r.get(0),
        )
        .map_err(map_rusqlite_error)?;

    let mut fts_rows: Vec<(i64, String)> = Vec::new();
    {
        let mut stmt = tx
            .prepare_cached(
                "SELECT rowid, searchable_text
                 FROM replica_events
                 WHERE host_id = ?1 AND rowid <= ?2
                   AND searchable_text IS NOT NULL AND searchable_text != ''",
            )
            .map_err(map_rusqlite_error)?;
        let iter = stmt
            .query_map(params![host_id, last_indexed_rowid], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(map_rusqlite_error)?;
        for item in iter {
            fts_rows.push(item.map_err(map_rusqlite_error)?);
        }
    }
    if !fts_rows.is_empty() {
        let mut del_fts = tx
            .prepare_cached(
                "INSERT INTO replica_events_fts(replica_events_fts, rowid, searchable_text)
                 VALUES ('delete', ?1, ?2)",
            )
            .map_err(map_rusqlite_error)?;
        for (rowid, text) in &fts_rows {
            del_fts
                .execute(params![rowid, text])
                .map_err(map_rusqlite_error)?;
        }
    }

    for sql in [
        "DELETE FROM replica_authorized_clients WHERE host_id = ?1",
        "DELETE FROM replica_projects WHERE host_id = ?1",
        "DELETE FROM replica_tasks WHERE host_id = ?1",
        "DELETE FROM replica_approvals WHERE host_id = ?1",
        "DELETE FROM replica_quotas WHERE host_id = ?1",
        "DELETE FROM replica_assets WHERE host_id = ?1",
        "DELETE FROM replica_events WHERE host_id = ?1",
        "DELETE FROM replica_hosts WHERE host_id = ?1",
        "DELETE FROM sync_cursors WHERE host_id = ?1",
    ] {
        tx.execute(sql, params![host_id])
            .map_err(map_rusqlite_error)?;
    }

    tx.commit().map_err(map_rusqlite_error)?;
    Ok(())
}

fn record_replica_if_busy(err: &rusqlite::Error, busy_count: &AtomicUsize) {
    if let rusqlite::Error::SqliteFailure(code, _) = err
        && (code.code == rusqlite::ErrorCode::DatabaseBusy
            || code.code == rusqlite::ErrorCode::DatabaseLocked)
    {
        busy_count.fetch_add(1, Ordering::Relaxed);
    }
}

fn is_sqlite_busy_db_error(err: &DbError) -> bool {
    if let DbError::WriteFailed(msg) = err {
        let lower = msg.to_ascii_lowercase();
        lower.contains("database is locked")
            || lower.contains("database table is locked")
            || lower.contains("database is busy")
    } else {
        false
    }
}

fn apply_replica_batch_tx(
    conn: &mut Connection,
    host_id: &str,
    events: Vec<EventEnvelope>,
    busy_count: &AtomicUsize,
) -> (Result<u64, DbError>, bool) {
    let res = (|| -> Result<(u64, bool), DbError> {
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| {
                record_replica_if_busy(&e, busy_count);
                map_rusqlite_error(e)
            })?;

        let initial_cursor: u64 = match tx.query_row(
            "SELECT last_event_seq FROM sync_cursors WHERE host_id = ?1",
            params![host_id],
            |r| r.get::<_, i64>(0),
        ) {
            Ok(v) => u64::try_from(v)
                .map_err(|_| DbError::Corrupted(format!("negative sync_cursor {v}")))?,
            Err(rusqlite::Error::QueryReturnedNoRows) => 0,
            Err(e) => return Err(map_rusqlite_error(e)),
        };

        let mut cursor = initial_cursor;
        let mut latest_ts: Option<i64> = None;
        let mut prev_batch_seq: Option<u64> = None;
        let mut applied_any = false;

        for env in &events {
            if env.host_id != host_id {
                return Err(DbError::InvalidArgument(format!(
                    "batch event host_id '{}' does not match target '{host_id}'",
                    env.host_id
                )));
            }
            let seq_i64 = i64::try_from(env.event_seq).map_err(|_| {
                DbError::InvalidArgument(format!(
                    "replica event_seq {} exceeds i64::MAX",
                    env.event_seq
                ))
            })?;
            if let Some(prev) = prev_batch_seq
                && env.event_seq <= prev
            {
                return Err(DbError::InvalidArgument(format!(
                    "replica batch event_seq must be strictly increasing ({} <= {prev})",
                    env.event_seq
                )));
            }
            prev_batch_seq = Some(env.event_seq);

            // Strictly skip already-applied events (<= initial_cursor) for BOTH event rows AND projections
            // so stale replays can never resurrect revoked clients or regress state.
            if env.event_seq <= initial_cursor {
                continue;
            }

            let kind = env.event.kind_name();
            let searchable = env.event.searchable_text();
            let payload_rmp = rmp_serde::to_vec_named(&env.event)
                .map_err(|e| DbError::WriteFailed(format!("encode replica event: {e}")))?;
            let causality = env.causality_cmd_id.map(|id| id.to_string());

            {
                let mut ins = tx
                    .prepare_cached(
                        "INSERT OR IGNORE INTO replica_events(host_id, event_seq, project_id, task_id, session_id, ts_ms, kind, causality_cmd_id, payload_rmp, searchable_text)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    )
                    .map_err(map_rusqlite_error)?;
                ins.execute(params![
                    host_id,
                    seq_i64,
                    env.project_id,
                    env.task_id,
                    env.session_id,
                    env.ts_ms,
                    kind,
                    causality,
                    payload_rmp,
                    searchable
                ])
                .map_err(map_rusqlite_error)?;
            }

            apply_replica_projection(&tx, host_id, env)?;

            cursor = env.event_seq;
            latest_ts = Some(latest_ts.map_or(env.ts_ms, |prev| prev.max(env.ts_ms)));
            applied_any = true;
        }

        if applied_any {
            let cursor_i64 = i64::try_from(cursor)
                .map_err(|_| DbError::InvalidArgument("cursor exceeds i64::MAX".into()))?;
            let sync_ts = latest_ts.unwrap_or(0);
            tx.execute(
                "INSERT INTO sync_cursors(host_id, last_event_seq, last_synced_at_ms)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(host_id) DO UPDATE SET
                   last_event_seq = MAX(sync_cursors.last_event_seq, excluded.last_event_seq),
                   last_synced_at_ms = excluded.last_synced_at_ms",
                params![host_id, cursor_i64, sync_ts],
            )
            .map_err(map_rusqlite_error)?;

            tx.execute(
                "UPDATE replica_hosts SET last_event_seq = MAX(last_event_seq, ?1) WHERE host_id = ?2",
                params![cursor_i64, host_id],
            )
            .map_err(map_rusqlite_error)?;
        }

        tx.commit().map_err(map_rusqlite_error)?;
        Ok((cursor, applied_any))
    })();

    match res {
        Ok((cursor, appended)) => (Ok(cursor), appended),
        Err(e) => (Err(e), false),
    }
}

fn apply_replica_projection(
    tx: &rusqlite::Transaction<'_>,
    host_id: &str,
    env: &EventEnvelope,
) -> Result<(), DbError> {
    match &env.event {
        DomainEvent::AuthorizedClientUpdated {
            client_pubkey_hex,
            device_alias,
            client_form,
            revoked,
        } => {
            if *revoked {
                tx.execute(
                    "UPDATE replica_authorized_clients
                     SET revoked_at_ms = ?3
                     WHERE host_id = ?1 AND client_pubkey_hex = ?2",
                    params![host_id, client_pubkey_hex, env.ts_ms],
                )
                .map_err(map_rusqlite_error)?;
            } else {
                tx.execute(
                    "INSERT INTO replica_authorized_clients(host_id, client_pubkey_hex, x25519_pubkey_hex, device_alias, client_form, paired_at_ms, revoked_at_ms, is_current_device)
                     VALUES (?1, ?2, '', ?3, ?4, ?5, NULL, 0)
                     ON CONFLICT(host_id, client_pubkey_hex) DO UPDATE SET
                       device_alias = excluded.device_alias,
                       client_form = excluded.client_form,
                       revoked_at_ms = NULL",
                    params![
                        host_id,
                        client_pubkey_hex,
                        device_alias,
                        client_form_str(*client_form),
                        env.ts_ms
                    ],
                )
                .map_err(map_rusqlite_error)?;
            }
            tx.execute(
                "UPDATE replica_hosts
                 SET authorized_device_count = (
                   SELECT COUNT(*) FROM replica_authorized_clients
                   WHERE host_id = ?1 AND revoked_at_ms IS NULL
                 )
                 WHERE host_id = ?1",
                params![host_id],
            )
            .map_err(map_rusqlite_error)?;
        }
        DomainEvent::ApprovalRequested {
            approval_id,
            risk,
            tool_name,
            input_json,
            ..
        } => {
            let task_id = env.task_id.as_deref().unwrap_or("");
            tx.execute(
                "INSERT INTO replica_approvals(host_id, approval_id, task_id, risk_level, tool_name, input_json, status, created_at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pending', ?7)
                 ON CONFLICT(host_id, approval_id) DO UPDATE SET
                   task_id = excluded.task_id,
                   risk_level = excluded.risk_level,
                   tool_name = excluded.tool_name,
                   input_json = excluded.input_json,
                   status = 'pending'",
                params![
                    host_id,
                    approval_id,
                    task_id,
                    risk_level_str(*risk),
                    tool_name,
                    input_json,
                    env.ts_ms
                ],
            )
            .map_err(map_rusqlite_error)?;
            if !task_id.is_empty() {
                tx.execute(
                    "UPDATE replica_tasks
                     SET status = 'awaiting_approval', updated_at_ms = ?3
                     WHERE host_id = ?1 AND task_id = ?2 AND status NOT IN ('completed', 'cancelled')",
                    params![host_id, task_id, env.ts_ms],
                )
                .map_err(map_rusqlite_error)?;
            }
        }
        DomainEvent::ApprovalResolved {
            approval_id,
            decision,
            updated_input_json,
            ..
        } => {
            tx.execute(
                "UPDATE replica_approvals
                 SET status = ?3,
                     input_json = COALESCE(?4, input_json)
                 WHERE host_id = ?1 AND approval_id = ?2",
                params![
                    host_id,
                    approval_id,
                    approval_status_str(*decision),
                    updated_input_json
                ],
            )
            .map_err(map_rusqlite_error)?;
            if let Some(task_id) = env.task_id.as_deref() {
                let remaining: i64 = tx
                    .query_row(
                        "SELECT COUNT(*) FROM replica_approvals WHERE host_id = ?1 AND task_id = ?2 AND status = 'pending'",
                        params![host_id, task_id],
                        |r| r.get(0),
                    )
                    .unwrap_or(0);
                if remaining == 0 {
                    tx.execute(
                        "UPDATE replica_tasks
                         SET status = 'running', updated_at_ms = ?3
                         WHERE host_id = ?1 AND task_id = ?2 AND status = 'awaiting_approval'",
                        params![host_id, task_id, env.ts_ms],
                    )
                    .map_err(map_rusqlite_error)?;
                }
            }
        }
        DomainEvent::PlanSubmitted { .. } => {
            if let Some(task_id) = env.task_id.as_deref() {
                tx.execute(
                    "UPDATE replica_tasks
                     SET status = 'awaiting_approval', updated_at_ms = ?3
                     WHERE host_id = ?1 AND task_id = ?2 AND status NOT IN ('completed', 'cancelled')",
                    params![host_id, task_id, env.ts_ms],
                )
                .map_err(map_rusqlite_error)?;
            }
        }
        DomainEvent::PlanDecided { approved, .. } => {
            if let Some(task_id) = env.task_id.as_deref() {
                let remaining: i64 = tx
                    .query_row(
                        "SELECT COUNT(*) FROM replica_approvals WHERE host_id = ?1 AND task_id = ?2 AND status = 'pending'",
                        params![host_id, task_id],
                        |r| r.get(0),
                    )
                    .unwrap_or(0);
                if remaining == 0 {
                    let next_status = if *approved { "running" } else { "planning" };
                    tx.execute(
                        "UPDATE replica_tasks
                         SET status = ?3, updated_at_ms = ?4
                         WHERE host_id = ?1 AND task_id = ?2 AND status = 'awaiting_approval'",
                        params![host_id, task_id, next_status, env.ts_ms],
                    )
                    .map_err(map_rusqlite_error)?;
                }
            }
        }
        DomainEvent::ApprovalHibernated { .. }
        | DomainEvent::SessionTrustUpdated { .. }
        | DomainEvent::WorkspaceDiffUpdated { .. }
        | DomainEvent::DiffCommentsUpdated { .. } => {}
        DomainEvent::QuotaUpdated {
            harness,
            channel_id,
            usage_pct,
            health,
            resets_at_ms,
        } => {
            tx.execute(
                "INSERT INTO replica_quotas(host_id, harness, channel_id, usage_pct, health, resets_at_ms, updated_at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(host_id, harness, channel_id) DO UPDATE SET
                   usage_pct = excluded.usage_pct,
                   health = excluded.health,
                   resets_at_ms = excluded.resets_at_ms,
                   updated_at_ms = excluded.updated_at_ms",
                params![
                    host_id,
                    harness_kind_str(*harness),
                    channel_id,
                    f64::from(sanitize_usage_pct(*usage_pct)),
                    quota_health_str(*health),
                    resets_at_ms,
                    env.ts_ms
                ],
            )
            .map_err(map_rusqlite_error)?;
        }
        DomainEvent::ProjectRegistered { project } | DomainEvent::ProjectUpdated { project } => {
            tx.execute(
                "INSERT INTO replica_projects(host_id, project_id, name, repo_path, default_branch, updated_at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(host_id, project_id) DO UPDATE SET
                   name = excluded.name,
                   repo_path = excluded.repo_path,
                   default_branch = excluded.default_branch,
                   updated_at_ms = excluded.updated_at_ms",
                params![
                    host_id,
                    project.project_id,
                    project.name,
                    project.repo_path,
                    project.default_branch,
                    env.ts_ms
                ],
            )
            .map_err(map_rusqlite_error)?;
        }
        DomainEvent::TaskCreated { task } => {
            let triple_json = serde_json::to_string(&task.default_triple)
                .map_err(|e| DbError::WriteFailed(format!("encode replica task triple: {e}")))?;
            tx.execute(
                "INSERT INTO replica_tasks(host_id, task_id, project_id, title, work_mode, status, last_turn_seq, permission_level, default_triple_json, disposal_policy, updated_at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                 ON CONFLICT(host_id, task_id) DO UPDATE SET
                   title = excluded.title,
                   work_mode = excluded.work_mode,
                   status = excluded.status,
                   last_turn_seq = excluded.last_turn_seq,
                   permission_level = excluded.permission_level,
                   default_triple_json = excluded.default_triple_json,
                   disposal_policy = excluded.disposal_policy,
                   updated_at_ms = excluded.updated_at_ms",
                params![
                    host_id,
                    task.task_id,
                    task.project_id,
                    task.title,
                    work_mode_str(task.work_mode),
                    task_status_str(task.status),
                    i64::from(task.last_turn_seq),
                    permission_level_str(task.permission_level),
                    triple_json,
                    disposal_policy_str(task.disposal_policy),
                    task.updated_at_ms
                ],
            )
            .map_err(map_rusqlite_error)?;
        }
        DomainEvent::TaskStatusChanged { status, .. } => {
            if let Some(task_id) = env.task_id.as_deref() {
                tx.execute(
                    "UPDATE replica_tasks
                     SET status = ?3, updated_at_ms = ?4
                     WHERE host_id = ?1 AND task_id = ?2",
                    params![host_id, task_id, task_status_str(*status), env.ts_ms],
                )
                .map_err(map_rusqlite_error)?;
            }
        }
        DomainEvent::TurnStarted { turn_seq, .. } => {
            if let Some(task_id) = env.task_id.as_deref() {
                tx.execute(
                    "UPDATE replica_tasks
                     SET status = 'running', last_turn_seq = MAX(last_turn_seq, ?3), updated_at_ms = ?4
                     WHERE host_id = ?1 AND task_id = ?2 AND status NOT IN ('completed', 'cancelled')",
                    params![host_id, task_id, i64::from(*turn_seq), env.ts_ms],
                )
                .map_err(map_rusqlite_error)?;
            }
        }
        DomainEvent::TurnCompleted { .. } => {
            if let Some(task_id) = env.task_id.as_deref() {
                tx.execute(
                    "UPDATE replica_tasks
                     SET status = 'paused_standby', updated_at_ms = ?3
                     WHERE host_id = ?1 AND task_id = ?2 AND status = 'running'",
                    params![host_id, task_id, env.ts_ms],
                )
                .map_err(map_rusqlite_error)?;
            }
        }
        DomainEvent::TurnRolledBack {
            target_turn_seq, ..
        } => {
            if let Some(task_id) = env.task_id.as_deref() {
                tx.execute(
                    "UPDATE replica_tasks
                     SET last_turn_seq = MAX(last_turn_seq, ?3) + 1,
                         status = CASE WHEN status = 'failed' THEN 'paused_standby' ELSE status END,
                         updated_at_ms = ?4
                     WHERE host_id = ?1 AND task_id = ?2",
                    params![host_id, task_id, i64::from(*target_turn_seq), env.ts_ms],
                )
                .map_err(map_rusqlite_error)?;
            }
        }
        DomainEvent::TaskDisposed {
            policy,
            conflict_files,
            error,
            ..
        } => {
            if let Some(task_id) = env.task_id.as_deref() {
                let completed = conflict_files.is_empty() && error.is_none();
                tx.execute(
                    "UPDATE replica_tasks
                     SET disposal_policy = ?3,
                         status = CASE WHEN ?4 != 0 THEN 'completed' ELSE status END,
                         updated_at_ms = ?5
                     WHERE host_id = ?1 AND task_id = ?2",
                    params![
                        host_id,
                        task_id,
                        disposal_policy_str(*policy),
                        i64::from(completed),
                        env.ts_ms
                    ],
                )
                .map_err(map_rusqlite_error)?;
            }
        }
        DomainEvent::ExecutorSwitched { to, .. } => {
            if let Some(task_id) = env.task_id.as_deref() {
                let triple_json = serde_json::to_string(to)
                    .map_err(|e| DbError::WriteFailed(e.to_string()))?;
                tx.execute(
                    "UPDATE replica_tasks
                     SET default_triple_json = ?3, updated_at_ms = ?4
                     WHERE host_id = ?1 AND task_id = ?2",
                    params![host_id, task_id, triple_json, env.ts_ms],
                )
                .map_err(map_rusqlite_error)?;
            }
        }
        DomainEvent::TurnFailed { category, .. } => {
            if let Some(task_id) = env.task_id.as_deref() {
                let next_status = if matches!(
                    category,
                    cc_protocol::TurnErrorCategory::AuthExpired
                        | cc_protocol::TurnErrorCategory::BootTimeout
                        | cc_protocol::TurnErrorCategory::RateLimitExhausted
                ) {
                    "paused_standby"
                } else {
                    "failed"
                };
                tx.execute(
                    "UPDATE replica_tasks
                     SET status = ?3, updated_at_ms = ?4
                     WHERE host_id = ?1 AND task_id = ?2 AND status NOT IN ('completed', 'cancelled')",
                    params![host_id, task_id, next_status, env.ts_ms],
                )
                .map_err(map_rusqlite_error)?;
            }
        }
        DomainEvent::AssetProduced {
            blake3_hex,
            mime,
            width,
            height,
            state,
            ..
        } => {
            if let Some(task_id) = env.task_id.as_deref() {
                tx.execute(
                    "INSERT INTO replica_assets(host_id, task_id, blake3_hex, mime, width, height, state, created_at_ms)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                     ON CONFLICT(host_id, task_id, blake3_hex) DO UPDATE SET
                       mime = excluded.mime,
                       width = excluded.width,
                       height = excluded.height,
                       state = excluded.state",
                    params![
                        host_id,
                        task_id,
                        blake3_hex,
                        mime,
                        i64::from(*width),
                        i64::from(*height),
                        asset_state_str(*state),
                        env.ts_ms
                    ],
                )
                .map_err(map_rusqlite_error)?;
            }
        }
        DomainEvent::TaskMuteUpdated { .. } | DomainEvent::TaskArchived { .. } => {
            if let Some(task_id) = env.task_id.as_deref() {
                tx.execute(
                    "UPDATE replica_tasks
                     SET updated_at_ms = ?3
                     WHERE host_id = ?1 AND task_id = ?2",
                    params![host_id, task_id, env.ts_ms],
                )
                .map_err(map_rusqlite_error)?;
            }
        }
        DomainEvent::WorktreeGcExecuted {
            cleaned_task_ids, ..
        } => {
            for cleaned_id in cleaned_task_ids {
                tx.execute(
                    "DELETE FROM replica_assets
                     WHERE host_id = ?1 AND task_id = ?2",
                    params![host_id, cleaned_id],
                )
                .map_err(map_rusqlite_error)?;
                tx.execute(
                    "UPDATE replica_tasks
                     SET updated_at_ms = ?3
                     WHERE host_id = ?1 AND task_id = ?2",
                    params![host_id, cleaned_id, env.ts_ms],
                )
                .map_err(map_rusqlite_error)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn index_replica_fts_batch(
    conn: &mut Connection,
    max_rows: i64,
    busy_count: &AtomicUsize,
) -> Result<u64, DbError> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| {
            record_replica_if_busy(&e, busy_count);
            map_rusqlite_error(e)
        })?;

    let last_rowid: i64 = tx
        .query_row(
            "SELECT last_indexed_rowid FROM replica_fts_index_state WHERE id = 1",
            [],
            |r| r.get(0),
        )
        .map_err(map_rusqlite_error)?;

    let mut rows_to_index: Vec<(i64, Option<String>)> = Vec::new();
    {
        let mut stmt = tx
            .prepare_cached(
                "SELECT rowid, searchable_text
                 FROM replica_events
                 WHERE rowid > ?1
                 ORDER BY rowid ASC
                 LIMIT ?2",
            )
            .map_err(map_rusqlite_error)?;
        let iter = stmt
            .query_map(params![last_rowid, max_rows], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?))
            })
            .map_err(map_rusqlite_error)?;
        for item in iter {
            rows_to_index.push(item.map_err(map_rusqlite_error)?);
        }
    }

    if rows_to_index.is_empty() {
        tx.commit().map_err(map_rusqlite_error)?;
        return Ok(0);
    }

    let mut new_watermark = last_rowid;
    {
        let mut ins = tx
            .prepare_cached(
                "INSERT INTO replica_events_fts(rowid, searchable_text) VALUES (?1, ?2)",
            )
            .map_err(map_rusqlite_error)?;
        for (rowid, text_opt) in &rows_to_index {
            if let Some(text) = text_opt
                && !text.is_empty()
            {
                ins.execute(params![rowid, text])
                    .map_err(map_rusqlite_error)?;
            }
            new_watermark = *rowid;
        }
    }

    tx.execute(
        "UPDATE replica_fts_index_state SET last_indexed_rowid = ?1 WHERE id = 1",
        params![new_watermark],
    )
    .map_err(map_rusqlite_error)?;

    tx.commit().map_err(map_rusqlite_error)?;
    Ok(rows_to_index.len() as u64)
}

fn run_replica_fts_worker(
    tx: mpsc::Sender<ReplicaCmd>,
    fts_notify: Arc<(Mutex<bool>, Condvar)>,
    shutdown: Arc<AtomicBool>,
) {
    loop {
        {
            let (lock, cvar) = &*fts_notify;
            let mut pending = lock.lock().unwrap_or_else(|e| e.into_inner());
            while !*pending && !shutdown.load(Ordering::Acquire) {
                pending = cvar.wait(pending).unwrap_or_else(|e| e.into_inner());
            }
            *pending = false;
        }
        if shutdown.load(Ordering::Acquire) {
            break;
        }

        loop {
            if shutdown.load(Ordering::Acquire) {
                return;
            }
            let (reply_tx, reply_rx) = oneshot::channel();
            if tx
                .blocking_send(ReplicaCmd::IndexFtsBatch {
                    max_rows: REPLICA_FTS_BATCH_SIZE,
                    reply: Some(reply_tx),
                })
                .is_err()
            {
                return;
            }
            match reply_rx.blocking_recv() {
                Ok(Ok(indexed)) if indexed >= REPLICA_FTS_BATCH_SIZE as u64 => continue,
                Ok(Ok(_)) | Ok(Err(_)) | Err(_) => break,
            }
        }
    }
}

fn parse_replica_event_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<EventEnvelope> {
    let host_id: String = row.get(0)?;
    let seq: i64 = row.get(1)?;
    let project_id: Option<String> = row.get(2)?;
    let task_id: Option<String> = row.get(3)?;
    let session_id: Option<String> = row.get(4)?;
    let ts_ms: i64 = row.get(5)?;
    let causality_str: Option<String> = row.get(6)?;
    let payload_rmp: Vec<u8> = row.get(7)?;

    let causality_cmd_id = causality_str.and_then(|s| Uuid::parse_str(&s).ok());
    let event: DomainEvent = rmp_serde::from_slice(&payload_rmp).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(7, rusqlite::types::Type::Blob, Box::new(e))
    })?;

    Ok(EventEnvelope {
        host_id,
        event_seq: seq.max(0) as u64,
        project_id,
        task_id,
        session_id,
        ts_ms,
        causality_cmd_id,
        event,
    })
}

fn risk_level_str(risk: RiskLevel) -> &'static str {
    match risk {
        RiskLevel::Low => "low",
        RiskLevel::Medium => "medium",
        RiskLevel::High => "high",
        RiskLevel::Critical => "critical",
    }
}

fn approval_status_str(res: ApprovalResolution) -> &'static str {
    match res {
        ApprovalResolution::AllowOnce | ApprovalResolution::AllowSession => "approved",
        ApprovalResolution::Reject => "rejected",
    }
}

fn harness_kind_str(harness: HarnessKind) -> &'static str {
    match harness {
        HarnessKind::Codex => "codex",
        HarnessKind::Claude => "claude",
        HarnessKind::Agy => "agy",
        HarnessKind::Droid => "droid",
    }
}

fn quota_health_str(health: QuotaHealth) -> &'static str {
    match health {
        QuotaHealth::Healthy => "healthy",
        QuotaHealth::Warning => "warning",
        QuotaHealth::Exhausted => "exhausted",
    }
}

fn asset_state_str(state: AssetState) -> &'static str {
    match state {
        AssetState::Ready => "ready",
        AssetState::Pending => "pending",
        AssetState::Adopted => "adopted",
        AssetState::Rejected => "rejected",
    }
}
