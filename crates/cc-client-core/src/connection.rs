//! Desktop Client connection, version-skew capability gating, offline mailbox revoke race
//! with `event_seq` catch-up, and skipped-draft recovery controller (`S-05` / `FD-6` §6.2 & §6.3).

use cc_crypto::DeviceIdentity;
use cc_db::ClientReplicaStore;
use cc_protocol::{
    AppError, ClientCommand, ClientCommandEnvelope, DomainEvent, EventEnvelope, HostCapabilities,
    HostConnectionSnapshot, OfflineSkippedNotice, PendingApprovalSummary, ProjectSummary,
    QuotaSnapshotDto, TaskDetail,
};
use cc_transport::{CommandAck, HostTransport, TransportError};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OfflineRevokeUiOutcome {
    Removed,
    AlreadyConsumedByHost {
        message: String,
        synced_event_seq: u64,
    },
}

/// Evaluates `HostCapabilities` minor-version lag so UI can hide unsupported entries cleanly
/// (`FD-6` §6.3, `S-05` §2 row 7, & `S-32` §五 unlocking `supports_str0m_lan`).
pub fn list_pending_upgrade_capabilities(caps: &HostCapabilities) -> Vec<&'static str> {
    let mut pending = Vec::new();
    if !caps.supports_turn_rollback {
        pending.push("Turn 单轮快照回滚");
    }
    if !caps.supports_remote_clone {
        pending.push("远程 Git URL 流式 Clone");
    }
    if !caps.supports_rmcp_team {
        pending.push("本地 rmcp 5 角色团队编排");
    }
    if !caps.supports_str0m_lan {
        pending.push("str0m WebRTC 局域网直连");
    }
    pending
}

/// Desktop client connection & offline mailbox coordinator over `HostTransport` + `ClientReplicaStore`.
pub struct DesktopConnectionController<R: ClientReplicaStore, T: HostTransport> {
    host_id: String,
    host_alias: String,
    identity: DeviceIdentity,
    replica: R,
    transport: T,
}

impl<R: ClientReplicaStore, T: HostTransport> DesktopConnectionController<R, T> {
    pub fn new(
        host_id: impl Into<String>,
        host_alias: impl Into<String>,
        identity: DeviceIdentity,
        replica: R,
        transport: T,
    ) -> Self {
        Self {
            host_id: host_id.into(),
            host_alias: host_alias.into(),
            identity,
            replica,
            transport,
        }
    }

    pub fn replica(&self) -> &R {
        &self.replica
    }

