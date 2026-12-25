//! Multi-Host Concurrent Connection Pool (`Win11 + Mac 0 Split-Brain`) and Read-Only
//! Cross-Host Unified Inbox Synthesizer (`S-29` / `UC-16` / `DG-3`).
//!
//! Enforces strict `(host_id, event_seq)` isolation across arbitrarily many paired Hosts:
//! - Each attached Host owns an independent `DesktopConnectionController`, transport stream,
//!   and `sync_cursors(host_id)` ingestion loop; one Host going offline or returning errors
//!   NEVER blocks or stalls sibling Hosts.
//! - `list_unified_inbox` is strictly a client-local read-only synthesis over `ClientReplicaStore`
//!   (`DG-3`: single task stays on single Host SSoT; write commands always route by `host_id`).

use crate::connection::{DesktopConnectionController, OfflineRevokeUiOutcome};
use crate::native_shell::synthesize_native_tray_badge_state;
use cc_crypto::DeviceIdentity;
use cc_db::{ClientReplicaStore, build_matched_snippet};
use cc_protocol::{
    AppError, AssetState, ClientCommand, ConnectionPhase, ErrorCode, EventEnvelope,
    HostConnectionSnapshot, HostSummary, NativeTrayBadgeState, PendingApprovalSummary,
    PlanDecisionStatus, ProjectSummary, QuotaSnapshotDto, RouteTier, SearchHit, TaskDetail,
    TaskStatus, UnifiedInboxItem, UnifiedInboxKind, is_muted_until_active,
    urgency_rank_for_inbox_kind,
};
use cc_transport::{CommandAck, HostTransport};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use tokio::sync::{RwLock, broadcast};
use tokio::task::JoinHandle;
use uuid::Uuid;

const POOL_EVENT_CHANNEL_CAPACITY: usize = 512;

fn route_tier_label(tier: RouteTier) -> Option<String> {
    match tier {
        RouteTier::Tier0Ipc => Some("tier0_ipc".to_owned()),
        RouteTier::Tier1LanQuic => Some("tier1_lan_quic".to_owned()),
        RouteTier::Tier2P2pQuic => Some("tier2_p2p_quic".to_owned()),
        RouteTier::Tier3RelayWss => Some("tier3_relay_wss".to_owned()),
        RouteTier::Offline => None,
    }
}

fn compact_approval_summary(tool_name: &str, input_json: &str) -> String {
    let trimmed = input_json.trim();
    if trimmed.is_empty() {
        return tool_name.to_owned();
    }
    let preview: String = trimmed.chars().take(96).collect();
    if trimmed.chars().count() > 96 {
        format!("{tool_name} · {preview}…")
    } else {
        format!("{tool_name} · {preview}")
    }
}

fn is_terminal_task(status: TaskStatus) -> bool {
    matches!(status, TaskStatus::Completed | TaskStatus::Cancelled)
}

async fn resolve_authorized_device_count<R: ClientReplicaStore>(
    replica: &R,
    host_id: &str,
) -> u32 {
    if let Ok(hosts) = replica.list_hosts().await
        && let Some(existing) = hosts.into_iter().find(|h| h.host_id == host_id)
        && existing.authorized_device_count > 0
    {
        return existing.authorized_device_count;
    }
    if let Ok(clients) = replica.list_authorized_clients(host_id).await
        && !clients.is_empty()
    {
        return u32::try_from(clients.len()).unwrap_or(u32::MAX);
    }
    1
}

struct PoolHostEntry<R: ClientReplicaStore, T: HostTransport> {
    host_alias: String,
    os_kind: String,
    controller: Arc<DesktopConnectionController<R, T>>,
    pump_handle: JoinHandle<()>,
}

/// Concurrent multi-Host connection pool maintaining isolated per-Host transports,
/// independent event ingestion loops, and `< 2 ms` local replica reads (`S-29` §一 #1).
pub struct MultiHostConnectionPool<R: ClientReplicaStore + Clone, T: HostTransport + Clone> {
    identity: DeviceIdentity,
    replica: R,
    hosts: Arc<RwLock<BTreeMap<String, PoolHostEntry<R, T>>>>,
    event_tx: broadcast::Sender<Vec<EventEnvelope>>,
}

