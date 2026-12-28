//! L4 `ApprovalManager`: 3-second approval lifecycle, atomic multi-device race resolution,
//! server-side `SafeCommandAstEvaluator` trust verification, and 30-minute warm hibernation (`FD-3`, `S-13`).

use cc_adapters::{
    ApprovalWaitOutcome, CommandSafetyGuard, ConstitutionalSafetyGuard, PendingToolApprovalRequest,
    SafeCommandAstEvaluator, TurnApprovalHandler,
};
use cc_crypto::SecretRedactor;
use cc_db::{CommitOutcome, DbError, HostMutation, HostStore, StoredApprovalRecord, StoredSessionRecord};
use cc_protocol::{
    AppError, ApprovalResolution, ErrorCode, EventEnvelope, PermissionLevel, RoleSlot,
    SessionTrustRule,
};
use serde::de::{Deserializer, IgnoredAny, MapAccess, Visitor};
use std::collections::HashMap;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{broadcast, oneshot};
use uuid::Uuid;

/// Default hot-wait window before warm hibernation reaps the idle CLI process (`FD-3` §3.3).
pub const DEFAULT_APPROVAL_HIBERNATION_TIMEOUT: Duration = Duration::from_secs(30 * 60);

type WaiterMap = Arc<Mutex<HashMap<String, oneshot::Sender<ApprovalWaitOutcome>>>>;

fn lock_waiters(
    waiters: &WaiterMap,
) -> std::sync::MutexGuard<'_, HashMap<String, oneshot::Sender<ApprovalWaitOutcome>>> {
    match waiters.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// RAII cleanup guard ensuring cancelled `request_approval` futures never leak
/// stranded `(approval_id, oneshot::Sender)` entries in `pending_waiters`.
struct WaiterCleanupGuard {
    waiters: WaiterMap,
    approval_id: Option<String>,
}

impl WaiterCleanupGuard {
    fn new(waiters: WaiterMap, approval_id: String) -> Self {
        Self {
            waiters,
            approval_id: Some(approval_id),
        }
    }

    fn disarm(&mut self) {
        self.approval_id = None;
    }
}

impl Drop for WaiterCleanupGuard {
    fn drop(&mut self) {
        if let Some(id) = self.approval_id.take() {
            lock_waiters(&self.waiters).remove(&id);
        }
    }
}

fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn expand_tilde_path(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\"))
        && let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(raw)
}

/// Structured result of resolving an approval or revoking a session trust rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalResolveOutcome {
    Resolved {
        approval_id: String,
        task_id: String,
        decision: ApprovalResolution,
        event_seq: u64,
        woke_hibernated: bool,
        tool_name: String,
        effective_input_json: String,
        reject_note: Option<String>,
    },
    DuplicateIgnored {
        result_seq: u64,
    },
}

/// Coordinates pending tool approvals, hot waiters (`< 50 ms`), 30-min warm hibernation,
/// Layer-0 rewrite validation, and server-authoritative session trust rules.
pub struct ApprovalManager<S: HostStore> {
    host_id: String,
    store: Arc<S>,
    broadcast_tx: broadcast::Sender<EventEnvelope>,
    redactor: Arc<SecretRedactor>,
    safety_guard: Arc<dyn CommandSafetyGuard>,
    hibernation_timeout: Duration,
    pending_waiters: Arc<Mutex<HashMap<String, oneshot::Sender<ApprovalWaitOutcome>>>>,
}

