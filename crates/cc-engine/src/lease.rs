//! Single-Worktree `1 ExclusiveWriter + N SharedReader` Lease Manager (`FD-5` & `S-09` §一).
//!
//! Guarantees that within any single Git worktree (or main repository directory):
//! - At most **1** `ExclusiveWriter` (e.g., `Implementer`) mutates source files at a time;
//!   concurrent writers queue FIFO in `WaitingWriteLease` with zero `.git/index.lock` races.
//! - Up to **N** `SharedReader` roles (`Reviewer`, `Supervisor`, `Designer`) execute truly in
//!   parallel with each other AND with the active `ExclusiveWriter` (writing only isolated
//!   `.agents/task/` artifacts).

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::{Mutex, OwnedMutexGuard};

struct WorkspaceLeaseSlot {
    writer_mutex: Arc<Mutex<()>>,
    active_writers: AtomicUsize,
    waiting_writers: AtomicUsize,
    active_readers: AtomicUsize,
}

impl WorkspaceLeaseSlot {
    fn new() -> Self {
        Self {
            writer_mutex: Arc::new(Mutex::new(())),
            active_writers: AtomicUsize::new(0),
            waiting_writers: AtomicUsize::new(0),
            active_readers: AtomicUsize::new(0),
        }
    }
}

/// RAII guard for an exclusive source-code write lease (`capacity = 1` per workspace).
pub struct ExclusiveWriteLeaseGuard {
    slot: Arc<WorkspaceLeaseSlot>,
    _permit: OwnedMutexGuard<()>,
}

impl Drop for ExclusiveWriteLeaseGuard {
    fn drop(&mut self) {
        self.slot.active_writers.fetch_sub(1, Ordering::AcqRel);
    }
}

/// RAII guard for a shared read lease (`capacity = N`, parallel with writers and readers).
pub struct SharedReadLeaseGuard {
    slot: Arc<WorkspaceLeaseSlot>,
}

impl Drop for SharedReadLeaseGuard {
    fn drop(&mut self) {
        self.slot.active_readers.fetch_sub(1, Ordering::AcqRel);
    }
}

struct WaitingWriterCounterGuard {
    slot: Arc<WorkspaceLeaseSlot>,
    armed: bool,
}

impl WaitingWriterCounterGuard {
    fn new(slot: Arc<WorkspaceLeaseSlot>) -> Self {
        slot.waiting_writers.fetch_add(1, Ordering::AcqRel);
        Self { slot, armed: true }
    }

    fn disarm(&mut self) {
        if self.armed {
            self.slot.waiting_writers.fetch_sub(1, Ordering::AcqRel);
            self.armed = false;
        }
    }
}

impl Drop for WaitingWriterCounterGuard {
    fn drop(&mut self) {
        self.disarm();
    }
}

/// Thread-safe registry of `WorktreeAccessLease` slots keyed by normalized workspace path.
#[derive(Clone, Default)]
pub struct WorktreeLeaseManager {
    slots: Arc<Mutex<HashMap<String, Arc<WorkspaceLeaseSlot>>>>,
}

impl WorktreeLeaseManager {
    pub fn new() -> Self {
        Self::default()
    }

    async fn slot_for(&self, workspace_key: &str) -> Arc<WorkspaceLeaseSlot> {
        let mut map = self.slots.lock().await;
        Arc::clone(
            map.entry(workspace_key.to_owned())
                .or_insert_with(|| Arc::new(WorkspaceLeaseSlot::new())),
        )
    }

    /// Acquires the sole `ExclusiveWriter` lease for `workspace_key`.
    /// Concurrent writers queue FIFO in `WaitingWriteLease` until released.
    pub async fn acquire_exclusive_writer(&self, workspace_key: &str) -> ExclusiveWriteLeaseGuard {
        let slot = self.slot_for(workspace_key).await;
        let mut wait_guard = WaitingWriterCounterGuard::new(Arc::clone(&slot));
        let permit = Arc::clone(&slot.writer_mutex).lock_owned().await;
        wait_guard.disarm();
        slot.active_writers.fetch_add(1, Ordering::AcqRel);
        ExclusiveWriteLeaseGuard {
            slot,
            _permit: permit,
        }
    }

    /// Non-blocking attempt to acquire the sole `ExclusiveWriter` lease (`S-21` Safe-Point Switchback).
    /// Returns `None` immediately if any active turn or exclusive writer holds the lease.
    pub async fn try_acquire_exclusive_writer(
        &self,
        workspace_key: &str,
    ) -> Option<ExclusiveWriteLeaseGuard> {
        let slot = self.slot_for(workspace_key).await;
        let permit = Arc::clone(&slot.writer_mutex).try_lock_owned().ok()?;
        slot.active_writers.fetch_add(1, Ordering::AcqRel);
        Some(ExclusiveWriteLeaseGuard {
            slot,
            _permit: permit,
        })
    }

    /// Acquires a `SharedReader` lease (`capacity = N`), never blocking other readers or writers.
    pub async fn acquire_shared_reader(&self, workspace_key: &str) -> SharedReadLeaseGuard {
        let slot = self.slot_for(workspace_key).await;
        slot.active_readers.fetch_add(1, Ordering::AcqRel);
        SharedReadLeaseGuard { slot }
    }

    pub async fn active_writer_count(&self, workspace_key: &str) -> usize {
        let map = self.slots.lock().await;
        map.get(workspace_key)
            .map(|s| s.active_writers.load(Ordering::Acquire))
            .unwrap_or(0)
    }

    pub async fn waiting_writer_count(&self, workspace_key: &str) -> usize {
        let map = self.slots.lock().await;
        map.get(workspace_key)
            .map(|s| s.waiting_writers.load(Ordering::Acquire))
            .unwrap_or(0)
    }

    pub async fn active_reader_count(&self, workspace_key: &str) -> usize {
        let map = self.slots.lock().await;
        map.get(workspace_key)
            .map(|s| s.active_readers.load(Ordering::Acquire))
            .unwrap_or(0)
    }
}