    /// Reads the host's projected `ProjectSummary` list from the local `ClientReplicaStore` (`S-08`).
    pub async fn list_projects(&self) -> Result<Vec<ProjectSummary>, AppError> {
        self.replica
            .list_projects(&self.host_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_alias.clone())))
    }

    /// Reads the host's projected `TaskDetail` list from the local `ClientReplicaStore` (`S-09`).
    pub async fn list_tasks(
        &self,
        project_id: Option<&str>,
    ) -> Result<Vec<TaskDetail>, AppError> {
        self.replica
            .list_tasks(&self.host_id, project_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_alias.clone())))
    }

    /// Reads a single projected `TaskDetail` from the local `ClientReplicaStore` (`S-09`).
    pub async fn get_task(&self, task_id: &str) -> Result<Option<TaskDetail>, AppError> {
        self.replica
            .get_task(&self.host_id, task_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_alias.clone())))
    }

    /// Reads projected per-`(Harness, Channel)` subscription quotas from `replica_quotas` (`S-20`).
    pub async fn list_quotas(&self) -> Result<Vec<QuotaSnapshotDto>, AppError> {
        self.replica
            .list_quotas(&self.host_id)
            .await
            .map(|rows| rows.into_iter().map(QuotaSnapshotDto::from).collect())
            .map_err(|e| e.to_app_error(Some(self.host_alias.clone())))
    }

    /// Reads pending tool approvals from `replica_approvals` enriched with `replica_events` (`S-29` §五).
    pub async fn list_pending_approvals(&self) -> Result<Vec<PendingApprovalSummary>, AppError> {
        self.replica
            .list_pending_approvals(&self.host_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_alias.clone())))
    }

    pub fn current_snapshot(&self) -> HostConnectionSnapshot {
        self.transport.watch_route_state().borrow().to_snapshot()
    }

    pub async fn reconnect_now(&self) -> Result<HostConnectionSnapshot, AppError> {
        self.transport
            .reconnect_now()
            .await
            .map(|s| s.to_snapshot())
            .map_err(|e| e.to_app_error(Some(self.host_alias.clone())))
    }

    pub async fn dispatch_command(
        &self,
        command: ClientCommand,
        now_ms: i64,
    ) -> Result<CommandAck, AppError> {
        let mut env = ClientCommandEnvelope {
            client_cmd_id: Uuid::now_v7(),
            host_id: self.host_id.clone(),
            client_pubkey_hex: self.identity.ed25519_pubkey_hex(),
            issued_at_ms: now_ms,
            command,
            ed25519_sig_hex: None,
        };
        self.identity
            .sign_command_envelope(&mut env)
            .map_err(|e| e.to_app_error(Some(self.host_alias.clone())))?;
        self.transport
            .send_command(env)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_alias.clone())))
    }

    /// Synchronizes any newly produced Host events since the local replica cursor (`S-05` §4.2).
    pub async fn catchup_event_seq(&self) -> u64 {
        let local_cursor = self.replica.get_sync_cursor(&self.host_id).await.unwrap_or(0);
        let _ = self.transport.reconnect_now().await;
        if let Ok(mut rx) = self.transport.subscribe_events(local_cursor).await {
            let mut batch = Vec::new();
            while let Ok(ev) = rx.try_recv() {
                batch.push(ev);
            }
            if !batch.is_empty()
                && let Ok(applied_cursor) =
                    self.replica.apply_replica_batch(&self.host_id, batch).await
            {
                return applied_cursor;
            }
        }
        self.replica
            .get_sync_cursor(&self.host_id)
            .await
            .unwrap_or(local_cursor)
            .max(self.current_snapshot().last_event_seq)
    }

    /// Dispatches `RevokeOfflineCommand`, gracefully turning `ALREADY_CONSUMED` into a calm
    /// non-error outcome while synchronously catching up `event_seq` (`S-05` §3 & §4.2 L69).
    pub async fn revoke_offline_command(
        &self,
        target_cmd_id: Uuid,
        now_ms: i64,
    ) -> Result<OfflineRevokeUiOutcome, AppError> {
        let mut env = ClientCommandEnvelope {
            client_cmd_id: Uuid::now_v7(),
            host_id: self.host_id.clone(),
            client_pubkey_hex: self.identity.ed25519_pubkey_hex(),
            issued_at_ms: now_ms,
            command: ClientCommand::RevokeOfflineCommand { target_cmd_id },
            ed25519_sig_hex: None,
        };
        self.identity
            .sign_command_envelope(&mut env)
            .map_err(|e| e.to_app_error(Some(self.host_alias.clone())))?;

        match self.transport.send_command(env).await {
            Ok(ack) if ack.already_consumed => {
                let synced_event_seq = self.catchup_event_seq().await;
                Ok(OfflineRevokeUiOutcome::AlreadyConsumedByHost {
                    message: "宿主机已上线接收执行".to_owned(),
                    synced_event_seq,
                })
            }
            Ok(_) => Ok(OfflineRevokeUiOutcome::Removed),
            Err(TransportError::OfflineCmdAlreadyConsumed) => {
                let synced_event_seq = self.catchup_event_seq().await;
                Ok(OfflineRevokeUiOutcome::AlreadyConsumedByHost {
                    message: "宿主机已上线接收执行".to_owned(),
                    synced_event_seq,
                })
            }
            Err(err) => Err(err.to_app_error(Some(self.host_alias.clone()))),
        }
    }

    /// Extracts recoverable `OfflineSkippedNotice` records from an incoming event batch.
    pub fn extract_skipped_notices(&self, events: &[EventEnvelope]) -> Vec<OfflineSkippedNotice> {
        events
            .iter()
            .filter_map(|env| match &env.event {
                DomainEvent::OfflineCommandSkipped {
                    client_cmd_id,
                    reason,
                    restored_draft,
                } => Some(OfflineSkippedNotice {
                    host_id: env.host_id.clone(),
                    host_alias: self.host_alias.clone(),
                    client_cmd_id: client_cmd_id.to_string(),
                    reason: *reason,
                    restored_draft: restored_draft.clone(),
                    ts_ms: env.ts_ms,
                }),
                _ => None,
            })
            .collect()
    }
}