impl<S: HostStore> ApprovalManager<S> {
    pub fn new(
        host_id: impl Into<String>,
        store: Arc<S>,
        broadcast_tx: broadcast::Sender<EventEnvelope>,
    ) -> Self {
        Self {
            host_id: host_id.into(),
            store,
            broadcast_tx,
            redactor: Arc::new(SecretRedactor::new()),
            safety_guard: Arc::new(ConstitutionalSafetyGuard::new()),
            hibernation_timeout: DEFAULT_APPROVAL_HIBERNATION_TIMEOUT,
            pending_waiters: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Overrides the 30-minute warm hibernation window (used by vertical TDD tests with e.g. `80 ms`).
    pub fn with_hibernation_timeout(mut self, timeout: Duration) -> Self {
        self.hibernation_timeout = timeout;
        self
    }

    pub fn with_safety_guard(mut self, guard: Arc<dyn CommandSafetyGuard>) -> Self {
        self.safety_guard = guard;
        self
    }

    pub fn hibernation_timeout(&self) -> Duration {
        self.hibernation_timeout
    }

    /// Returns the number of currently attached in-memory hot approval waiters (diagnostics/tests).
    pub fn pending_waiter_count(&self) -> usize {
        lock_waiters(&self.pending_waiters).len()
    }

    /// Resolves a pending approval idempotently (`ClientCommand::ResolveApproval`, `S-13`).
    #[allow(clippy::too_many_arguments)]
    pub async fn resolve_approval(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        approval_id: String,
        decision: ApprovalResolution,
        updated_input_json: Option<String>,
        decided_by_fallback: Option<String>,
        now_ms: i64,
    ) -> Result<ApprovalResolveOutcome, AppError> {
        let Some(existing) = self
            .store
            .get_approval(&approval_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        else {
            return Err(AppError::from_code(
                ErrorCode::ApprovalAlreadyResolved,
                Some(self.host_id.clone()),
                None,
            ));
        };

        // Split handling by decision:
        // - AllowOnce / AllowSession: `updated_input_json` is rewritten tool arguments and MUST pass
        //   JSON syntax, required keys, and Layer-0 CommandSafetyGuard BEFORE mutating status (`S-13`).
        // - Reject (`HF-05`): `updated_input_json` carries optional plain-text rejection guidance
        //   (`reject_note`), redacted & capped to 1000 chars, NEVER written over `approvals.updated_input_json`.
        let (normalized_updated, reject_note) = if decision == ApprovalResolution::Reject {
            let note = updated_input_json.and_then(|raw| {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return None;
                }
                let capped: String = trimmed.chars().take(1000).collect();
                let redacted = self.redactor.redact_cow(&capped).into_owned();
                if redacted.trim().is_empty() {
                    None
                } else {
                    Some(redacted)
                }
            });
            (None, note)
        } else if let Some(raw_updated) = updated_input_json {
            let trimmed = raw_updated.trim();
            validate_updated_approval_input(
                &existing.tool_name,
                trimmed,
                self.safety_guard.as_ref(),
                &self.redactor,
                Some(&self.host_id),
            )?;
            (Some(self.redactor.redact_cow(trimmed).into_owned()), None)
        } else {
            (None, None)
        };

        let effective_input_json = normalized_updated
            .as_deref()
            .unwrap_or(&existing.input_json)
            .to_owned();

        // Server-authoritative session trust rule derivation: NEVER trust a client-supplied prefix!
        let trust_rule = if decision == ApprovalResolution::AllowSession {
            let (worktree_root, project_safe_commands, existing_trust_rules) =
                self.resolve_task_trust_context(&existing.task_id).await;
            SafeCommandAstEvaluator::derive_server_trust_rule(
                &existing.tool_name,
                &effective_input_json,
                &worktree_root,
                &project_safe_commands,
                &existing_trust_rules,
            )
            .map(|(kind, pattern)| SessionTrustRule {
                rule_id: format!("trust-{}", Uuid::now_v7()),
                kind,
                pattern: self.redactor.redact_cow(&pattern).into_owned(),
                created_at_ms: now_ms,
            })
        } else {
            None
        };

        let safe_fallback = decided_by_fallback.map(|s| self.redactor.redact_cow(&s).into_owned());

        let commit = self
            .store
            .commit_idempotent(
                cmd_id,
                client_pubkey,
                HostMutation::ResolvePendingApproval {
                    approval_id: approval_id.clone(),
                    decision,
                    updated_input_json: normalized_updated.clone(),
                    trust_rule: trust_rule.clone(),
                    decided_by_fallback: safe_fallback,
                    resolved_at_ms: now_ms,
                },
            )
            .await
            .map_err(|err| match err {
                DbError::ApprovalAlreadyResolved { .. } => AppError::from_code(
                    ErrorCode::ApprovalAlreadyResolved,
                    Some(self.host_id.clone()),
                    None,
                ),
                other => other.to_app_error(Some(self.host_id.clone())),
            })?;

        let applied_env = match commit {
            CommitOutcome::Duplicate { result_seq } => {
                return Ok(ApprovalResolveOutcome::DuplicateIgnored { result_seq });
            }
            CommitOutcome::Applied { envelope } => *envelope,
        };

        let resolved_seq = applied_env.event_seq;
        let _ = self.broadcast_tx.send(applied_env);

        // Broadcast trailing `SessionTrustUpdated` event committed atomically in the same SQLite savepoint.
        if decision == ApprovalResolution::AllowSession
            && trust_rule.is_some()
            && let Ok(trailing) = self.store.replay_since(resolved_seq, 4).await
        {
            for env in trailing {
                if env.causality_cmd_id == Some(cmd_id) {
                    let _ = self.broadcast_tx.send(env);
                }
            }
        }

        // Wake hot CLI waiter (`< 50 ms`) if still attached; otherwise inspect the authoritative
        // post-commit `hibernated` column in SQLite so concurrent hibernation/resolution races
        // never drop the `--resume` wakeup (`FD-3` §3.3).
        let waiter = lock_waiters(&self.pending_waiters).remove(&approval_id);
        let woke_hibernated = if let Some(tx) = waiter {
            let wait_outcome = match decision {
                ApprovalResolution::AllowOnce | ApprovalResolution::AllowSession => {
                    ApprovalWaitOutcome::Approved {
                        updated_input_json: normalized_updated,
                        added_trust_rule: trust_rule,
                    }
                }
                ApprovalResolution::Reject => ApprovalWaitOutcome::Rejected {
                    reason: match reject_note.as_deref() {
                        Some(note) => format!("用户已拒绝执行该操作，附言指导：{note}"),
                        None => "用户已拒绝执行该操作".to_owned(),
                    },
                },
            };
            if tx.send(wait_outcome).is_ok() {
                false
            } else {
                self.store
                    .get_approval(&approval_id)
                    .await
                    .ok()
                    .flatten()
                    .map(|rec| rec.hibernated)
                    .unwrap_or(existing.hibernated)
            }
        } else {
            self.store
                .get_approval(&approval_id)
                .await
                .ok()
                .flatten()
                .map(|rec| rec.hibernated)
                .unwrap_or(existing.hibernated)
        };

        Ok(ApprovalResolveOutcome::Resolved {
            approval_id,
            task_id: existing.task_id,
            decision,
            event_seq: resolved_seq,
            woke_hibernated,
            tool_name: existing.tool_name,
            effective_input_json,
            reject_note,
        })
    }

    /// Revokes one (`rule_id = Some(...)`) or all (`rule_id = None`) temporary session trust rules
    /// on a task (`ClientCommand::RevokeSessionTrust`, `FD-3` §3.2).
    pub async fn revoke_session_trust(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        task_id: String,
        rule_id: Option<String>,
        now_ms: i64,
    ) -> Result<Result<u64, u64>, AppError> {
        let commit = self
            .store
            .commit_idempotent(
                cmd_id,
                client_pubkey,
                HostMutation::RevokeSessionTrustRule {
                    task_id,
                    rule_id,
                    updated_at_ms: now_ms,
                },
            )
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;

        match commit {
            CommitOutcome::Applied { envelope } => {
                let seq = envelope.event_seq;
                let _ = self.broadcast_tx.send(*envelope);
                Ok(Ok(seq))
            }
            CommitOutcome::Duplicate { result_seq } => Ok(Err(result_seq)),
        }
    }

    async fn resolve_task_trust_context(
        &self,
        task_id: &str,
    ) -> (PathBuf, Vec<String>, Vec<SessionTrustRule>) {
        if let Ok(Some(task)) = self.store.get_task(task_id).await {
            let project = self.store.get_project(&task.project_id).await.ok().flatten();
            let safe_commands = project
                .as_ref()
                .map(|p| p.safe_commands.clone())
                .unwrap_or_default();
            let worktree_root = if let Some(ref wt) = task.worktree_path
                && !wt.trim().is_empty()
            {
                expand_tilde_path(wt.trim())
            } else if let Some(ref proj) = project
                && !proj.repo_path.trim().is_empty()
            {
                expand_tilde_path(proj.repo_path.trim())
            } else {
                PathBuf::from(".")
            };
            return (worktree_root, safe_commands, task.session_trust_rules);
        }
        (PathBuf::from("."), Vec::new(), Vec::new())
    }
}

impl<S: HostStore> TurnApprovalHandler for ApprovalManager<S> {
    fn request_approval<'a>(
        &'a self,
        req: PendingToolApprovalRequest,
    ) -> Pin<Box<dyn std::future::Future<Output = ApprovalWaitOutcome> + Send + 'a>> {
        Box::pin(async move {
            let approval_id = format!("appr-{}", Uuid::now_v7());
            let created_at_ms = now_epoch_ms();

            let safe_tool = self.redactor.redact_cow(&req.tool_name).into_owned();
            let safe_input = self.redactor.redact_cow(&req.input_json).into_owned();
            let safe_prefix = req
                .session_trust_prefix
                .as_deref()
                .map(|p| self.redactor.redact_cow(p).into_owned());

            // Persist `external_thread_id` anchor BEFORE waiting so 30-min warm hibernation
            // can cleanly reap the CLI child and later `--resume` without losing thread context.
            let task_detail = self.store.get_task(&req.task_id).await.ok().flatten();
            let project_id = task_detail.as_ref().map(|t| t.project_id.clone());
            if let Some(ref ext_id) = req.external_thread_id
                && !ext_id.trim().is_empty()
                && let Some(ref task) = task_detail
            {
                let preserved_channel = self
                    .store
                    .get_active_session(&req.task_id, RoleSlot::Implementer)
                    .await
                    .ok()
                    .flatten()
                    .map(|s| s.channel_id)
                    .filter(|c| !c.trim().is_empty())
                    .or_else(|| task.channel_id.clone().filter(|c| !c.trim().is_empty()))
                    .unwrap_or_else(|| "default".to_owned());
                let _ = self
                    .store
                    .upsert_session(StoredSessionRecord {
                        session_id: req.session_id.clone(),
                        task_id: req.task_id.clone(),
                        role_slot: RoleSlot::Implementer,
                        session_kind: "managed".to_owned(),
                        triple: task.default_triple.clone(),
                        channel_id: preserved_channel,
                        permission_level: task.permission_level,
                        external_thread_id: Some(ext_id.trim().to_owned()),
                        context_usage_pct: 0.0,
                        lineage_bridge_json: "{}".to_owned(),
                        switched_from_id: None,
                        switched_to_id: None,
                        status: "awaiting_approval".to_owned(),
                        updated_at_ms: created_at_ms,
                    })
                    .await;
            }

            let record = StoredApprovalRecord {
                approval_id: approval_id.clone(),
                task_id: req.task_id.clone(),
                session_id: req.session_id.clone(),
                risk_level: req.risk,
                tool_name: safe_tool,
                input_json: safe_input,
                supports_rewrite: req.supports_updated_input,
                session_trust_prefix: safe_prefix,
                hibernated: false,
                status: "pending".to_owned(),
                updated_input_json: None,
                decided_by_client: None,
                created_at_ms,
                resolved_at_ms: None,
            };

            let (tx, mut rx) = oneshot::channel::<ApprovalWaitOutcome>();
            lock_waiters(&self.pending_waiters).insert(approval_id.clone(), tx);
            let mut cleanup_guard =
                WaiterCleanupGuard::new(Arc::clone(&self.pending_waiters), approval_id.clone());

            match self
                .store
                .create_pending_approval(record, project_id)
                .await
            {
                Ok(env) => {
                    let _ = self.broadcast_tx.send(env);
                }
                Err(_) => {
                    // `cleanup_guard` removes `approval_id` on drop.
                    return ApprovalWaitOutcome::Rejected {
                        reason: "持久化审批请求失败，已安全拒绝执行".to_owned(),
                    };
                }
            }

            tokio::select! {
                biased;
                res = &mut rx => {
                    cleanup_guard.disarm();
                    match res {
                        Ok(outcome) => outcome,
                        Err(_) => ApprovalWaitOutcome::Rejected {
                            reason: "审批通道已关闭".to_owned(),
                        },
                    }
                }
                _ = tokio::time::sleep(self.hibernation_timeout) => {
                    // Remove hot waiter first; if `resolve_approval` already took it, await the
                    // in-flight oneshot so we never drop a boundary resolution!
                    let removed = lock_waiters(&self.pending_waiters).remove(&approval_id);
                    cleanup_guard.disarm();
                    if removed.is_none()
                        && let Ok(outcome) = rx.await
                    {
                        return outcome;
                    }

                    let hib_ms = now_epoch_ms();
                    if let Ok(Some(env)) = self
                        .store
                        .hibernate_pending_approval(&approval_id, hib_ms)
                        .await
                    {
                        let _ = self.broadcast_tx.send(env);
                        return ApprovalWaitOutcome::Hibernated { approval_id };
                    }

                    // Fallback: approval was resolved in SQLite right before hibernation update.
                    if let Ok(Some(rec)) = self.store.get_approval(&approval_id).await {
                        if rec.status == "approved" {
                            // Propagate any newly persisted `SessionTrustRule` if `AllowSession` won.
                            let added_trust_rule = if let Some(resolved_ts) = rec.resolved_at_ms
                                && let Ok(Some(task)) = self.store.get_task(&req.task_id).await
                            {
                                task.session_trust_rules
                                    .into_iter()
                                    .rev()
                                    .find(|rule| rule.created_at_ms == resolved_ts)
                            } else {
                                None
                            };
                            return ApprovalWaitOutcome::Approved {
                                updated_input_json: rec.updated_input_json,
                                added_trust_rule,
                            };
                        }
                        if rec.status == "rejected" {
                            return ApprovalWaitOutcome::Rejected {
                                reason: "用户已拒绝执行该操作".to_owned(),
                            };
                        }
                    }
                    ApprovalWaitOutcome::Hibernated { approval_id }
                }
            }
        })
    }
}

