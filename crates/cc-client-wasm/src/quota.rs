#![forbid(unsafe_code)]
//! iOS PWA 3-table storage quota & task-level LRU eviction engine (`FD-1` §1.2 & `S-02` §6.1).
//!
//! Enforces strict physical caps without ever evicting `pinned_vault`, non-evictable hot
//! metadata/pending approvals/quotas, or the currently active `(host_id, task_id)`:
//! - `pinned_vault`: keys, paired hosts, scoped drafts/comments/scrolls, offline mailbox (NEVER evicted)
//! - `hot_projection`: `<= 16 MiB` and `<= 15,000` events (task-level LRU keyed by `(host_id, task_id)`)
//! - `asset_blobs`: `<= 32 MiB` (blob-level `last_accessed_ms` LRU)
//! - Combined `hot_projection + asset_blobs <= 48 MiB`

use cc_protocol::{OfflineMailboxEntry, PinnedDraft, QuotaUsageSnapshot};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

pub const HOT_PROJECTION_MAX_BYTES: usize = 16 * 1024 * 1024;
pub const HOT_PROJECTION_MAX_EVENTS: usize = 15_000;
pub const ASSET_BLOBS_MAX_BYTES: usize = 32 * 1024 * 1024;
pub const TOTAL_CACHE_MAX_BYTES: usize = 48 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedEventRecord {
    pub host_id: String,
    pub task_id: String,
    pub event_seq: u64,
    pub byte_len: usize,
    pub payload_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TaskBucket {
    scope_key: String,
    last_accessed_ms: i64,
    total_bytes: usize,
    seen_seqs: HashSet<u64>,
    events: Vec<CachedEventRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct BlobRecord {
    blake3_hex: String,
    last_accessed_ms: i64,
    bytes: Vec<u8>,
}

/// Deterministic 3-table iOS storage projection & LRU eviction engine.
#[derive(Debug, Default)]
pub struct IosProjectionQuotaStore {
    // Table 1: pinned_vault (NEVER evicted)
    pinned_keys: BTreeMap<String, String>,
    pinned_drafts: HashMap<String, PinnedDraft>,
    offline_mailbox: HashMap<String, OfflineMailboxEntry>,
    // Table 2: hot_projection (non-evictable summaries/approvals/quotas + LRU task event windows)
    project_task_summaries: HashMap<String, String>,
    pending_decisions: HashMap<String, String>,
    quota_snapshots: HashMap<String, String>,
    hot_tasks: HashMap<String, TaskBucket>,
    hot_events_count: usize,
    hot_bytes: usize,
    // Table 3: asset_blobs (<= 32 MiB access-time LRU)
    blobs: HashMap<String, BlobRecord>,
    blob_bytes: usize,
    active_task_scope: Option<String>,
}

impl IosProjectionQuotaStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn make_task_scope(host_id: &str, task_id: &str) -> String {
        format!("{host_id}:{task_id}")
    }

    /// Marks the currently open `(host_id, task_id)` immune to task-level LRU eviction.
    pub fn set_active_task(&mut self, host_id: Option<&str>, task_id: Option<&str>) {
        self.active_task_scope = match (host_id, task_id) {
            (Some(h), Some(t)) => Some(Self::make_task_scope(h, t)),
            _ => None,
        };
    }

    /// Writes a non-evictable key/credential or paired-host record into `pinned_vault`.
    pub fn put_pinned_kv(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.pinned_keys.insert(key.into(), value.into());
    }

    pub fn get_pinned_kv(&self, key: &str) -> Option<&str> {
        self.pinned_keys.get(key).map(String::as_str)
    }

    /// Upserts a `hostId + taskId` draft into `pinned_vault` using monotonic `updated_at_ms` LWW.
    pub fn put_pinned_draft(&mut self, draft: PinnedDraft) {
        match self.pinned_drafts.get(&draft.scope_key) {
            Some(existing) if existing.updated_at_ms > draft.updated_at_ms => {}
            _ => {
                self.pinned_drafts.insert(draft.scope_key.clone(), draft);
            }
        }
    }

    pub fn get_pinned_draft(&self, scope_key: &str) -> Option<&PinnedDraft> {
        self.pinned_drafts.get(scope_key)
    }

    /// Persists an offline Sealed Box command in `pinned_vault` (never evicted by LRU).
    pub fn enqueue_offline_command(&mut self, entry: OfflineMailboxEntry) {
        self.offline_mailbox
            .insert(entry.client_cmd_id.clone(), entry);
    }

    pub fn remove_offline_command(&mut self, client_cmd_id: &str) {
        self.offline_mailbox.remove(client_cmd_id);
    }

    pub fn list_offline_commands(&self) -> Vec<&OfflineMailboxEntry> {
        self.offline_mailbox.values().collect()
    }

    /// Stores non-evictable `Project`/`Task` summary, pending `Approval`/`Plan`, or `QuotaSnapshot`.
    pub fn put_project_task_summary(&mut self, key: impl Into<String>, json: impl Into<String>) {
        self.project_task_summaries.insert(key.into(), json.into());
    }

    pub fn put_pending_decision(&mut self, key: impl Into<String>, json: impl Into<String>) {
        self.pending_decisions.insert(key.into(), json.into());
    }

    pub fn put_quota_snapshot(&mut self, key: impl Into<String>, json: impl Into<String>) {
        self.quota_snapshots.insert(key.into(), json.into());
    }

    pub fn pending_decision_count(&self) -> usize {
        self.pending_decisions.len()
    }

    /// Appends a hot projection event keyed by `(host_id, task_id)`, deduplicating `(host_id, event_seq)`.
    pub fn insert_hot_event(&mut self, record: CachedEventRecord, accessed_at_ms: i64) {
        let scope_key = Self::make_task_scope(&record.host_id, &record.task_id);
        let byte_len = record.byte_len.max(record.payload_json.len());

        if let Some(bucket) = self.hot_tasks.get_mut(&scope_key)
            && bucket.seen_seqs.contains(&record.event_seq)
        {
            bucket.last_accessed_ms = bucket.last_accessed_ms.max(accessed_at_ms);
            return;
        }

        // Proactively free space if inserting this event would exceed limits
        self.enforce_quotas_with_headroom(byte_len, 1, 0);

        let bucket = self
            .hot_tasks
            .entry(scope_key.clone())
            .or_insert_with(|| TaskBucket {
                scope_key,
                last_accessed_ms: accessed_at_ms,
                total_bytes: 0,
                seen_seqs: HashSet::new(),
                events: Vec::new(),
            });
        bucket.last_accessed_ms = bucket.last_accessed_ms.max(accessed_at_ms);
        bucket.total_bytes += byte_len;
        bucket.seen_seqs.insert(record.event_seq);
        bucket.events.push(record);
        self.hot_events_count += 1;
        self.hot_bytes += byte_len;

        self.enforce_quotas();
    }

    /// Stores a decrypted asset blob (`<= 32 MiB`) and triggers LRU eviction as needed.
    pub fn insert_asset_blob(
        &mut self,
        blake3_hex: impl Into<String>,
        bytes: Vec<u8>,
        accessed_at_ms: i64,
    ) {
        let key = blake3_hex.into();
        if let Some(old) = self.blobs.remove(&key) {
            self.blob_bytes = self.blob_bytes.saturating_sub(old.bytes.len());
        }
        self.enforce_quotas_with_headroom(0, 0, bytes.len());
        self.blob_bytes += bytes.len();
        self.blobs.insert(
            key.clone(),
            BlobRecord {
                blake3_hex: key,
                last_accessed_ms: accessed_at_ms,
                bytes,
            },
        );

        self.enforce_quotas();
    }

    pub fn has_task_events(&self, host_id: &str, task_id: &str) -> bool {
        let scope_key = Self::make_task_scope(host_id, task_id);
        self.hot_tasks
            .get(&scope_key)
            .is_some_and(|b| !b.events.is_empty())
    }

    pub fn task_event_count(&self, host_id: &str, task_id: &str) -> usize {
        let scope_key = Self::make_task_scope(host_id, task_id);
        self.hot_tasks
            .get(&scope_key)
            .map_or(0, |b| b.events.len())
    }

    pub fn usage(&self) -> QuotaUsageSnapshot {
        QuotaUsageSnapshot {
            pinned_key_count: self.pinned_keys.len() as u32,
            pinned_draft_count: self.pinned_drafts.len() as u32,
            offline_mailbox_count: self.offline_mailbox.len() as u32,
            hot_events: self.hot_events_count as u32,
            hot_bytes: self.hot_bytes as u64,
            blob_count: self.blobs.len() as u32,
            blob_bytes: self.blob_bytes as u64,
            total_cache_bytes: (self.hot_bytes + self.blob_bytes) as u64,
        }
    }

    pub fn enforce_quotas(&mut self) {
        self.enforce_quotas_with_headroom(0, 0, 0);
    }

    fn enforce_quotas_with_headroom(
        &mut self,
        incoming_hot_bytes: usize,
        incoming_hot_events: usize,
        incoming_blob_bytes: usize,
    ) {
        while self.blob_bytes + incoming_blob_bytes > ASSET_BLOBS_MAX_BYTES {
            if !self.evict_oldest_blob() {
                break;
            }
        }

        while self.hot_bytes + incoming_hot_bytes > HOT_PROJECTION_MAX_BYTES
            || self.hot_events_count + incoming_hot_events > HOT_PROJECTION_MAX_EVENTS
        {
            if !self.evict_oldest_non_active_task() {
                break;
            }
        }

        while self.hot_bytes + incoming_hot_bytes + self.blob_bytes + incoming_blob_bytes
            > TOTAL_CACHE_MAX_BYTES
        {
            if self.evict_oldest_blob() {
                continue;
            }
            if !self.evict_oldest_non_active_task() {
                break;
            }
        }
    }

    fn evict_oldest_blob(&mut self) -> bool {
        let oldest_key = self
            .blobs
            .values()
            .min_by_key(|b| (b.last_accessed_ms, b.blake3_hex.as_str()))
            .map(|b| b.blake3_hex.clone());
        if let Some(key) = oldest_key
            && let Some(removed) = self.blobs.remove(&key)
        {
            self.blob_bytes = self.blob_bytes.saturating_sub(removed.bytes.len());
            return true;
        }
        false
    }

    fn evict_oldest_non_active_task(&mut self) -> bool {
        let active = self.active_task_scope.as_deref();
        let victim = self
            .hot_tasks
            .iter()
            .filter(|(scope_key, _)| Some(scope_key.as_str()) != active)
            .min_by_key(|(scope_key, bucket)| (bucket.last_accessed_ms, scope_key.as_str()))
            .map(|(scope_key, _)| scope_key.clone());

        if let Some(scope_key) = victim
            && let Some(removed) = self.hot_tasks.remove(&scope_key)
        {
            self.hot_events_count = self.hot_events_count.saturating_sub(removed.events.len());
            self.hot_bytes = self.hot_bytes.saturating_sub(removed.total_bytes);
            return true;
        }
        false
    }
}
