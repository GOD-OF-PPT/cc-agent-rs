//! Host-side Sealed Offline Mailbox drain, Stale Causality Guard (`FD-6` §6.2),
//! per-frame authorization isolation, dedup-before-burn ordering, and Ed25519-signed Relay ACK burn.

use crate::pairing::{HostPairingCoordinator, PairingError};
use cc_crypto::{DeviceIdentity, sign_mailbox_ack_burn};
use cc_db::{CommitOutcome, HostMutation, HostStore};
use cc_protocol::{
    AppError, ClientCommand, ClientCommandEnvelope, DomainEvent, GoalControlAction,
    OfflineSkipReason, TaskStatus, WireFrame, is_archivable_terminal_status,
};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

/// Snapshot of current Host causal state consulted by `Stale Causality Guard` (`FD-6` §6.2).
#[derive(Debug, Clone, Default)]
pub struct CausalityWorldSnapshot {
    /// `approval_id -> is_pending` (`false` if already approved/rejected or resolved).
    pub approval_pending: HashMap<String, bool>,
    /// `plan_id -> is_pending` (`false` if already decided).
    pub plan_pending: HashMap<String, bool>,
    /// `plan_id -> owning task_id` (`S-24` §四 4.2).
    pub plan_task_ids: HashMap<String, String>,
    /// `proposal_id -> is_pending` (`false` if already approved/rejected, `S-25` §四 4.2).
    pub agents_md_pending: HashMap<String, bool>,
    /// `proposal_id -> owning task_id` (`S-25` §四 4.2).
    pub agents_md_task_ids: HashMap<String, String>,
    /// `escalation_id -> is_pending` (`false` if already acknowledged/resolved, `S-26` §四 4.2).
    pub escalation_pending: HashMap<String, bool>,
    /// `escalation_id -> owning task_id` (`S-26` §四 4.2).
    pub escalation_task_ids: HashMap<String, String>,
    /// `task_id -> (status, last_turn_seq)`.
    pub tasks: HashMap<String, (TaskStatus, u32)>,
    /// Existing Host-local `cron_id` set hydrated for `S-28` offline causality guard (`FD-6`).
    pub cron_ids: HashSet<String>,
}

impl CausalityWorldSnapshot {
    /// Hydrates live approval pending states, plan states, AGENTS.md proposal states, supervisor escalation states, cron job ids, and task statuses from `HostStore` (`S-13` / `S-24` / `S-25` / `S-26` / `S-28` / `FD-6`).
    pub async fn from_host_store<S: HostStore>(store: &S) -> Result<Self, cc_db::DbError> {
        let mut snap = Self::default();
        for appr in store.list_pending_approvals(None).await? {
            snap.approval_pending.insert(appr.approval_id, true);
        }
        for (plan_id, task_id, is_pending) in store.list_plan_causality_states().await? {
            snap.plan_pending.insert(plan_id.clone(), is_pending);
            snap.plan_task_ids.insert(plan_id, task_id);
        }
        for (proposal_id, task_id, is_pending) in store.list_agents_md_causality_states().await? {
            snap.agents_md_pending
                .insert(proposal_id.clone(), is_pending);
            snap.agents_md_task_ids.insert(proposal_id, task_id);
        }
        for (escalation_id, task_id, is_pending) in store.list_escalation_causality_states().await? {
            snap.escalation_pending
                .insert(escalation_id.clone(), is_pending);
            snap.escalation_task_ids.insert(escalation_id, task_id);
        }
        for task in store.list_tasks(None).await? {
            snap.tasks
                .insert(task.task_id, (task.status, task.last_turn_seq));
        }
        for job in store.list_cron_jobs(None).await? {
            snap.cron_ids.insert(job.cron_id);
        }
        Ok(snap)
    }
}

/// Decision returned by `evaluate_stale_causality` for a decrypted offline command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CausalityVerdict {
    Fresh,
    Stale {
        reason: OfflineSkipReason,
        restored_draft: Option<String>,
        task_id: Option<String>,
    },
}