/// Zero-`serde_json::Value` typed deserialization of rewritten tool input JSON objects (`CS-10`).
/// Rejects non-object roots while capturing known string command/path keys and discarding extra fields.
#[derive(Default)]
struct ValidatedApprovalInputObject {
    command: Option<String>,
    cmd: Option<String>,
    file_path: Option<String>,
    path: Option<String>,
    notebook_path: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum OptionalStringField {
    Str(String),
    Other(IgnoredAny),
}

impl OptionalStringField {
    fn into_string(self) -> Option<String> {
        match self {
            Self::Str(s) => Some(s),
            Self::Other(_) => None,
        }
    }
}

impl<'de> serde::Deserialize<'de> for ValidatedApprovalInputObject {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct ObjectVisitor;

        impl<'de> Visitor<'de> for ObjectVisitor {
            type Value = ValidatedApprovalInputObject;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a JSON object of tool input parameters")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut out = ValidatedApprovalInputObject::default();
                while let Some(key) = map.next_key::<std::borrow::Cow<'de, str>>()? {
                    match key.as_ref() {
                        "command" => {
                            out.command = map.next_value::<OptionalStringField>()?.into_string();
                        }
                        "cmd" => {
                            out.cmd = map.next_value::<OptionalStringField>()?.into_string();
                        }
                        "file_path" => {
                            out.file_path = map.next_value::<OptionalStringField>()?.into_string();
                        }
                        "path" => {
                            out.path = map.next_value::<OptionalStringField>()?.into_string();
                        }
                        "notebook_path" => {
                            out.notebook_path =
                                map.next_value::<OptionalStringField>()?.into_string();
                        }
                        _ => {
                            let _ = map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(out)
            }
        }