impl<R: ClientReplicaStore + Clone, T: HostTransport + Clone> Drop
    for MultiHostConnectionPool<R, T>
{
    fn drop(&mut self) {
        if let Ok(mut guard) = self.hosts.try_write() {
            for (_, entry) in guard.iter_mut() {
                entry.pump_handle.abort();
            }
            guard.clear();
        }
    }
}

impl<R: ClientReplicaStore + Clone, T: HostTransport + Clone> MultiHostConnectionPool<R, T> {
    pub fn new(identity: DeviceIdentity, replica: R) -> Self {
        let (event_tx, _) = broadcast::channel(POOL_EVENT_CHANNEL_CAPACITY);
        Self {
            identity,
            replica,
            hosts: Arc::new(RwLock::new(BTreeMap::new())),
            event_tx,
        }
    }

    pub fn replica(&self) -> &R {
        &self.replica
    }

    /// Subscribes to the merged multi-Host event stream (`subscribeEvents('*')` equivalent).
    /// Every `EventEnvelope` carries its authoritative `(host_id, event_seq)`.
    pub fn subscribe_all_events(&self) -> broadcast::Receiver<Vec<EventEnvelope>> {
        self.event_tx.subscribe()
    }

    /// Attaches a paired Host with its own isolated `HostTransport` and background ingestion task.
    /// Re-attaching an existing `host_id` cleanly aborts the prior pump task before starting the new one.
    pub async fn attach_host(
        &self,
        host_id: impl Into<String>,
        host_alias: impl Into<String>,
        os_kind: impl Into<String>,
        transport: T,
        now_ms: i64,
    ) -> Result<(), AppError> {
        let host_id = host_id.into();
        let host_alias = host_alias.into();
        let os_kind = os_kind.into();

        let controller = Arc::new(DesktopConnectionController::new(
            host_id.clone(),
            host_alias.clone(),
            self.identity.clone(),
            self.replica.clone(),
            transport.clone(),
        ));

        let snap = controller.current_snapshot();
        let cursor = self
            .replica
            .get_sync_cursor(&host_id)
            .await
            .unwrap_or(snap.last_event_seq);
        let authorized_device_count = resolve_authorized_device_count(&self.replica, &host_id).await;
        let initial_summary = HostSummary {
            host_id: host_id.clone(),
            alias: host_alias.clone(),
            os_kind: os_kind.clone(),
            online: snap.phase == ConnectionPhase::Ready,
            rtt_ms: snap.rtt_us.map(|u| u.div_ceil(1_000)),
            route_tier: route_tier_label(snap.route_tier),
            last_event_seq: cursor.max(snap.last_event_seq),
            authorized_device_count,
        };
        self.replica
            .upsert_host_summary(initial_summary, now_ms)
            .await
            .map_err(|e| e.to_app_error(Some(host_alias.clone())))?;

        let pump_host_id = host_id.clone();
        let pump_alias = host_alias.clone();
        let pump_os = os_kind.clone();
        let pump_replica = self.replica.clone();
        let pump_transport = transport;
        let pump_tx = self.event_tx.clone();

        let pump_handle = tokio::spawn(async move {
            let since_seq = pump_replica.get_sync_cursor(&pump_host_id).await.unwrap_or(0);
            let mut route_rx = pump_transport.watch_route_state();
            let mut stream_opt = pump_transport.subscribe_events(since_seq).await.ok();

            loop {
                match stream_opt.as_mut() {
                    Some(stream) => {
                        tokio::select! {
                            maybe_ev = stream.recv() => {
                                let Some(first) = maybe_ev else {
                                    stream_opt = None;
                                    continue;
                                };
                                let mut batch = vec![first];
                                while let Ok(next_ev) = stream.try_recv() {
                                    batch.push(next_ev);
                                    if batch.len() >= 128 {
                                        break;
                                    }
                                }
                                // Strict `(host_id, event_seq)` isolation: ignore any mismatched envelope.
                                batch.retain(|e| e.host_id == pump_host_id);
                                if batch.is_empty() {
                                    continue;
                                }
                                if let Ok(new_cursor) = pump_replica
                                    .apply_replica_batch(&pump_host_id, batch.clone())
                                    .await
                                {
                                    let st = route_rx.borrow().clone();
                                    let device_count =
                                        resolve_authorized_device_count(&pump_replica, &pump_host_id)
                                            .await;
                                    let _ = pump_replica
                                        .upsert_host_summary(
                                            HostSummary {
                                                host_id: pump_host_id.clone(),
                                                alias: pump_alias.clone(),
                                                os_kind: pump_os.clone(),
                                                online: st.phase == ConnectionPhase::Ready,
                                                rtt_ms: st.rtt_us.map(|u| u.div_ceil(1_000)),
                                                route_tier: route_tier_label(st.route_tier),
                                                last_event_seq: new_cursor.max(st.last_event_seq),
                                                authorized_device_count: device_count,
                                            },
                                            batch.last().map(|e| e.ts_ms).unwrap_or(now_ms),
                                        )
                                        .await;
                                    let _ = pump_tx.send(batch);
                                }
                            }
                            changed = route_rx.changed() => {
                                if changed.is_err() {
                                    break;
                                }
                                let st = route_rx.borrow().clone();
                                let cur = pump_replica.get_sync_cursor(&pump_host_id).await.unwrap_or(st.last_event_seq);
                                let device_count =
                                    resolve_authorized_device_count(&pump_replica, &pump_host_id)
                                        .await;
                                let _ = pump_replica
                                    .upsert_host_summary(
                                        HostSummary {
                                            host_id: pump_host_id.clone(),
                                            alias: pump_alias.clone(),
                                            os_kind: pump_os.clone(),
                                            online: st.phase == ConnectionPhase::Ready,
                                            rtt_ms: st.rtt_us.map(|u| u.div_ceil(1_000)),
                                            route_tier: route_tier_label(st.route_tier),
                                            last_event_seq: cur.max(st.last_event_seq),
                                            authorized_device_count: device_count,
                                        },
                                        now_ms,
                                    )
                                    .await;
                            }
                        }
                    }
                    None => {
                        if route_rx.changed().await.is_err() {
                            break;
                        }
                        let st = route_rx.borrow().clone();
                        let cur = pump_replica
                            .get_sync_cursor(&pump_host_id)
                            .await
                            .unwrap_or(st.last_event_seq);
                        let device_count =
                            resolve_authorized_device_count(&pump_replica, &pump_host_id).await;
                        let _ = pump_replica
                            .upsert_host_summary(
                                HostSummary {
                                    host_id: pump_host_id.clone(),
                                    alias: pump_alias.clone(),
                                    os_kind: pump_os.clone(),
                                    online: st.phase == ConnectionPhase::Ready,
                                    rtt_ms: st.rtt_us.map(|u| u.div_ceil(1_000)),
                                    route_tier: route_tier_label(st.route_tier),
                                    last_event_seq: cur.max(st.last_event_seq),
                                    authorized_device_count: device_count,
                                },
                                now_ms,
                            )
                            .await;
                        if st.phase == ConnectionPhase::Ready
                            && let Ok(new_stream) = pump_transport.subscribe_events(cur).await
                        {
                            stream_opt = Some(new_stream);
                        }
                    }
                }
            }
        });

        let mut guard = self.hosts.write().await;
        if let Some(prev) = guard.insert(
            host_id,
            PoolHostEntry {
                host_alias,
                os_kind,
                controller,
                pump_handle,
            },
        ) {
            prev.pump_handle.abort();
        }
        Ok(())
    }

