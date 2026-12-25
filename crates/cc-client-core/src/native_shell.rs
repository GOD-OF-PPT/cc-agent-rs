//! L5 Desktop Native Shell coordination (`S-31` §一 #3 & §五 / `D2-11`):
//! - Deterministic cross-Host `NativeTrayBadgeState` synthesis (unmuted pending counts,
//!   urgent supervisor escalations, online host telemetry, and localized tray tooltip).
//! - Deduplicating `NativeShellCoordinator` sink so high-frequency stream ticks do not
//!   flood OS tray icon/tooltip IPC updates.
//! - Deterministic Quick-Approval queue ordering (unmuted approvals first) and hybrid
//!   local+remote `SearchHit` merger (`FD-1` §1.3).

use cc_protocol::{
    ConnectionPhase, HostConnectionSnapshot, HostSummary, NativeTrayBadgeState, RouteTier,
    SearchHit, UnifiedInboxItem, UnifiedInboxKind,
};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

/// Computes the authoritative Desktop System Tray badge state from paired Hosts, live
/// connection snapshots, and synthesized cross-Host Unified Inbox items (`S-31` §五).
pub fn synthesize_native_tray_badge_state(
    hosts: &[HostSummary],
    snapshots_by_host: &HashMap<String, HostConnectionSnapshot>,
    inbox_items: &[UnifiedInboxItem],
) -> NativeTrayBadgeState {
    let mut pending_count: u32 = 0;
    let mut urgent_escalation_count: u32 = 0;

    for item in inbox_items {
        if item.muted {
            continue;
        }
        pending_count = pending_count.saturating_add(1);
        if item.kind == UnifiedInboxKind::SupervisorEscalation {
            urgent_escalation_count = urgent_escalation_count.saturating_add(1);
        }
    }

    let total_host_count = hosts.len().min(u32::MAX as usize) as u32;
    let mut online_host_count: u32 = 0;
    for host in hosts {
        let is_online = match snapshots_by_host.get(&host.host_id) {
            Some(snap) => {
                snap.route_tier != RouteTier::Offline && snap.phase != ConnectionPhase::Offline
            }
            None => host.online,
        };
        if is_online {
            online_host_count = online_host_count.saturating_add(1);
        }
    }

    let tooltip = if total_host_count == 0 {
        "CC-AGENT · 尚未配对宿主机".to_owned()
    } else if pending_count == 0 {
        format!("CC-AGENT · {online_host_count}/{total_host_count} 台宿主机在线 · 无待办项")
    } else if urgent_escalation_count > 0 {
        format!(
            "CC-AGENT · 待处理 {pending_count} 项（含 {urgent_escalation_count} 项监督升级） · {online_host_count}/{total_host_count} 台在线"
        )
    } else {
        format!(
            "CC-AGENT · 待处理 {pending_count} 项 · {online_host_count}/{total_host_count} 台宿主机在线"
        )
    };

    NativeTrayBadgeState {
        pending_count,
        urgent_escalation_count,
        online_host_count,
        total_host_count,
        tooltip,
    }
}

/// Filters cross-Host pending tool approvals for the floating Quick-Approval window,
/// placing unmuted approvals first and ordering chronologically (`created_at_ms ASC`).
pub fn filter_quick_approval_queue(inbox_items: &[UnifiedInboxItem]) -> Vec<UnifiedInboxItem> {
    let mut queue: Vec<UnifiedInboxItem> = inbox_items
        .iter()
        .filter(|item| item.kind == UnifiedInboxKind::Approval)
        .cloned()
        .collect();
    queue.sort_by(|a, b| {
        a.muted
            .cmp(&b.muted)
            .then_with(|| a.created_at_ms.cmp(&b.created_at_ms))
            .then_with(|| a.host_id.cmp(&b.host_id))
            .then_with(|| a.item_id.cmp(&b.item_id))
    });
    queue
}