        deserializer.deserialize_map(ObjectVisitor)
    }
}

/// Validates rewritten `updated_input_json` syntax, required non-empty tool keys, and
/// Layer-0 constitutional `CommandSafetyGuard` rules (`S-13` §二 State 6 & §五).
pub fn validate_updated_approval_input(
    tool_name: &str,
    raw_json: &str,
    safety_guard: &dyn CommandSafetyGuard,
    redactor: &SecretRedactor,
    host_id: Option<&str>,
) -> Result<(), AppError> {
    let parsed: ValidatedApprovalInputObject = serde_json::from_str(raw_json).map_err(|_| {
        AppError::from_code(
            ErrorCode::InvalidApprovalInputJson,
            host_id.map(str::to_owned),
            None,
        )
    })?;

    let lower = tool_name.trim().to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "bash" | "shell" | "sh" | "execute_command" | "run_command" | "terminal"
    ) {
        let cmd = parsed
            .command
            .as_deref()
            .or(parsed.cmd.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                AppError::from_code(
                    ErrorCode::InvalidApprovalInputJson,
                    host_id.map(str::to_owned),
                    None,
                )
            })?;

        let verdict = safety_guard.evaluate(cmd);
        if verdict.is_blocked() {
            let mut err = verdict
                .to_app_error(host_id.map(str::to_owned), None)
                .unwrap_or_else(|| {
                    AppError::from_code(
                        ErrorCode::CommandBlockedByHostGuard,
                        host_id.map(str::to_owned),
                        None,
                    )
                });
            err.summary = redactor
                .redact_cow("修改后的命令命中系统安全护栏，不可执行")
                .into_owned();
            return Err(err);
        }
    } else if matches!(
        lower.as_str(),
        "edit" | "write" | "multiedit" | "notebookedit" | "str_replace" | "create_file"
    ) {
        let has_path = parsed
            .file_path
            .as_deref()
            .or(parsed.path.as_deref())
            .or(parsed.notebook_path.as_deref())
            .map(str::trim)
            .is_some_and(|s| !s.is_empty());
        if !has_path {
            return Err(AppError::from_code(
                ErrorCode::InvalidApprovalInputJson,
                host_id.map(str::to_owned),
                None,
            ));
        }
    }

    Ok(())
}