/// Pure deterministic `Stale Causality Guard` (`FD-6` §6.2).
pub fn evaluate_stale_causality(
    command: &ClientCommand,
    world: &CausalityWorldSnapshot,
) -> CausalityVerdict {
    match command {
        ClientCommand::ResolveApproval {
            approval_id,
            updated_input_json,
            ..
        } => {
            let pending = world
                .approval_pending
                .get(approval_id)
                .copied()
                .unwrap_or(false);
            if !pending {
                CausalityVerdict::Stale {
                    reason: OfflineSkipReason::ApprovalAlreadyResolved,
                    restored_draft: updated_input_json.clone(),
                    task_id: None,
                }
            } else {
                CausalityVerdict::Fresh
            }
        }
        ClientCommand::DecidePlan {
            plan_id, feedback, ..
        } => {
            let task_id = world.plan_task_ids.get(plan_id).cloned();
            if let Some(ref tid) = task_id
                && let Some(&(status, _)) = world.tasks.get(tid)
                && matches!(status, TaskStatus::Completed | TaskStatus::Cancelled)
            {
                return CausalityVerdict::Stale {
                    reason: OfflineSkipReason::TaskTerminal,
                    restored_draft: feedback.clone(),
                    task_id,
                };
            }
            let pending = world.plan_pending.get(plan_id).copied().unwrap_or(false);
            if !pending {
                CausalityVerdict::Stale {
                    reason: OfflineSkipReason::PlanAlreadyDecided,
                    restored_draft: feedback.clone(),
                    task_id,
                }
            } else {
                CausalityVerdict::Fresh
            }
        }
        ClientCommand::DecideAgentsMdSync {
            task_id,
            proposal_id,
            ..
        } => {
            let resolved_task_id = world
                .agents_md_task_ids
                .get(proposal_id)
                .cloned()
                .unwrap_or_else(|| task_id.clone());
            if let Some(&(status, _)) = world.tasks.get(&resolved_task_id)
                && matches!(status, TaskStatus::Completed | TaskStatus::Cancelled)
            {
                return CausalityVerdict::Stale {
                    reason: OfflineSkipReason::TaskTerminal,
                    restored_draft: None,
                    task_id: Some(resolved_task_id),
                };
            }
            let pending = world
                .agents_md_pending
                .get(proposal_id)
                .copied()
                .unwrap_or(false);
            if !pending {
                CausalityVerdict::Stale {
                    reason: OfflineSkipReason::AgentsMdSyncAlreadyDecided,
                    restored_draft: None,
                    task_id: Some(resolved_task_id),
                }
            } else {
                CausalityVerdict::Fresh
            }
        }
        ClientCommand::ResolveSupervisorEscalation {
            task_id,
            escalation_id,
            steer_prompt,
            ..
        } => {
            let resolved_task_id = world
                .escalation_task_ids
                .get(escalation_id)
                .cloned()
                .unwrap_or_else(|| task_id.clone());
            if let Some(&(status, _)) = world.tasks.get(&resolved_task_id)
                && matches!(status, TaskStatus::Completed | TaskStatus::Cancelled)
            {
                return CausalityVerdict::Stale {
                    reason: OfflineSkipReason::TaskTerminal,
                    restored_draft: steer_prompt.clone(),
                    task_id: Some(resolved_task_id),
                };
            }
            let pending = world
                .escalation_pending
                .get(escalation_id)
                .copied()
                .unwrap_or(false);
            if !pending {
                CausalityVerdict::Stale {
                    reason: OfflineSkipReason::EscalationAlreadyResolved,
                    restored_draft: steer_prompt.clone(),
                    task_id: Some(resolved_task_id),
                }
            } else {
                CausalityVerdict::Fresh
            }
        }
        ClientCommand::TriggerSupervisorNow { task_id } => {
            if let Some(&(status, _)) = world.tasks.get(task_id)
                && matches!(status, TaskStatus::Completed | TaskStatus::Cancelled)
            {
                return CausalityVerdict::Stale {
                    reason: OfflineSkipReason::TaskTerminal,
                    restored_draft: None,
                    task_id: Some(task_id.clone()),
                };
            }
            CausalityVerdict::Fresh
        }
        ClientCommand::SendTurn {
            task_id,
            prompt,
            expected_last_turn_seq,
            ..
        } => {
            if let Some(&(status, current_turn_seq)) = world.tasks.get(task_id) {
                if matches!(status, TaskStatus::Completed | TaskStatus::Cancelled) {
                    return CausalityVerdict::Stale {
                        reason: OfflineSkipReason::TaskTerminal,
                        restored_draft: Some(prompt.clone()),
                        task_id: Some(task_id.clone()),
                    };
                }
                if let Some(expected) = expected_last_turn_seq
                    && *expected < current_turn_seq
                {
                    return CausalityVerdict::Stale {
                        reason: OfflineSkipReason::TurnSeqStale,
                        restored_draft: Some(prompt.clone()),
                        task_id: Some(task_id.clone()),
                    };
                }
            }
            CausalityVerdict::Fresh
        }
        ClientCommand::SteerTurn { task_id, text, .. } => {
            if let Some(&(status, _)) = world.tasks.get(task_id)
                && matches!(status, TaskStatus::Completed | TaskStatus::Cancelled)
            {
                return CausalityVerdict::Stale {
                    reason: OfflineSkipReason::TaskTerminal,
                    restored_draft: Some(text.clone()),
                    task_id: Some(task_id.clone()),
                };
            }
            CausalityVerdict::Fresh
        }
        ClientCommand::SwitchExecutor { task_id, .. }
        | ClientCommand::CancelSafeSwitchback { task_id }
        | ClientCommand::ReleaseExternalSession { task_id }
        | ClientCommand::SyncExternalSessionDelta { task_id }
        | ClientCommand::AdoptAsset { task_id, .. } => {
            if let Some(&(status, _)) = world.tasks.get(task_id)
                && matches!(status, TaskStatus::Completed | TaskStatus::Cancelled)
            {
                return CausalityVerdict::Stale {
                    reason: OfflineSkipReason::TaskTerminal,
                    restored_draft: None,
                    task_id: Some(task_id.clone()),
                };
            }
            CausalityVerdict::Fresh
        }
        ClientCommand::ControlGoal { task_id, action } => {
            if let Some(&(status, _)) = world.tasks.get(task_id)
                && matches!(status, TaskStatus::Completed | TaskStatus::Cancelled)
            {
                let restored_draft = match action {
                    GoalControlAction::Arm { contract_json }
                    | GoalControlAction::Update { contract_json } => Some(contract_json.clone()),
                    GoalControlAction::Pause
                    | GoalControlAction::Resume
                    | GoalControlAction::Stop
                    | GoalControlAction::VerifyNow => None,
                };
                return CausalityVerdict::Stale {
                    reason: OfflineSkipReason::TaskTerminal,
                    restored_draft,
                    task_id: Some(task_id.clone()),
                };
            }
            CausalityVerdict::Fresh
        }
        ClientCommand::TriggerCronNow { cron_id }
        | ClientCommand::SetCronJobEnabled { cron_id, .. }
        | ClientCommand::DeleteCronJob { cron_id } => {
            if !world.cron_ids.contains(cron_id) {
                return CausalityVerdict::Stale {
                    reason: OfflineSkipReason::CronJobNotFound,
                    restored_draft: None,
                    task_id: None,
                };
            }
            CausalityVerdict::Fresh
        }
        ClientCommand::SetTaskMute { task_id, .. } => {
            if let Some(&(status, _)) = world.tasks.get(task_id)
                && matches!(status, TaskStatus::Completed | TaskStatus::Cancelled)
            {
                return CausalityVerdict::Stale {
                    reason: OfflineSkipReason::TaskTerminal,
                    restored_draft: None,
                    task_id: Some(task_id.clone()),
                };
            }
            CausalityVerdict::Fresh
        }
        ClientCommand::ArchiveTask { task_id, archive } => {
            if *archive
                && let Some(&(status, _)) = world.tasks.get(task_id)
                && !is_archivable_terminal_status(status)
            {
                return CausalityVerdict::Stale {
                    reason: OfflineSkipReason::TaskNotTerminal,
                    restored_draft: None,
                    task_id: Some(task_id.clone()),
                };
            }
            CausalityVerdict::Fresh
        }
        _ => CausalityVerdict::Fresh,
    }
}