    /// Detaches a Host, stops its background pump task, and purges its local replica slice.
    pub async fn detach_host(&self, host_id: &str) -> Result<(), AppError> {
        let removed = {
            let mut guard = self.hosts.write().await;
            guard.remove(host_id)
        };
        if let Some(entry) = removed {
            entry.pump_handle.abort();
        }
        self.replica
            .remove_host(host_id)
            .await
            .map_err(|e| e.to_app_error(Some(host_id.to_owned())))
    }

    /// Shuts down all background per-Host ingestion tasks without deleting local replica data.
    pub async fn shutdown(&self) {
        let mut guard = self.hosts.write().await;
        for (_, entry) in guard.iter_mut() {
            entry.pump_handle.abort();
        }
        guard.clear();
    }

    /// Returns all paired Hosts with live transport overlay (`< 2 ms` local replica read).
    pub async fn list_hosts(&self) -> Result<Vec<HostSummary>, AppError> {
        let mut rows = self
            .replica
            .list_hosts()
            .await
            .map_err(|e| e.to_app_error(None))?;
        let guard = self.hosts.read().await;
        for host in &mut rows {
            if let Some(entry) = guard.get(&host.host_id) {
                let snap = entry.controller.current_snapshot();
                host.alias = entry.host_alias.clone();
                host.os_kind = entry.os_kind.clone();
                host.online = snap.phase == ConnectionPhase::Ready;
                host.rtt_ms = snap.rtt_us.map(|u| u.div_ceil(1_000));
                host.route_tier = route_tier_label(snap.route_tier);
                host.last_event_seq = host.last_event_seq.max(snap.last_event_seq);
            }
        }
        Ok(rows)
    }

