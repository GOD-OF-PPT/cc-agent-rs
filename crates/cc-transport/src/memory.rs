//! Deterministic in-memory `HostTransport` fake adapter for unit & controller testing (`CS-08`).

use crate::error::TransportError;
use crate::types::{CommandAck, EventStream, HostTransport, RouteState};
use cc_protocol::{
    ClientCommand, ClientCommandEnvelope, ConnectionPhase, EventEnvelope, HostCapabilities,
    RELAY_MAILBOX_QUOTA_BYTES, RouteTier,
};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::{Mutex, mpsc, watch};
use uuid::Uuid;

#[derive(Default)]
struct InMemoryInner {
    events: Vec<EventEnvelope>,
    subscribers: Vec<mpsc::UnboundedSender<EventEnvelope>>,
    offline_queue: HashMap<Uuid, u64>,
    consumed_ids: Vec<Uuid>,
    next_seq: u64,
}

/// Deterministic in-memory `HostTransport` Seam adapter (`CS-08`).
#[derive(Clone)]
pub struct InMemoryTransport {
    inner: Arc<Mutex<InMemoryInner>>,
    route_tx: Arc<watch::Sender<RouteState>>,
}

impl InMemoryTransport {
    pub fn new(host_id: impl Into<String>, host_alias: impl Into<String>) -> Self {
        let mut state = RouteState::initial(host_id, host_alias);
        state.phase = ConnectionPhase::Ready;
        state.route_tier = RouteTier::Tier0Ipc;
        state.rtt_us = Some(100);
        state.relay_reachable = true;
        let (route_tx, _) = watch::channel(state);
        Self {
            inner: Arc::new(Mutex::new(InMemoryInner::default())),
            route_tx: Arc::new(route_tx),
        }
    }

    pub fn set_route(&self, phase: ConnectionPhase, tier: RouteTier, rtt_us: Option<u32>) {
        self.route_tx.send_modify(|s| {
            s.phase = phase;
            s.route_tier = tier;
            s.rtt_us = rtt_us;
            if tier != RouteTier::Tier1LanQuic {
                s.lan_transport_kind = None;
            }
            if phase == ConnectionPhase::Ready {
                s.status_error = None;
            }
        });
    }

    pub fn set_lan_transport(&self, kind: Option<String>, offloaded_bytes: u64) {
        self.route_tx.send_modify(|s| {
            s.lan_transport_kind = kind;
            s.relay_bytes_offloaded = offloaded_bytes;
        });
    }

    pub fn set_capabilities(
        &self,
        capabilities: HostCapabilities,
        client_major: u8,
        client_minor: u8,
    ) {
        self.route_tx.send_modify(|s| {
            s.client_protocol_major = client_major;
            s.client_protocol_minor = client_minor;
            s.capabilities = capabilities.clone();
            if capabilities.protocol_major != client_major {
                s.phase = ConnectionPhase::IncompatibleMajor;
                s.route_tier = RouteTier::Offline;
                s.rtt_us = None;
                s.status_error = Some(
                    TransportError::MajorMismatch {
                        client_major,
                        client_minor,
                        host_major: capabilities.protocol_major,
                        host_minor: capabilities.protocol_minor,
                    }
                    .to_app_error(Some(s.host_alias.clone())),
                );
            }
        });
    }

    pub async fn mark_offline_command_consumed_by_host(&self, cmd_id: Uuid) {
        let mut inner = self.inner.lock().await;
        if let Some(bytes) = inner.offline_queue.remove(&cmd_id) {
            inner.consumed_ids.push(cmd_id);
            self.route_tx.send_modify(|s| {
                s.offline_queued_count = inner.offline_queue.len() as u32;
                s.offline_used_bytes = s.offline_used_bytes.saturating_sub(bytes);
            });
        }
    }