/// Outcome of processing a single pulled Sealed Offline Mailbox frame on the Host.
#[derive(Debug, Clone, PartialEq)]
pub enum OfflineDrainItemOutcome {
    /// Fresh command was durably recorded in `cmd_dedup_log` + `event_log` BEFORE burn ACK.
    ExecutedFresh {
        cmd: Box<ClientCommandEnvelope>,
        event_seq: u64,
    },
    /// Stale command skipped safely with verbatim `restored_draft`.
    SkippedStale {
        client_cmd_id: Uuid,
        reason: OfflineSkipReason,
        restored_draft: Option<String>,
        event_seq: u64,
    },
    /// Duplicate `client_cmd_id` already present in `cmd_dedup_log`.
    DuplicateIgnored {
        client_cmd_id: Uuid,
        result_seq: u64,
    },
    /// Unauthorized/revoked or tampered frame isolated without aborting valid siblings; burned on Relay.
    RejectedUnauthorized {
        relay_cmd_id: Uuid,
        error: AppError,
    },
}

/// Complete batch drain result including the Host's Ed25519-signed Relay burn ACK.
#[derive(Debug, Clone)]
pub struct OfflineDrainBatchOutcome {
    pub items: Vec<OfflineDrainItemOutcome>,
    pub acked_cmd_ids: Vec<Uuid>,
    pub ack_burn_sig_hex: String,
}