    pub async fn get_connection_snapshot(&self, host_id: &str) -> Option<HostConnectionSnapshot> {
        let guard = self.hosts.read().await;
        guard
            .get(host_id)
            .map(|entry| entry.controller.current_snapshot())
    }

    pub async fn list_projects(&self, host_id: &str) -> Result<Vec<ProjectSummary>, AppError> {
        self.replica
            .list_projects(host_id)
            .await
            .map_err(|e| e.to_app_error(Some(host_id.to_owned())))
    }

    pub async fn list_tasks(
        &self,
        host_id: &str,
        project_id: Option<&str>,
    ) -> Result<Vec<TaskDetail>, AppError> {
        self.replica
            .list_tasks(host_id, project_id)
            .await
            .map_err(|e| e.to_app_error(Some(host_id.to_owned())))
    }

    pub async fn list_quotas(&self, host_id: &str) -> Result<Vec<QuotaSnapshotDto>, AppError> {
        self.replica
            .list_quotas(host_id)
            .await
            .map(|rows| rows.into_iter().map(QuotaSnapshotDto::from).collect())
            .map_err(|e| e.to_app_error(Some(host_id.to_owned())))
    }

    pub async fn list_pending_approvals(
        &self,
        host_id: &str,
    ) -> Result<Vec<PendingApprovalSummary>, AppError> {
        self.replica
            .list_pending_approvals(host_id)
            .await
            .map_err(|e| e.to_app_error(Some(host_id.to_owned())))
    }

    /// Strictly routes a write command to the single owning Host SSoT or its independent
    /// Sealed Offline Mailbox (`DG-3`). Never fans out a write across Hosts.
    pub async fn dispatch_command(
        &self,
        host_id: &str,
        command: ClientCommand,
        now_ms: i64,
    ) -> Result<CommandAck, AppError> {
        let controller = {
            let guard = self.hosts.read().await;
            guard.get(host_id).map(|e| Arc::clone(&e.controller))
        };
        let Some(controller) = controller else {
            return Err(AppError::from_code(
                ErrorCode::PairingHostUnreachable,
                Some(host_id.to_owned()),
                None,
            ));
        };
        controller.dispatch_command(command, now_ms).await
    }

    pub async fn revoke_offline_command(
        &self,
        host_id: &str,
        target_cmd_id: Uuid,
        now_ms: i64,
    ) -> Result<OfflineRevokeUiOutcome, AppError> {
        let controller = {
            let guard = self.hosts.read().await;
            guard.get(host_id).map(|e| Arc::clone(&e.controller))
        };
        let Some(controller) = controller else {
            return Err(AppError::from_code(
                ErrorCode::PairingHostUnreachable,
                Some(host_id.to_owned()),
                None,
            ));
        };
        controller.revoke_offline_command(target_cmd_id, now_ms).await
    }

