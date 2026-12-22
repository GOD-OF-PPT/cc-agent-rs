//! Minimal deterministic Task Event Pump (`S-06` / `M0` end-to-end stream loop).
//!
//! Bridges incoming `ClientCommandEnvelope` (`SendTurn` / `SteerTurn` / `InterruptTask`)
//! through `HostStore::commit_idempotent` (`cmd_dedup_log` + monotonic `event_seq` WAL)
//! into `HarnessAdapter::run_turn`, scrubbing all outbound strings via `SecretRedactor`
//! and broadcasting monotonic `EventEnvelope` batches to every connected client.

use cc_adapters::{AdapterCancelToken, HarnessAdapter, MidTurnSteerSignal, TurnOutcome, TurnSpec};
use cc_crypto::SecretRedactor;
use cc_db::{CommitOutcome, HostMutation, HostStore, NewHostEvent};
use cc_protocol::{
    AppError, ClientCommand, ClientCommandEnvelope, DomainEvent, EffortLevel, ErrorCode,
    EventEnvelope, ExecutorTriple, OfflineSkipReason, PermissionLevel, RoleSlot,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::{Mutex, broadcast, mpsc};
use uuid::Uuid;

/// Outcome of handling a stream control command (`SendTurn` / `SteerTurn` / `InterruptTask`).
#[derive(Debug, Clone, PartialEq)]
pub enum StreamCommandOutcome {
    TurnStarted {
        turn_seq: u32,
        event_seq: u64,
    },
    DuplicateIgnored {
        result_seq: u64,
    },
    SkippedStale {
        event_seq: u64,
        reason: OfflineSkipReason,
    },
    Steered {
        turn_seq: u32,
    },
    Interrupted {
        turn_seq: u32,
    },
}

struct ActiveTurnHandle {
    turn_seq: u32,
    steer_tx: mpsc::Sender<MidTurnSteerSignal>,
    cancel: AdapterCancelToken,
}

#[derive(Default)]
struct TaskPumpState {
    last_turn_seq: u32,
    active: Option<ActiveTurnHandle>,
}

/// Minimal per-Host task event pump used in `S-06` (`M0`) and extended into `TaskSupervisorActor` in `M1`.
pub struct MinimalTaskStreamPump<S: HostStore, A: HarnessAdapter> {
    host_id: String,
    default_triple: ExecutorTriple,
    store: Arc<S>,
    adapter: Arc<A>,
    redactor: Arc<SecretRedactor>,
    tasks: Arc<Mutex<HashMap<String, TaskPumpState>>>,
    broadcast_tx: broadcast::Sender<EventEnvelope>,
}

impl<S: HostStore, A: HarnessAdapter> MinimalTaskStreamPump<S, A> {
    pub fn new(
        host_id: impl Into<String>,
        store: Arc<S>,
        adapter: Arc<A>,
    ) -> Self {
        let default_triple = ExecutorTriple {
            harness: adapter.kind(),
            model_id: "gpt-5.4".to_owned(),
            effort: EffortLevel::High,
        };
        let (broadcast_tx, _) = broadcast::channel(1024);
        Self {
            host_id: host_id.into(),
            default_triple,
            store,
            adapter,
            redactor: Arc::new(SecretRedactor::new()),
            tasks: Arc::new(Mutex::new(HashMap::new())),
            broadcast_tx,
        }
    }

    pub fn with_default_triple(mut self, triple: ExecutorTriple) -> Self {
        self.default_triple = triple;
        self
    }

    pub fn subscribe(&self) -> broadcast::Receiver<EventEnvelope> {
        self.broadcast_tx.subscribe()
    }

    pub fn store(&self) -> &Arc<S> {
        &self.store
    }

    pub async fn is_task_running(&self, task_id: &str) -> bool {
        let guard = self.tasks.lock().await;
        guard
            .get(task_id)
            .and_then(|s| s.active.as_ref())
            .is_some()
    }

    pub async fn last_turn_seq(&self, task_id: &str) -> u32 {
        let guard = self.tasks.lock().await;
        guard.get(task_id).map(|s| s.last_turn_seq).unwrap_or(0)
    }

    pub async fn handle_command(
        &self,
        env: ClientCommandEnvelope,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        match env.command {
            ClientCommand::SendTurn {
                task_id,
                prompt,
                mentions,
                asset_hashes,
                expected_last_turn_seq,
            } => {
                self.handle_send_turn(
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    task_id,
                    prompt,
                    mentions,
                    asset_hashes,
                    expected_last_turn_seq,
                    now_ms,
                )
                .await
            }
            ClientCommand::SteerTurn {
                task_id,
                text,
                force_preempt,
            } => self.handle_steer_turn(&task_id, text, force_preempt).await,
            ClientCommand::InterruptTask { task_id } => self.handle_interrupt_task(&task_id).await,
            _ => Err(AppError::from_code(
                ErrorCode::InternalError,
                Some(self.host_id.clone()),
                Some(self.default_triple.harness),
            )),
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn handle_send_turn(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: String,
        prompt: String,
        mentions: Vec<cc_protocol::ContextMention>,
        asset_hashes: Vec<String>,
        expected_last_turn_seq: Option<u32>,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        let redacted_prompt = self.redactor.redact_cow(&prompt).into_owned();
        let (steer_tx, steer_rx) = mpsc::channel::<MidTurnSteerSignal>(16);
        let cancel = AdapterCancelToken::new();

        // Atomically check stale causality (`FD-6` §6.2), prevent concurrent active-turn clobbering,
        // and reserve the active turn slot under one lock acquisition.
        let reservation = {
            let mut guard = self.tasks.lock().await;
            let entry = guard.entry(task_id.clone()).or_default();
            let current_seq = entry.last_turn_seq;
            let is_stale = expected_last_turn_seq
                .map(|expected| expected < current_seq)
                .unwrap_or(false);
            if is_stale {
                Err((true, current_seq))
            } else if entry.active.is_some() {
                Err((false, current_seq))
            } else {
                let next_turn_seq = current_seq + 1;
                entry.active = Some(ActiveTurnHandle {
                    turn_seq: next_turn_seq,
                    steer_tx,
                    cancel: cancel.clone(),
                });
                Ok(next_turn_seq)
            }
        };

        let next_turn_seq = match reservation {
            Ok(seq) => seq,
            Err((true, _)) => {
                let outcome = self
                    .store
                    .commit_idempotent(
                        cmd_id,
                        client_pubkey,
                        HostMutation::AppendEvent {
                            project_id: None,
                            task_id: Some(task_id.clone()),
                            session_id: None,
                            ts_ms: now_ms,
                            event: DomainEvent::OfflineCommandSkipped {
                                client_cmd_id: cmd_id,
                                reason: OfflineSkipReason::TurnSeqStale,
                                restored_draft: Some(redacted_prompt),
                            },
                        },
                    )
                    .await
                    .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;

                return match outcome {
                    CommitOutcome::Applied { envelope } => {
                        let event_seq = envelope.event_seq;
                        let _ = self.broadcast_tx.send(*envelope);
                        Ok(StreamCommandOutcome::SkippedStale {
                            event_seq,
                            reason: OfflineSkipReason::TurnSeqStale,
                        })
                    }
                    CommitOutcome::Duplicate { result_seq } => {
                        Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
                    }
                };
            }
            Err((false, _)) => {
                let mut err = AppError::from_code(
                    ErrorCode::TurnExecutionFailed,
                    Some(self.host_id.clone()),
                    Some(self.default_triple.harness),
                );
                err.summary = "当前任务仍在执行中，请使用插入引导或先中断当前轮次".to_owned();
                return Err(err);
            }
        };

        let triple = self.default_triple.clone();
        let session_id = format!("sess-{task_id}-t{next_turn_seq}");
        let commit_res = self
            .store
            .commit_idempotent(
                cmd_id,
                client_pubkey,
                HostMutation::AppendEvent {
                    project_id: None,
                    task_id: Some(task_id.clone()),
                    session_id: Some(session_id.clone()),
                    ts_ms: now_ms,
                    event: DomainEvent::TurnStarted {
                        turn_seq: next_turn_seq,
                        role: RoleSlot::Implementer,
                        triple: triple.clone(),
                        prompt: redacted_prompt.clone(),
                    },
                },
            )
            .await;

        let commit = match commit_res {
            Ok(outcome) => outcome,
            Err(db_err) => {
                // Roll back active reservation on WAL write error
                let mut guard = self.tasks.lock().await;
                if let Some(entry) = guard.get_mut(&task_id)
                    && entry.active.as_ref().map(|h| h.turn_seq) == Some(next_turn_seq)
                {
                    entry.active = None;
                }
                return Err(db_err.to_app_error(Some(self.host_id.clone())));
            }
        };

        let started_envelope = match commit {
            CommitOutcome::Duplicate { result_seq } => {
                let mut guard = self.tasks.lock().await;
                if let Some(entry) = guard.get_mut(&task_id)
                    && entry.active.as_ref().map(|h| h.turn_seq) == Some(next_turn_seq)
                {
                    entry.active = None;
                }
                return Ok(StreamCommandOutcome::DuplicateIgnored { result_seq });
            }
            CommitOutcome::Applied { envelope } => *envelope,
        };
        let started_seq = started_envelope.event_seq;

        {
            let mut guard = self.tasks.lock().await;
            if let Some(entry) = guard.get_mut(&task_id) {
                entry.last_turn_seq = next_turn_seq;
            }
        }

        let _ = self.broadcast_tx.send(started_envelope);

        let spec = TurnSpec {
            host_id: self.host_id.clone(),
            task_id: task_id.clone(),
            session_id: session_id.clone(),
            turn_seq: next_turn_seq,
            role: RoleSlot::Implementer,
            triple: triple.clone(),
            permission_level: PermissionLevel::Supervised,
            worktree_path: PathBuf::from("."),
            prompt: redacted_prompt,
            mentions,
            asset_hashes,
        };

        let store = Arc::clone(&self.store);
        let adapter = Arc::clone(&self.adapter);
        let redactor = Arc::clone(&self.redactor);
        let tasks = Arc::clone(&self.tasks);
        let broadcast_tx = self.broadcast_tx.clone();
        let host_id = self.host_id.clone();

        tokio::spawn(async move {
            let (event_tx, mut event_rx) = mpsc::channel::<DomainEvent>(128);
            let adapter_task = tokio::spawn({
                let adapter = Arc::clone(&adapter);
                let cancel = cancel.clone();
                let spec_clone = spec.clone();
                async move { adapter.run_turn(spec_clone, event_tx, steer_rx, cancel).await }
            });

            let mut ts_cursor = now_ms + 1;
            while let Some(mut domain_event) = event_rx.recv().await {
                redact_stream_event(&mut domain_event, &redactor);
                ts_cursor += 1;
                if let Ok(committed) = store
                    .append_system_events(vec![NewHostEvent {
                        project_id: None,
                        task_id: Some(task_id.clone()),
                        session_id: Some(session_id.clone()),
                        ts_ms: ts_cursor,
                        causality_cmd_id: Some(cmd_id),
                        event: domain_event,
                    }])
                    .await
                {
                    for env in committed {
                        let _ = broadcast_tx.send(env);
                    }
                }
            }

            let mut terminal_event = match adapter_task.await {
                Ok(Ok(TurnOutcome::Completed {
                    token_in,
                    token_out,
                    context_usage_pct,
                    duration_ms,
                })) => DomainEvent::TurnCompleted {
                    turn_seq: next_turn_seq,
                    token_in,
                    token_out,
                    context_usage_pct,
                    duration_ms,
                },
                Ok(Ok(TurnOutcome::Interrupted { duration_ms })) => DomainEvent::TurnCompleted {
                    turn_seq: next_turn_seq,
                    token_in: 0,
                    token_out: 0,
                    context_usage_pct: 0.0,
                    duration_ms,
                },
                Ok(Ok(TurnOutcome::Failed {
                    category,
                    error,
                    retryable,
                })) => DomainEvent::TurnFailed {
                    turn_seq: next_turn_seq,
                    category,
                    error,
                    retryable,
                },
                Ok(Err(adapter_err)) => DomainEvent::TurnFailed {
                    turn_seq: next_turn_seq,
                    category: cc_protocol::TurnErrorCategory::ProcessCrashed,
                    error: adapter_err.to_app_error(Some(host_id.clone()), Some(triple.harness)),
                    retryable: true,
                },
                Err(_) => DomainEvent::TurnFailed {
                    turn_seq: next_turn_seq,
                    category: cc_protocol::TurnErrorCategory::ProcessCrashed,
                    error: AppError::from_code(
                        ErrorCode::TurnExecutionFailed,
                        Some(host_id.clone()),
                        Some(triple.harness),
                    ),
                    retryable: true,
                },
            };

            // Unconditionally scrub all terminal outbound fields before WAL persistence & broadcast (`CS-10`)
            redact_stream_event(&mut terminal_event, &redactor);

            // Clear active turn before broadcasting terminal event so clients observing
            // TurnCompleted/TurnFailed see Idle immediately on next command.
            {
                let mut guard = tasks.lock().await;
                if let Some(state) = guard.get_mut(&task_id)
                    && state
                        .active
                        .as_ref()
                        .map(|h| h.turn_seq == next_turn_seq)
                        .unwrap_or(false)
                {
                    state.active = None;
                }
            }

            ts_cursor += 1;
            if let Ok(committed) = store
                .append_system_events(vec![NewHostEvent {
                    project_id: None,
                    task_id: Some(task_id.clone()),
                    session_id: Some(session_id.clone()),
                    ts_ms: ts_cursor,
                    causality_cmd_id: Some(cmd_id),
                    event: terminal_event,
                }])
                .await
            {
                for env in committed {
                    let _ = broadcast_tx.send(env);
                }
            }
        });

        Ok(StreamCommandOutcome::TurnStarted {
            turn_seq: next_turn_seq,
            event_seq: started_seq,
        })
    }

    async fn handle_steer_turn(
        &self,
        task_id: &str,
        text: String,
        force_preempt: bool,
    ) -> Result<StreamCommandOutcome, AppError> {
        let active = {
            let guard = self.tasks.lock().await;
            guard
                .get(task_id)
                .and_then(|s| s.active.as_ref())
                .map(|h| (h.turn_seq, h.steer_tx.clone()))
        };

        let Some((turn_seq, steer_tx)) = active else {
            return Err(AppError::from_code(
                ErrorCode::TaskAlreadyIdle,
                Some(self.host_id.clone()),
                Some(self.default_triple.harness),
            ));
        };

        let clean = self.redactor.redact_cow(&text).into_owned();
        steer_tx
            .send(MidTurnSteerSignal {
                text: clean,
                force_preempt,
            })
            .await
            .map_err(|_| {
                AppError::from_code(
                    ErrorCode::TaskAlreadyIdle,
                    Some(self.host_id.clone()),
                    Some(self.default_triple.harness),
                )
            })?;

        Ok(StreamCommandOutcome::Steered { turn_seq })
    }

    async fn handle_interrupt_task(&self, task_id: &str) -> Result<StreamCommandOutcome, AppError> {
        let active = {
            let guard = self.tasks.lock().await;
            guard
                .get(task_id)
                .and_then(|s| s.active.as_ref())
                .map(|h| (h.turn_seq, h.cancel.clone()))
        };

        let Some((turn_seq, cancel)) = active else {
            return Err(AppError::from_code(
                ErrorCode::TaskAlreadyIdle,
                Some(self.host_id.clone()),
                Some(self.default_triple.harness),
            ));
        };

        cancel.cancel();
        Ok(StreamCommandOutcome::Interrupted { turn_seq })
    }
}

fn redact_in_place(s: &mut String, redactor: &SecretRedactor) {
    if let std::borrow::Cow::Owned(cleaned) = redactor.redact_cow(s) {
        *s = cleaned;
    }
}

/// Exhaustively redacts every free-form string across all `DomainEvent` variants before SQLite WAL
/// persistence, FTS5 indexing, or wire broadcast (`CODING_STANDARDS.md#CS-10`).
fn redact_stream_event(event: &mut DomainEvent, redactor: &SecretRedactor) {
    match event {
        DomainEvent::AuthorizedClientUpdated { device_alias, .. } => {
            redact_in_place(device_alias, redactor);
        }
        DomainEvent::TurnStarted { prompt, .. } => {
            redact_in_place(prompt, redactor);
        }
        DomainEvent::TurnCompleted { .. }
        | DomainEvent::TurnRolledBack { .. }
        | DomainEvent::ThinkingCompleted { .. }
        | DomainEvent::ToolCallCompleted { .. }
        | DomainEvent::FileEdited { .. }
        | DomainEvent::ApprovalResolved { .. }
        | DomainEvent::QuotaUpdated { .. }
        | DomainEvent::ExecutorSwitched { .. }
        | DomainEvent::GoalIterated { .. }
        | DomainEvent::AssetProduced { .. }
        | DomainEvent::ExternalSessionSynced { .. } => {}
        DomainEvent::TurnFailed { error, .. } => {
            redact_in_place(&mut error.summary, redactor);
            if let Some(host) = &mut error.host_id {
                redact_in_place(host, redactor);
            }
        }
        DomainEvent::TurnSteered { text, .. }
        | DomainEvent::ThinkingDelta { text }
        | DomainEvent::MessageDelta { text } => {
            redact_in_place(text, redactor);
        }
        DomainEvent::MessageCompleted { full_text, .. } => {
            redact_in_place(full_text, redactor);
        }
        DomainEvent::ToolCallStarted { title, summary, .. } => {
            redact_in_place(title, redactor);
            redact_in_place(summary, redactor);
        }
        DomainEvent::ToolCallOutputDelta { chunk, .. } => {
            redact_in_place(chunk, redactor);
        }
        DomainEvent::ApprovalRequested {
            tool_name,
            input_json,
            session_trust_prefix,
            ..
        } => {
            redact_in_place(tool_name, redactor);
            redact_in_place(input_json, redactor);
            if let Some(prefix) = session_trust_prefix {
                redact_in_place(prefix, redactor);
            }
        }
        DomainEvent::PlanSubmitted { steps_json, .. } => {
            redact_in_place(steps_json, redactor);
        }
        DomainEvent::PlanDecided { feedback, .. } => {
            if let Some(fb) = feedback {
                redact_in_place(fb, redactor);
            }
        }
        DomainEvent::HandoffPrepared { artifact_path, .. } => {
            redact_in_place(artifact_path, redactor);
        }
        DomainEvent::SupervisorNoted { note, .. } => {
            redact_in_place(note, redactor);
        }
        DomainEvent::OfflineCommandSkipped { restored_draft, .. } => {
            if let Some(draft) = restored_draft {
                redact_in_place(draft, redactor);
            }
        }
        DomainEvent::ProjectRegistered { project } | DomainEvent::ProjectUpdated { project } => {
            redact_in_place(&mut project.project_id, redactor);
            redact_in_place(&mut project.name, redactor);
            redact_in_place(&mut project.repo_path, redactor);
            if let Some(gh) = &mut project.github_repo {
                redact_in_place(gh, redactor);
            }
            redact_in_place(&mut project.default_branch, redactor);
            for cmd in &mut project.safe_commands {
                redact_in_place(cmd, redactor);
            }
            if let Some(deploy) = &mut project.deploy_command {
                redact_in_place(deploy, redactor);
            }
        }
        DomainEvent::TaskCreated { task } => {
            redact_in_place(&mut task.host_id, redactor);
            redact_in_place(&mut task.task_id, redactor);
            redact_in_place(&mut task.project_id, redactor);
            redact_in_place(&mut task.title, redactor);
            redact_in_place(&mut task.default_triple.model_id, redactor);
            if let Some(branch) = &mut task.branch_name {
                redact_in_place(branch, redactor);
            }
            if let Some(base) = &mut task.base_branch {
                redact_in_place(base, redactor);
            }
            if let Some(wt) = &mut task.worktree_path {
                redact_in_place(wt, redactor);
            }
        }
        DomainEvent::TaskStatusChanged { reason, .. } => {
            if let Some(r) = reason {
                redact_in_place(r, redactor);
            }
        }
        DomainEvent::ProjectCloneProgress {
            repo_url,
            phase,
            error,
            ..
        } => {
            redact_in_place(repo_url, redactor);
            redact_in_place(phase, redactor);
            if let Some(err) = error {
                redact_in_place(&mut err.summary, redactor);
            }
        }
        DomainEvent::HostDoctorUpdated { tools_json, .. } => {
            redact_in_place(tools_json, redactor);
        }
        DomainEvent::HostSettingsUpdated { settings } => {
            redact_in_place(&mut settings.host_id, redactor);
            redact_in_place(&mut settings.managed_clone_root, redactor);
            redact_in_place(&mut settings.default_triple.model_id, redactor);
            if let Some(url) = &mut settings.relay_url {
                redact_in_place(url, redactor);
            }
            if let Some(start) = &mut settings.dnd_start_hhmm {
                redact_in_place(start, redactor);
            }
            if let Some(end) = &mut settings.dnd_end_hhmm {
                redact_in_place(end, redactor);
            }
            if let Some(tz) = &mut settings.dnd_timezone {
                redact_in_place(tz, redactor);
            }
        }
        DomainEvent::TaskDisposed {
            pr_url,
            compare_url,
            conflict_files,
            ..
        } => {
            if let Some(url) = pr_url {
                redact_in_place(url, redactor);
            }
            if let Some(url) = compare_url {
                redact_in_place(url, redactor);
            }
            for file in conflict_files {
                redact_in_place(file, redactor);
            }
        }
    }
}