    pub async fn push_host_event(&self, ev: EventEnvelope) {
        let seq = ev.event_seq;
        let mut inner = self.inner.lock().await;
        inner.next_seq = inner.next_seq.max(seq);
        inner.events.push(ev.clone());
        inner.subscribers.retain(|tx| tx.send(ev.clone()).is_ok());
        self.route_tx.send_modify(|s| {
            s.last_event_seq = s.last_event_seq.max(seq);
        });
    }
}

impl HostTransport for InMemoryTransport {
    async fn send_command(
        &self,
        env: ClientCommandEnvelope,
    ) -> Result<CommandAck, TransportError> {
        let state = self.route_tx.borrow().clone();
        if state.phase == ConnectionPhase::IncompatibleMajor {
            return Err(TransportError::MajorMismatch {
                client_major: state.client_protocol_major,
                client_minor: state.client_protocol_minor,
                host_major: state.capabilities.protocol_major,
                host_minor: state.capabilities.protocol_minor,
            });
        }

        if let ClientCommand::RevokeOfflineCommand { target_cmd_id } = env.command {
            let mut inner = self.inner.lock().await;
            if let Some(freed) = inner.offline_queue.remove(&target_cmd_id) {
                let count = inner.offline_queue.len() as u32;
                self.route_tx.send_modify(|s| {
                    s.offline_queued_count = count;
                    s.offline_used_bytes = s.offline_used_bytes.saturating_sub(freed);
                });
                return Ok(CommandAck {
                    client_cmd_id: env.client_cmd_id,
                    queued_offline: false,
                    result_seq: None,
                    already_consumed: false,
                });
            }
            return Ok(CommandAck {
                client_cmd_id: env.client_cmd_id,
                queued_offline: false,
                result_seq: None,
                already_consumed: true,
            });
        }

        if state.route_tier == RouteTier::Offline {
            let approx_bytes = rmp_serde::to_vec_named(&env)
                .map(|b| b.len() as u64 + 64)
                .unwrap_or(256);
            let mut inner = self.inner.lock().await;
            let used: u64 = inner.offline_queue.values().copied().sum();
            if used.saturating_add(approx_bytes) > RELAY_MAILBOX_QUOTA_BYTES {
                return Err(TransportError::MailboxQuotaExceeded);
            }
            inner.offline_queue.insert(env.client_cmd_id, approx_bytes);
            let count = inner.offline_queue.len() as u32;
            let new_used = used.saturating_add(approx_bytes);
            self.route_tx.send_modify(|s| {
                s.offline_queued_count = count;
                s.offline_used_bytes = new_used;
            });
            return Ok(CommandAck {
                client_cmd_id: env.client_cmd_id,
                queued_offline: true,
                result_seq: None,
                already_consumed: false,
            });
        }

        let mut inner = self.inner.lock().await;
        inner.next_seq = inner.next_seq.saturating_add(1);
        let seq = inner.next_seq;
        self.route_tx.send_modify(|s| {
            s.last_event_seq = s.last_event_seq.max(seq);
        });
        Ok(CommandAck {
            client_cmd_id: env.client_cmd_id,
            queued_offline: false,
            result_seq: Some(seq),
            already_consumed: false,
        })
    }

    async fn subscribe_events(&self, since_seq: u64) -> Result<EventStream, TransportError> {
        let (tx, rx) = mpsc::unbounded_channel();
        let mut inner = self.inner.lock().await;
        for ev in inner.events.iter().filter(|e| e.event_seq > since_seq) {
            let _ = tx.send(ev.clone());
        }
        inner.subscribers.push(tx);
        Ok(rx)
    }

    fn watch_route_state(&self) -> watch::Receiver<RouteState> {
        self.route_tx.subscribe()
    }

    async fn reconnect_now(&self) -> Result<RouteState, TransportError> {
        let current = self.route_tx.borrow().clone();
        if current.phase == ConnectionPhase::IncompatibleMajor {
            return Err(TransportError::MajorMismatch {
                client_major: current.client_protocol_major,
                client_minor: current.client_protocol_minor,
                host_major: current.capabilities.protocol_major,
                host_minor: current.capabilities.protocol_minor,
            });
        }
        Ok(current)
    }
}