    /// Synthesizes the read-only cross-Host Unified Pending Inbox strictly from local
    /// `ClientReplicaStore` (`DG-3`, `S-29` §一 #2 & §五), sorted deterministically by
    /// `(urgency_rank, created_at_ms, host_id, item_id)`.
    pub async fn list_unified_inbox(
        &self,
        host_filter: Option<&str>,
        now_ms: i64,
    ) -> Result<Vec<UnifiedInboxItem>, AppError> {
        let hosts = self.list_hosts().await?;
        let mut items: Vec<UnifiedInboxItem> = Vec::new();

        for host in hosts {
            if let Some(filter) = host_filter
                && host.host_id != filter
            {
                continue;
            }

            let tasks = self
                .replica
                .list_tasks(&host.host_id, None)
                .await
                .map_err(|e| e.to_app_error(Some(host.alias.clone())))?;
            let task_map: HashMap<&str, &TaskDetail> =
                tasks.iter().map(|t| (t.task_id.as_str(), t)).collect();

            // 1. Pending tool approvals from `replica_approvals`
            let approvals = self
                .replica
                .list_pending_approvals(&host.host_id)
                .await
                .map_err(|e| e.to_app_error(Some(host.alias.clone())))?;
            for appr in approvals {
                let task_opt = task_map.get(appr.task_id.as_str()).copied();
                if task_opt.is_some_and(|t| is_terminal_task(t.status) || t.archived_at_ms.is_some())
                {
                    continue;
                }
                let muted = task_opt
                    .is_some_and(|t| is_muted_until_active(t.muted_until_ms, now_ms));
                let project_id = task_opt
                    .map(|t| t.project_id.clone())
                    .unwrap_or_default();
                let task_title = task_opt
                    .map(|t| t.title.clone())
                    .unwrap_or_else(|| appr.task_id.clone());
                items.push(UnifiedInboxItem {
                    item_id: format!("{}:approval:{}", host.host_id, appr.approval_id),
                    host_id: host.host_id.clone(),
                    host_alias: host.alias.clone(),
                    project_id,
                    task_id: appr.task_id.clone(),
                    task_title,
                    kind: UnifiedInboxKind::Approval,
                    urgency_rank: urgency_rank_for_inbox_kind(UnifiedInboxKind::Approval),
                    summary: compact_approval_summary(&appr.tool_name, &appr.input_json),
                    muted,
                    created_at_ms: appr.created_at_ms,
                    approval_id: Some(appr.approval_id),
                    plan_id: None,
                    proposal_id: None,
                    asset_blake3_hex: None,
                    escalation_id: None,
                });
            }

            // 2–5. Task-projected escalations, DAG plans, AGENTS.md sync proposals & pending design assets
            for task in &tasks {
                if is_terminal_task(task.status) || task.archived_at_ms.is_some() {
                    continue;
                }
                let muted = is_muted_until_active(task.muted_until_ms, now_ms);

                // Supervisor escalation (`urgency_rank = 0`)
                if let Some(esc) = task
                    .team_topology
                    .as_deref()
                    .and_then(|topo| topo.supervisor.as_ref())
                    .and_then(|sup| sup.active_escalation.as_ref())
                    && !esc.acknowledged
                {
                    items.push(UnifiedInboxItem {
                        item_id: format!("{}:escalation:{}", host.host_id, esc.escalation_id),
                        host_id: host.host_id.clone(),
                        host_alias: host.alias.clone(),
                        project_id: task.project_id.clone(),
                        task_id: task.task_id.clone(),
                        task_title: task.title.clone(),
                        kind: UnifiedInboxKind::SupervisorEscalation,
                        urgency_rank: urgency_rank_for_inbox_kind(
                            UnifiedInboxKind::SupervisorEscalation,
                        ),
                        summary: esc.summary.clone(),
                        muted,
                        created_at_ms: esc.created_at_ms,
                        approval_id: None,
                        plan_id: None,
                        proposal_id: None,
                        asset_blake3_hex: None,
                        escalation_id: Some(esc.escalation_id.clone()),
                    });
                }

                // Pending DAG plan (`urgency_rank = 2`)
                if let Some(plan) = task.active_plan.as_deref()
                    && plan.status == PlanDecisionStatus::PendingApproval
                {
                    let summary = plan
                        .summary
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| format!("{} 步 DAG 执行计划待确认", plan.steps.len()));
                    items.push(UnifiedInboxItem {
                        item_id: format!("{}:plan:{}", host.host_id, plan.plan_id),
                        host_id: host.host_id.clone(),
                        host_alias: host.alias.clone(),
                        project_id: task.project_id.clone(),
                        task_id: task.task_id.clone(),
                        task_title: task.title.clone(),
                        kind: UnifiedInboxKind::Plan,
                        urgency_rank: urgency_rank_for_inbox_kind(UnifiedInboxKind::Plan),
                        summary,
                        muted,
                        created_at_ms: plan.created_at_ms,
                        approval_id: None,
                        plan_id: Some(plan.plan_id.clone()),
                        proposal_id: None,
                        asset_blake3_hex: None,
                        escalation_id: None,
                    });
                }

                // Pending AGENTS.md sync proposals (`urgency_rank = 3`)
                if let Some(topo) = task.team_topology.as_deref() {
                    for proposal in &topo.agents_md_proposals {
                        if proposal.status != PlanDecisionStatus::PendingApproval {
                            continue;
                        }
                        items.push(UnifiedInboxItem {
                            item_id: format!(
                                "{}:agents_md:{}",
                                host.host_id, proposal.proposal_id
                            ),
                            host_id: host.host_id.clone(),
                            host_alias: host.alias.clone(),
                            project_id: task.project_id.clone(),
                            task_id: task.task_id.clone(),
                            task_title: task.title.clone(),
                            kind: UnifiedInboxKind::AgentsMdSync,
                            urgency_rank: urgency_rank_for_inbox_kind(
                                UnifiedInboxKind::AgentsMdSync,
                            ),
                            summary: proposal.rationale.clone(),
                            muted,
                            created_at_ms: proposal.created_at_ms,
                            approval_id: None,
                            plan_id: None,
                            proposal_id: Some(proposal.proposal_id.clone()),
                            asset_blake3_hex: None,
                            escalation_id: None,
                        });
                    }
                }

                // Pending design assets (`urgency_rank = 4`)
                let assets = self
                    .replica
                    .list_task_assets(&host.host_id, &task.task_id)
                    .await
                    .map_err(|e| e.to_app_error(Some(host.alias.clone())))?;
                for asset in assets {
                    if asset.state != AssetState::Pending {
                        continue;
                    }
                    let summary = asset
                        .prompt
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| {
                            format!("{}×{} 视觉设计稿待采用", asset.width, asset.height)
                        });
                    items.push(UnifiedInboxItem {
                        item_id: format!("{}:asset:{}", host.host_id, asset.blake3_hex),
                        host_id: host.host_id.clone(),
                        host_alias: host.alias.clone(),
                        project_id: task.project_id.clone(),
                        task_id: task.task_id.clone(),
                        task_title: task.title.clone(),
                        kind: UnifiedInboxKind::DesignAsset,
                        urgency_rank: urgency_rank_for_inbox_kind(UnifiedInboxKind::DesignAsset),
                        summary,
                        muted,
                        created_at_ms: asset.created_at_ms,
                        approval_id: None,
                        plan_id: None,
                        proposal_id: None,
                        asset_blake3_hex: Some(asset.blake3_hex),
                        escalation_id: None,
                    });
                }
            }
        }

        items.sort_by(|a, b| {
            a.urgency_rank
                .cmp(&b.urgency_rank)
                .then_with(|| a.created_at_ms.cmp(&b.created_at_ms))
                .then_with(|| a.host_id.cmp(&b.host_id))
                .then_with(|| a.item_id.cmp(&b.item_id))
        });

        Ok(items)
    }

    /// Synthesizes the live desktop system tray badge state across all paired Hosts (`S-31` §五).
    pub async fn compute_tray_badge_state(
        &self,
        now_ms: i64,
    ) -> Result<NativeTrayBadgeState, AppError> {
        let hosts = self.list_hosts().await?;
        let inbox_items = self.list_unified_inbox(None, now_ms).await?;

        let controllers: Vec<(String, Arc<DesktopConnectionController<R, T>>)> = {
            let guard = self.hosts.read().await;
            guard
                .iter()
                .map(|(id, entry)| (id.clone(), Arc::clone(&entry.controller)))
                .collect()
        };
        let mut snapshots_by_host: HashMap<String, HostConnectionSnapshot> =
            HashMap::with_capacity(controllers.len());
        for (host_id, controller) in controllers {
            snapshots_by_host.insert(host_id, controller.current_snapshot());
        }

        Ok(synthesize_native_tray_badge_state(
            &hosts,
            &snapshots_by_host,
            &inbox_items,
        ))
    }

    /// Desktop local replica global search (`FD-1` §1.3 & `S-31` §一 #1):
    /// - Queries `client-replica.db` async `replica_events_fts` (`>= 3` chars) or recent
    ///   `5,000`-row `LIKE` (`< 3` chars) via `ClientReplicaStore::search_events`.
    /// - Supplements matching task & project titles (capped to `limit`) when space remains so
    ///   short/title queries find matching tasks even before long message history accrues.
    pub async fn search_global(
        &self,
        query: &str,
        host_filter: Option<&str>,
        limit: u32,
    ) -> Result<(Vec<SearchHit>, bool), AppError> {
        let trimmed = query.trim();
        if trimmed.is_empty() || limit == 0 {
            return Ok((Vec::new(), false));
        }
        let max_hits = limit as usize;

        let mut hits = self
            .replica
            .search_events(trimmed, host_filter, None, limit)
            .await
            .map_err(|e| e.to_app_error(host_filter.map(str::to_owned)))?;

        if hits.len() < max_hits {
            let needle = trimmed.to_lowercase();
            let hosts = self.list_hosts().await?;
            let existing_task_ids: std::collections::HashSet<(String, String)> = hits
                .iter()
                .filter_map(|h| h.task_id.as_ref().map(|t| (h.host_id.clone(), t.clone())))
                .collect();

            'outer: for host in hosts {
                if let Some(filter) = host_filter
                    && host.host_id != filter
                {
                    continue;
                }

                let tasks = self
                    .replica
                    .list_tasks(&host.host_id, None)
                    .await
                    .map_err(|e| e.to_app_error(Some(host.alias.clone())))?;
                for task in tasks {
                    if hits.len() >= max_hits {
                        break 'outer;
                    }
                    if existing_task_ids.contains(&(host.host_id.clone(), task.task_id.clone())) {
                        continue;
                    }
                    let branch_matches = task
                        .branch_name
                        .as_deref()
                        .is_some_and(|b| b.to_lowercase().contains(&needle));
                    if task.title.to_lowercase().contains(&needle) || branch_matches {
                        let raw_snippet = match task.branch_name.as_deref() {
                            Some(branch) => format!("{} · {}", task.title, branch),
                            None => task.title.clone(),
                        };
                        hits.push(SearchHit {
                            host_id: host.host_id.clone(),
                            event_seq: 0,
                            project_id: Some(task.project_id.clone()),
                            task_id: Some(task.task_id.clone()),
                            kind: "task_title".to_owned(),
                            ts_ms: task.updated_at_ms,
                            snippet: build_matched_snippet(&raw_snippet, trimmed, 140),
                            task_title: Some(task.title.clone()),
                            host_alias: Some(host.alias.clone()),
                        });
                    }
                }

                let projects = self
                    .replica
                    .list_projects(&host.host_id)
                    .await
                    .map_err(|e| e.to_app_error(Some(host.alias.clone())))?;
                for project in projects {
                    if hits.len() >= max_hits {
                        break 'outer;
                    }
                    if project.name.to_lowercase().contains(&needle)
                        || project.repo_path.to_lowercase().contains(&needle)
                    {
                        let raw_snippet = format!("{} · {}", project.name, project.repo_path);
                        hits.push(SearchHit {
                            host_id: host.host_id.clone(),
                            event_seq: 0,
                            project_id: Some(project.project_id.clone()),
                            task_id: None,
                            kind: "project_title".to_owned(),
                            ts_ms: project.created_at_ms,
                            snippet: build_matched_snippet(&raw_snippet, trimmed, 140),
                            task_title: Some(project.name.clone()),
                            host_alias: Some(host.alias.clone()),
                        });
                    }
                }
            }
        }

        hits.truncate(max_hits);
        Ok((hits, false))
    }
}