/// Processes sealed frames pulled from `cc-relay` upon Host reconnect (`FD-6` §6.2 & `S-05` §1):
/// 1. Isolates per-frame decryption / Ed25519 signature / `authorized_clients` revocation failures
///    so one revoked or corrupted frame NEVER blocks valid frames in the batch;
/// 2. Evaluates `Stale Causality Guard`;
/// 3. Commits BOTH `SkippedStale` (`OfflineCommandSkipped`) AND `Fresh` commands idempotently into
///    `HostStore` (`cmd_dedup_log`) BEFORE adding their `cmd_id` to `acked_cmd_ids`;
/// 4. Signs an Ed25519 burn ACK over all durably handled/rejected `cmd_id`s so `cc-relay` immediately destroys them.
pub async fn process_offline_mailbox_batch<S, F>(
    pairing: &HostPairingCoordinator<S>,
    host_identity: &DeviceIdentity,
    store: &S,
    pulled_frames: &[(Uuid, WireFrame)],
    world: &CausalityWorldSnapshot,
    now_ms: i64,
    build_fresh_mutation: F,
) -> Result<OfflineDrainBatchOutcome, PairingError>
where
    S: HostStore,
    F: Fn(&ClientCommandEnvelope, i64) -> HostMutation,
{
    let mut items = Vec::with_capacity(pulled_frames.len());
    let mut acked_cmd_ids = Vec::with_capacity(pulled_frames.len());

    for (relay_cmd_id, frame) in pulled_frames {
        let cmd = match pairing.authorize_offline_command_frame(frame).await {
            Ok(c) => c,
            Err(err) => {
                // Isolate per-frame auth/tamper/revocation error and burn the bad ciphertext on Relay
                // so a revoked or corrupted frame cannot poison the Host's 8 MiB quota or stall valid frames.
                items.push(OfflineDrainItemOutcome::RejectedUnauthorized {
                    relay_cmd_id: *relay_cmd_id,
                    error: err.to_app_error(None),
                });
                acked_cmd_ids.push(*relay_cmd_id);
                continue;
            }
        };
        let client_cmd_id = cmd.client_cmd_id;

        match evaluate_stale_causality(&cmd.command, world) {
            CausalityVerdict::Stale {
                reason,
                restored_draft,
                task_id,
            } => {
                let commit = store
                    .commit_idempotent(
                        client_cmd_id,
                        &cmd.client_pubkey_hex,
                        HostMutation::AppendEvent {
                            project_id: None,
                            task_id,
                            session_id: None,
                            ts_ms: now_ms,
                            event: DomainEvent::OfflineCommandSkipped {
                                client_cmd_id,
                                reason,
                                restored_draft: restored_draft.clone(),
                            },
                        },
                    )
                    .await?;
                match commit {
                    CommitOutcome::Applied { envelope } => {
                        items.push(OfflineDrainItemOutcome::SkippedStale {
                            client_cmd_id,
                            reason,
                            restored_draft,
                            event_seq: envelope.event_seq,
                        });
                    }
                    CommitOutcome::Duplicate { result_seq } => {
                        items.push(OfflineDrainItemOutcome::DuplicateIgnored {
                            client_cmd_id,
                            result_seq,
                        });
                    }
                }
                acked_cmd_ids.push(*relay_cmd_id);
            }
            CausalityVerdict::Fresh => {
                // FD-6 §6.2: commit into HostStore `cmd_dedup_log` BEFORE signing Relay burn ACK!
                let mutation = build_fresh_mutation(&cmd, now_ms);
                let commit = store
                    .commit_idempotent(client_cmd_id, &cmd.client_pubkey_hex, mutation)
                    .await?;
                match commit {
                    CommitOutcome::Applied { envelope } => {
                        items.push(OfflineDrainItemOutcome::ExecutedFresh {
                            cmd: Box::new(cmd),
                            event_seq: envelope.event_seq,
                        });
                    }
                    CommitOutcome::Duplicate { result_seq } => {
                        items.push(OfflineDrainItemOutcome::DuplicateIgnored {
                            client_cmd_id,
                            result_seq,
                        });
                    }
                }
                acked_cmd_ids.push(*relay_cmd_id);
            }
        }
    }

    let ack_burn_sig_hex =
        sign_mailbox_ack_burn(host_identity, &host_identity.target_key_prefix(), &acked_cmd_ids);

    Ok(OfflineDrainBatchOutcome {
        items,
        acked_cmd_ids,
        ack_burn_sig_hex,
    })
}
