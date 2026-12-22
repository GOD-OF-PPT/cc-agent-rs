//! Minimal deterministic Task Event Pump (`S-06` / `M0` end-to-end stream loop).
//!
//! Bridges incoming `ClientCommandEnvelope` (`SendTurn` / `SteerTurn` / `InterruptTask`)
//! through `HostStore::commit_idempotent` (`cmd_dedup_log` + monotonic `event_seq` WAL)
//! into `HarnessAdapter::run_turn`, scrubbing all outbound strings via `SecretRedactor`
//! and broadcasting monotonic `EventEnvelope` batches to every connected client.

use crate::asset_store::{MAX_ASSETS_PER_TURN, TaskAssetStore};
use crate::file_index::{MAX_MENTIONS_PER_TURN, expand_context_mentions};
use cc_adapters::{AdapterCancelToken, HarnessAdapter, MidTurnSteerSignal, TurnOutcome, TurnSpec};
use cc_crypto::SecretRedactor;
use cc_db::{CommitOutcome, HostMutation, HostStore, NewHostEvent, StoredSessionRecord};
use cc_protocol::{
    AppError, ClientCommand, ClientCommandEnvelope, DomainEvent, EffortLevel, ErrorCode,
    EventEnvelope, ExecutorTriple, OfflineSkipReason, PermissionLevel, RoleSlot, TaskStatus,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::{Mutex, broadcast, mpsc};
use uuid::Uuid;

fn expand_tilde_path(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\"))
        && let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(raw)
}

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
    SessionReset {
        session_id: String,
        event_seq: u64,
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
    session_id: Option<String>,
    external_thread_id: Option<String>,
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
            ClientCommand::ResetTaskSession { task_id } => {
                self.handle_reset_task_session(
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    task_id,
                    now_ms,
                )
                .await
            }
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

        // Hydrate durable task & session metadata before reserving the turn slot (`S-11`)
        let task_detail = self.store.get_task(&task_id).await.ok().flatten();
        let stored_session = self
            .store
            .get_active_session(&task_id, RoleSlot::Implementer)
            .await
            .ok()
            .flatten();
        let mut resolved_worktree = PathBuf::from(".");
        let mut resolved_triple = self.default_triple.clone();
        let mut resolved_permission = PermissionLevel::Supervised;
        let mut project_id: Option<String> = None;

        if let Some(ref task) = task_detail {
            project_id = Some(task.project_id.clone());
            resolved_triple = task.default_triple.clone();
            resolved_permission = task.permission_level;
            if let Some(ref wt) = task.worktree_path
                && !wt.trim().is_empty()
            {
                resolved_worktree = expand_tilde_path(wt.trim());
            } else if let Ok(Some(proj)) = self.store.get_project(&task.project_id).await
                && !proj.repo_path.trim().is_empty()
            {
                resolved_worktree = expand_tilde_path(proj.repo_path.trim());
            }
        }

        if mentions.len() > MAX_MENTIONS_PER_TURN || asset_hashes.len() > MAX_ASSETS_PER_TURN {
            return Err(AppError::from_code(
                ErrorCode::MentionLimitExceeded,
                Some(self.host_id.clone()),
                Some(resolved_triple.harness),
            ));
        }

        // Expand budgeted `@file`/`@dir` context & resolve dual-track image attachments (`FD-2` §2.2–§2.3)
        let expanded_mentions = expand_context_mentions(
            &resolved_worktree,
            &mentions,
            &self.redactor,
            Some(&self.host_id),
            Some(resolved_triple.harness),
        )?;
        let (image_attachments, image_notes_block) = TaskAssetStore::resolve_turn_attachments(
            self.store.as_ref(),
            &task_id,
            &resolved_worktree,
            &asset_hashes,
            Some(&self.host_id),
            Some(resolved_triple.harness),
        )
        .await?;

        let mut context_sections = Vec::new();
        let redacted_missing_mentions = expanded_mentions.missing_paths;
        if !expanded_mentions.context_block.is_empty() {
            context_sections.push(expanded_mentions.context_block);
        }
        if !image_notes_block.is_empty() {
            context_sections.push(image_notes_block);
        }
        let expanded_context = if context_sections.is_empty() {
            None
        } else {
            Some(context_sections.join("\n\n"))
        };

        let mut redacted_mentions = mentions.clone();
        for m in &mut redacted_mentions {
            redact_in_place(&mut m.rel_path, &self.redactor);
        }
        let mut redacted_asset_hashes = asset_hashes.clone();
        for h in &mut redacted_asset_hashes {
            redact_in_place(h, &self.redactor);
        }

        // Atomically check stale causality (`FD-6` §6.2), prevent concurrent active-turn clobbering,
        // and reserve the active turn slot under one lock acquisition.
        let reservation = {
            let mut guard = self.tasks.lock().await;
            let entry = guard.entry(task_id.clone()).or_default();
            if let Some(ref task) = task_detail {
                entry.last_turn_seq = entry.last_turn_seq.max(task.last_turn_seq);
            }
            if entry.session_id.is_none()
                && let Some(ref sess) = stored_session
            {
                entry.session_id = Some(sess.session_id.clone());
            }
            if entry.external_thread_id.is_none()
                && let Some(ref sess) = stored_session
            {
                entry.external_thread_id = sess.external_thread_id.clone();
            }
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
                let session_id = entry
                    .session_id
                    .get_or_insert_with(|| format!("sess-{task_id}-implementer"))
                    .clone();
                let ext_thread = entry.external_thread_id.clone();
                entry.active = Some(ActiveTurnHandle {
                    turn_seq: next_turn_seq,
                    steer_tx,
                    cancel: cancel.clone(),
                });
                Ok((next_turn_seq, session_id, ext_thread))
            }
        };

        let (next_turn_seq, session_id, external_thread_id) = match reservation {
            Ok(tuple) => tuple,
            Err((true, _)) => {
                let outcome = self
                    .store
                    .commit_idempotent(
                        cmd_id,
                        client_pubkey,
                        HostMutation::AppendEvent {
                            project_id: project_id.clone(),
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
                    Some(resolved_triple.harness),
                );
                err.summary = "当前任务仍在执行中，请使用插入引导或先中断当前轮次".to_owned();
                return Err(err);
            }
        };

        let triple = resolved_triple;
        let commit_res = self
            .store
            .commit_idempotent(
                cmd_id,
                client_pubkey,
                HostMutation::AppendEvent {
                    project_id: project_id.clone(),
                    task_id: Some(task_id.clone()),
                    session_id: Some(session_id.clone()),
                    ts_ms: now_ms,
                    event: DomainEvent::TurnStarted {
                        turn_seq: next_turn_seq,
                        role: RoleSlot::Implementer,
                        triple: triple.clone(),
                        prompt: redacted_prompt.clone(),
                        mentions: redacted_mentions,
                        asset_hashes: redacted_asset_hashes,
                        missing_mentions: redacted_missing_mentions,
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

        // Persist active session anchor into existing `sessions` table (zero schema migration)
        let _ = self
            .store
            .upsert_session(StoredSessionRecord {
                session_id: session_id.clone(),
                task_id: task_id.clone(),
                role_slot: RoleSlot::Implementer,
                session_kind: "managed".to_owned(),
                triple: triple.clone(),
                channel_id: "default".to_owned(),
                permission_level: resolved_permission,
                external_thread_id: external_thread_id.clone(),
                context_usage_pct: 0.0,
                status: "active".to_owned(),
                updated_at_ms: now_ms,
            })
            .await;

        let _ = self.broadcast_tx.send(started_envelope);

        let spec = TurnSpec {
            host_id: self.host_id.clone(),
            task_id: task_id.clone(),
            session_id: session_id.clone(),
            turn_seq: next_turn_seq,
            role: RoleSlot::Implementer,
            triple: triple.clone(),
            permission_level: resolved_permission,
            worktree_path: resolved_worktree,
            prompt: redacted_prompt,
            mentions,
            asset_hashes,
            expanded_context,
            image_attachments,
            external_thread_id,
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
                        project_id: project_id.clone(),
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

            let mut next_ext_thread: Option<String> = None;
            let mut final_context_pct = 0.0f32;
            let mut final_session_status = "idle";

            let mut terminal_event = match adapter_task.await {
                Ok(Ok(TurnOutcome::Completed {
                    token_in,
                    token_out,
                    context_usage_pct,
                    duration_ms,
                    external_thread_id,
                })) => {
                    next_ext_thread = external_thread_id;
                    final_context_pct = context_usage_pct;
                    DomainEvent::TurnCompleted {
                        turn_seq: next_turn_seq,
                        token_in,
                        token_out,
                        context_usage_pct,
                        duration_ms,
                    }
                }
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
                })) => {
                    final_session_status = "failed";
                    DomainEvent::TurnFailed {
                        turn_seq: next_turn_seq,
                        category,
                        error,
                        retryable,
                    }
                }
                Ok(Err(adapter_err)) => {
                    final_session_status = "failed";
                    DomainEvent::TurnFailed {
                        turn_seq: next_turn_seq,
                        category: cc_protocol::TurnErrorCategory::ProcessCrashed,
                        error: adapter_err
                            .to_app_error(Some(host_id.clone()), Some(triple.harness)),
                        retryable: true,
                    }
                }
                Err(_) => {
                    final_session_status = "failed";
                    DomainEvent::TurnFailed {
                        turn_seq: next_turn_seq,
                        category: cc_protocol::TurnErrorCategory::ProcessCrashed,
                        error: AppError::from_code(
                            ErrorCode::TurnExecutionFailed,
                            Some(host_id.clone()),
                            Some(triple.harness),
                        ),
                        retryable: true,
                    }
                }
            };

            // Unconditionally scrub all terminal outbound fields before WAL persistence & broadcast (`CS-10`)
            redact_stream_event(&mut terminal_event, &redactor);

            // Persist returned `external_thread_id` & `context_usage_pct` BEFORE clearing active
            // and broadcasting `TurnCompleted` so immediate follow-up turns inherit `--resume`.
            let persisted_ext_thread = {
                let mut guard = tasks.lock().await;
                if let Some(state) = guard.get_mut(&task_id) {
                    if let Some(ext) = next_ext_thread.take() {
                        state.external_thread_id = Some(ext);
                    }
                    if state
                        .active
                        .as_ref()
                        .map(|h| h.turn_seq == next_turn_seq)
                        .unwrap_or(false)
                    {
                        state.active = None;
                    }
                    state.external_thread_id.clone()
                } else {
                    next_ext_thread
                }
            };

            ts_cursor += 1;
            let _ = store
                .upsert_session(StoredSessionRecord {
                    session_id: session_id.clone(),
                    task_id: task_id.clone(),
                    role_slot: RoleSlot::Implementer,
                    session_kind: "managed".to_owned(),
                    triple: triple.clone(),
                    channel_id: "default".to_owned(),
                    permission_level: resolved_permission,
                    external_thread_id: persisted_ext_thread,
                    context_usage_pct: final_context_pct,
                    status: final_session_status.to_owned(),
                    updated_at_ms: ts_cursor,
                })
                .await;

            if let Ok(committed) = store
                .append_system_events(vec![NewHostEvent {
                    project_id,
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

    async fn handle_reset_task_session(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: String,
        now_ms: i64,
    ) -> Result<StreamCommandOutcome, AppError> {
        let task_detail = self.store.get_task(&task_id).await.ok().flatten();
        let project_id = task_detail.as_ref().map(|t| t.project_id.clone());
        let harness = task_detail
            .as_ref()
            .map(|t| t.default_triple.harness)
            .unwrap_or(self.default_triple.harness);

        // Terminal tasks (`Cancelled` / `Completed`) cannot be resurrected via `/new`
        if let Some(ref task) = task_detail
            && matches!(task.status, TaskStatus::Cancelled | TaskStatus::Completed)
        {
            let mut err = AppError::from_code(
                ErrorCode::TurnExecutionFailed,
                Some(self.host_id.clone()),
                Some(harness),
            );
            err.summary = "当前任务已处于终态，无法开启新会话".to_owned();
            return Err(err);
        }

        let new_session_id = format!("sess-{task_id}-implementer-{}", Uuid::now_v7());
        {
            let guard = self.tasks.lock().await;
            if guard.get(&task_id).is_some_and(|e| e.active.is_some()) {
                let mut err = AppError::from_code(
                    ErrorCode::TurnExecutionFailed,
                    Some(self.host_id.clone()),
                    Some(harness),
                );
                err.summary = "当前任务正在执行中，请先中断当前轮次再开启新会话".to_owned();
                return Err(err);
            }
        }

        // Check `cmd_dedup_log` idempotency BEFORE mutating active session or clearing `external_thread_id`
        let commit = self
            .store
            .commit_idempotent(
                cmd_id,
                client_pubkey,
                HostMutation::AppendEvent {
                    project_id,
                    task_id: Some(task_id.clone()),
                    session_id: Some(new_session_id.clone()),
                    ts_ms: now_ms,
                    event: DomainEvent::TaskStatusChanged {
                        status: TaskStatus::Queued,
                        reason: Some("已在当前工作区开启新会话".to_owned()),
                    },
                },
            )
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;

        match commit {
            CommitOutcome::Duplicate { result_seq } => {
                Ok(StreamCommandOutcome::DuplicateIgnored { result_seq })
            }
            CommitOutcome::Applied { envelope } => {
                {
                    let mut guard = self.tasks.lock().await;
                    let entry = guard.entry(task_id.clone()).or_default();
                    entry.external_thread_id = None;
                    entry.session_id = Some(new_session_id.clone());
                }
                let _ = self
                    .store
                    .reset_active_session(&task_id, RoleSlot::Implementer, now_ms)
                    .await;

                let event_seq = envelope.event_seq;
                let _ = self.broadcast_tx.send(*envelope);
                Ok(StreamCommandOutcome::SessionReset {
                    session_id: new_session_id,
                    event_seq,
                })
            }
        }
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
        DomainEvent::TurnStarted {
            prompt,
            mentions,
            asset_hashes,
            missing_mentions,
            ..
        } => {
            redact_in_place(prompt, redactor);
            for m in mentions {
                redact_in_place(&mut m.rel_path, redactor);
            }
            for h in asset_hashes {
                redact_in_place(h, redactor);
            }
            for missing in missing_mentions {
                redact_in_place(missing, redactor);
            }
        }
        DomainEvent::TurnCompleted { .. }
        | DomainEvent::TurnRolledBack { .. }
        | DomainEvent::ThinkingCompleted { .. }
        | DomainEvent::ToolCallCompleted { .. }
        | DomainEvent::ApprovalResolved { .. }
        | DomainEvent::QuotaUpdated { .. }
        | DomainEvent::ExecutorSwitched { .. }
        | DomainEvent::GoalIterated { .. }
        | DomainEvent::AssetProduced { .. }
        | DomainEvent::ExternalSessionSynced { .. } => {}
        DomainEvent::FileEdited { rel_path, .. } => {
            redact_in_place(rel_path, redactor);
        }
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