/// Builds a concise continuation prompt when waking a warm-hibernated (`hibernated = 1`)
/// approval via `--resume` (`FD-3` §3.3).
pub fn build_hibernated_wakeup_prompt(
    decision: ApprovalResolution,
    tool_name: &str,
    effective_input_json: &str,
) -> String {
    build_hibernated_wakeup_prompt_with_note(decision, tool_name, effective_input_json, None)
}

pub fn build_hibernated_wakeup_prompt_with_note(
    decision: ApprovalResolution,
    tool_name: &str,
    effective_input_json: &str,
    reject_note: Option<&str>,
) -> String {
    match decision {
        ApprovalResolution::AllowOnce | ApprovalResolution::AllowSession => format!(
            "先前休眠待命的工具调用（{tool_name}）已获用户批准。请使用以下确认后的参数继续执行并完成本轮任务：\n```json\n{effective_input_json}\n```"
        ),
        ApprovalResolution::Reject => match reject_note.map(str::trim).filter(|s| !s.is_empty()) {
            Some(note) => format!(
                "先前休眠待命的工具调用（{tool_name}）已被用户拒绝。用户附言指导：{note}\n请勿执行原操作，严格按照用户附言在当前上下文中调整方案或安全收敛。"
            ),
            None => format!(
                "先前休眠待命的工具调用（{tool_name}）已被用户拒绝。请勿执行该操作，并在当前上下文中安全收敛或给出替代方案。"
            ),
        },
    }
}