/// Merges local (`hot_projection` / replica) and remote (`HostStore::search_events`) search
/// hits deterministically for hybrid search (`FD-1` §1.3), deduplicating by
/// `(host_id, event_seq)` when `event_seq > 0` (preferring remote metadata when both exist)
/// and by `(host_id, task_id, project_id, kind)` for title-only hits (`event_seq == 0`).
pub fn merge_hybrid_search_hits(
    local_hits: Vec<SearchHit>,
    remote_hits: Vec<SearchHit>,
    limit: usize,
) -> Vec<SearchHit> {
    if limit == 0 {
        return Vec::new();
    }

    let mut seen_event_keys: HashSet<(String, u64)> = HashSet::new();
    let mut seen_meta_keys: HashSet<(String, Option<String>, Option<String>, String)> =
        HashSet::new();
    let mut merged: Vec<SearchHit> = Vec::with_capacity(local_hits.len() + remote_hits.len());

    // Process remote hits first so richer Host FTS5 excerpts take precedence on duplicates.
    for hit in remote_hits.into_iter().chain(local_hits) {
        if hit.event_seq > 0 {
            if seen_event_keys.insert((hit.host_id.clone(), hit.event_seq)) {
                merged.push(hit);
            }
        } else {
            let key = (
                hit.host_id.clone(),
                hit.task_id.clone(),
                hit.project_id.clone(),
                hit.kind.clone(),
            );
            if seen_meta_keys.insert(key) {
                merged.push(hit);
            }
        }
    }

    merged.sort_by(|a, b| {
        b.ts_ms
            .cmp(&a.ts_ms)
            .then_with(|| b.event_seq.cmp(&a.event_seq))
            .then_with(|| a.host_id.cmp(&b.host_id))
    });
    merged.truncate(limit);
    merged
}

/// Host-agnostic OS system tray sink implemented by the Tauri desktop shell or test doubles.
pub trait NativeTraySink: Send + Sync {
    fn apply_tray_badge(&self, state: &NativeTrayBadgeState);
}

/// Deterministic in-memory tray sink used by unit/integration tests and headless builds.
#[derive(Debug, Default)]
pub struct InMemoryNativeTraySink {
    history: Mutex<Vec<NativeTrayBadgeState>>,
}

impl InMemoryNativeTraySink {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn latest(&self) -> Option<NativeTrayBadgeState> {
        self.history
            .lock()
            .ok()
            .and_then(|guard| guard.last().cloned())
    }

    pub fn history(&self) -> Vec<NativeTrayBadgeState> {
        self.history
            .lock()
            .ok()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }
}

impl NativeTraySink for InMemoryNativeTraySink {
    fn apply_tray_badge(&self, state: &NativeTrayBadgeState) {
        if let Ok(mut guard) = self.history.lock() {
            guard.push(state.clone());
        }
    }
}

/// Deduplicating desktop native shell coordinator that pushes tray badge updates only when
/// `NativeTrayBadgeState` actually transitions.
pub struct NativeShellCoordinator {
    sink: Arc<dyn NativeTraySink>,
    last_published: Mutex<Option<NativeTrayBadgeState>>,
}

impl NativeShellCoordinator {
    pub fn new(sink: Arc<dyn NativeTraySink>) -> Self {
        Self {
            sink,
            last_published: Mutex::new(None),
        }
    }

    /// Publishes `next_state` to the OS tray sink if and only if it differs from the last
    /// published state; returns `true` when an OS tray update was emitted.
    pub fn sync_tray_badge(&self, next_state: NativeTrayBadgeState) -> bool {
        let mut should_emit = true;
        if let Ok(mut guard) = self.last_published.lock() {
            if guard.as_ref() == Some(&next_state) {
                should_emit = false;
            } else {
                *guard = Some(next_state.clone());
            }
        }
        if should_emit {
            self.sink.apply_tray_badge(&next_state);
        }
        should_emit
    }

    pub fn current_state(&self) -> Option<NativeTrayBadgeState> {
        self.last_published
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
    }
}