/// Checks whether a task permission level enforces Layer-1 AST approval gating.
pub fn requires_supervised_approval(level: PermissionLevel) -> bool {
    level == PermissionLevel::Supervised
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_adapters::{PendingToolApprovalRequest, TurnApprovalHandler};
    use cc_db::SqliteHostStore;
    use cc_protocol::{
        DisposalPolicy, DomainEvent, EffortLevel, ExecutorTriple, HarnessKind, ProjectSummary,
        RiskLevel, TaskDetail, TaskStatus, WorkMode,
    };

    #[tokio::test]
    async fn reject_with_plain_text_note_propagates_reason_without_json_error_or_corrupting_input() {
        let store = Arc::new(SqliteHostStore::open_in_memory("host-test").expect("mem store"));
        let now_ms = 1_000i64;
        store
            .commit_idempotent(
                Uuid::now_v7(),
                "client-1",
                HostMutation::RegisterProject {
                    project_id: "proj-1".to_owned(),
                    name: "demo".to_owned(),
                    repo_path: "/tmp/demo".to_owned(),
                    github_repo: None,
                    default_branch: "main".to_owned(),
                    fallback_chain: Vec::new(),
                    created_at_ms: now_ms,
                    event: DomainEvent::ProjectRegistered {
                        project: ProjectSummary {
                            project_id: "proj-1".to_owned(),
                            name: "demo".to_owned(),
                            repo_path: "/tmp/demo".to_owned(),
                            github_repo: None,
                            default_branch: "main".to_owned(),
                            safe_commands: Vec::new(),
                            deploy_command: None,
                            max_concurrent: 4,
                            fallback_chain: Vec::new(),
                            created_at_ms: now_ms,
                        },
                    },
                },
            )
            .await
            .expect("register proj");
        let triple = ExecutorTriple {
            harness: HarnessKind::Claude,
            model_id: "claude-sonnet-4-6".to_owned(),
            effort: EffortLevel::High,
        };
        let task = TaskDetail {
            host_id: "host-test".to_owned(),
            task_id: "task-1".to_owned(),
            project_id: "proj-1".to_owned(),
            title: "test".to_owned(),
            work_mode: WorkMode::Worktree,
            status: TaskStatus::Queued,
            last_turn_seq: 0,
            permission_level: PermissionLevel::Supervised,
            default_triple: triple.clone(),
            channel_id: Some("default".to_owned()),
            disposal_policy: DisposalPolicy::CreatePr,
            branch_name: Some("cc/test".to_owned()),
            base_branch: Some("main".to_owned()),
            worktree_path: Some("/tmp/demo".to_owned()),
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
            created_at_ms: now_ms + 1,
            updated_at_ms: now_ms + 1,
        };
        store
            .commit_idempotent(
                Uuid::now_v7(),
                "client-1",
                HostMutation::CreateTask {
                    task_id: "task-1".to_owned(),
                    project_id: "proj-1".to_owned(),
                    title: "test".to_owned(),
                    work_mode: WorkMode::Worktree,
                    worktree_path: Some("/tmp/demo".to_owned()),
                    branch_name: Some("cc/test".to_owned()),
                    base_branch: Some("main".to_owned()),
                    status: TaskStatus::Queued,
                    default_triple: triple,
                    channel_id: Some("default".to_owned()),
                    permission_level: PermissionLevel::Supervised,
                    team_template_json: None,
                    created_at_ms: now_ms + 1,
                    event: DomainEvent::TaskCreated { task },
                },
            )
            .await
            .expect("create task");

        let (tx, mut rx) = broadcast::channel(32);
        let mgr = Arc::new(ApprovalManager::new("host-test", Arc::clone(&store), tx));
        let mgr_for_wait = Arc::clone(&mgr);
        let wait_handle = tokio::spawn(async move {
            mgr_for_wait
                .request_approval(PendingToolApprovalRequest {
                    task_id: "task-1".to_owned(),
                    session_id: "sess-1".to_owned(),
                    tool_name: "Bash".to_owned(),
                    input_json: r#"{"command":"rm -rf dist"}"#.to_owned(),
                    risk: RiskLevel::High,
                    supports_updated_input: true,
                    session_trust_prefix: None,
                    external_thread_id: None,
                })
                .await
        });

        let approval_id = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let env = rx.recv().await.expect("env");
                if let DomainEvent::ApprovalRequested { approval_id, .. } = env.event {
                    break approval_id;
                }
            }
        })
        .await
        .expect("approval requested");
        assert_eq!(mgr.pending_waiter_count(), 1);

        let outcome = mgr
            .resolve_approval(
                Uuid::now_v7(),
                "client-1",
                approval_id.clone(),
                ApprovalResolution::Reject,
                Some("请不要删除 dist，改用 cargo check".to_owned()),
                Some("Desktop".to_owned()),
                2_000,
            )
            .await
            .expect("plain-text rejection note must not fail JSON validation");

        match outcome {
            ApprovalResolveOutcome::Resolved {
                decision,
                reject_note,
                effective_input_json,
                ..
            } => {
                assert_eq!(decision, ApprovalResolution::Reject);
                assert_eq!(
                    reject_note.as_deref(),
                    Some("请不要删除 dist，改用 cargo check")
                );
                assert_eq!(effective_input_json, r#"{"command":"rm -rf dist"}"#);
            }
            other => panic!("unexpected outcome: {other:?}"),
        }

        let waited = wait_handle.await.expect("join waiter");
        match waited {
            ApprovalWaitOutcome::Rejected { reason } => {
                assert!(reason.contains("请不要删除 dist，改用 cargo check"));
            }
            other => panic!("expected Rejected wait outcome, got {other:?}"),
        }

        let stored = store
            .get_approval(&approval_id)
            .await
            .expect("get approval")
            .expect("exists");
        assert!(
            stored.updated_input_json.is_none(),
            "reject note must not overwrite stored tool input JSON"
        );

        let wakeup = build_hibernated_wakeup_prompt_with_note(
            ApprovalResolution::Reject,
            "Bash",
            r#"{"command":"rm -rf dist"}"#,
            Some("改用 cargo check"),
        );
        assert!(wakeup.contains("用户附言指导：改用 cargo check"));
    }
}
