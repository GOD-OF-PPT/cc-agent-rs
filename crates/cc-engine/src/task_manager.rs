//! Host Task Lifecycle State Machine, Isolated Worktree Provisioning & Main-Dir Write Mutex (`S-09`).

use crate::lease::WorktreeLeaseManager;
use crate::project_manager::normalize_repo_path;
use crate::team_orchestrator::{redact_team_template, resolve_role_execution_target};
use crate::worktree::{
    create_isolated_worktree, derive_task_branch_name, ensure_agents_task_layout,
    remove_isolated_worktree,
};
use cc_crypto::SecretRedactor;
use cc_db::{CommitOutcome, HostMutation, HostStore, StoredTaskOrchestrationState};
use cc_protocol::{
    AppError, ClientCommand, ClientCommandEnvelope, DomainEvent, ErrorCode, EventEnvelope,
    ExecutorTriple, PermissionLevel, QuotaSnapshotDto, RecoveryAction, RoleSessionRuntimeSummary,
    TaskDetail, TaskStatus, WorkMode,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::{Mutex, broadcast};
use uuid::Uuid;

/// Runtime configuration for `TaskManager`.
#[derive(Debug, Clone)]
pub struct TaskManagerConfig {
    pub home_dir: Option<PathBuf>,
    pub managed_worktree_root: PathBuf,
    pub git_bin: PathBuf,
}

impl Default for TaskManagerConfig {
    fn default() -> Self {
        let home_dir = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from);
        let managed_worktree_root = home_dir
            .as_ref()
            .map(|h| h.join(".cc-agent-rs").join("worktrees"))
            .unwrap_or_else(|| PathBuf::from(".cc-agent-rs/worktrees"));
        Self {
            home_dir,
            managed_worktree_root,
            git_bin: PathBuf::from("git"),
        }
    }
}

impl TaskManagerConfig {
    pub fn for_testing(home_dir: PathBuf, managed_worktree_root: PathBuf) -> Self {
        Self {
            home_dir: Some(home_dir),
            managed_worktree_root,
            git_bin: PathBuf::from("git"),
        }
    }
}

/// Result of handling an `S-09` task lifecycle command.
#[derive(Debug, Clone, PartialEq)]
pub enum TaskCommandOutcome {
    TaskCreated {
        task: Box<TaskDetail>,
        event_seq: u64,
    },
    TaskCancelled {
        task_id: String,
        event_seq: u64,
    },
    DuplicateIgnored {
        result_seq: u64,
    },
}

/// Validates legal 9-state `TaskStatus` lifecycle transitions (`domain-spec.md` §1.3 & `S-09` §6.2),
/// delegating to `cc-db`'s single source of truth so transaction enforcement and engine helpers never drift.
pub fn can_transition_task_status(from: TaskStatus, to: TaskStatus) -> bool {
    cc_db::is_valid_task_status_transition(from, to)
}

fn validate_task_branch_name(raw: &str, host_id: Option<&str>) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 128
        || trimmed.starts_with('-')
        || trimmed.contains("..")
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(AppError {
            code: ErrorCode::GitWorktreeCreateFailed,
            host_id: host_id.map(str::to_owned),
            harness: None,
            summary: "基线分支名称无效，请更换合法分支名后重试".to_owned(),
            recovery: RecoveryAction {
                kind: "change_base_branch".to_owned(),
                label: "更换基线分支重试".to_owned(),
            },
            drift_conflict: None,
            conflict_files: None,
        });
    }
    Ok(trimmed.to_owned())
}

/// Optional host hook invoked when a task transitions to `Cancelled` (e.g. reaping live PTY trees).
pub type TaskCleanupHook = Arc<dyn Fn(&str) + Send + Sync>;

/// Host-side Task lifecycle, Worktree provisioning, and `main_dir` mutex coordinator (`S-09`).
pub struct TaskManager<S: HostStore> {
    host_id: String,
    store: Arc<S>,
    leases: Arc<WorktreeLeaseManager>,
    config: TaskManagerConfig,
    redactor: Arc<SecretRedactor>,
    create_lock: Mutex<()>,
    broadcast_tx: broadcast::Sender<EventEnvelope>,
    on_task_cancelled: Option<TaskCleanupHook>,
}

impl<S: HostStore> TaskManager<S> {
    pub fn new(
        host_id: impl Into<String>,
        store: Arc<S>,
        leases: Arc<WorktreeLeaseManager>,
        config: TaskManagerConfig,
    ) -> Self {
        let (broadcast_tx, _) = broadcast::channel(512);
        Self {
            host_id: host_id.into(),
            store,
            leases,
            config,
            redactor: Arc::new(SecretRedactor::new()),
            create_lock: Mutex::new(()),
            broadcast_tx,
            on_task_cancelled: None,
        }
    }

    /// Attaches a host teardown callback invoked when a task is cancelled (e.g. closing `PtySessionManager`
    /// sessions so cancelling a task leaves `0` surviving background dev servers, `S-15` §一 #1).
    pub fn with_task_cleanup_hook(mut self, hook: TaskCleanupHook) -> Self {
        self.on_task_cancelled = Some(hook);
        self
    }

    pub fn subscribe(&self) -> broadcast::Receiver<EventEnvelope> {
        self.broadcast_tx.subscribe()
    }

    pub fn leases(&self) -> &Arc<WorktreeLeaseManager> {
        &self.leases
    }

    pub async fn list_tasks(&self, project_id: Option<&str>) -> Result<Vec<TaskDetail>, AppError> {
        self.store
            .list_tasks(project_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))
    }

    pub async fn get_task(&self, task_id: &str) -> Result<Option<TaskDetail>, AppError> {
        self.store
            .get_task(task_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))
    }

    pub async fn handle_command(
        &self,
        envelope: ClientCommandEnvelope,
        now_ms: i64,
    ) -> Result<TaskCommandOutcome, AppError> {
        match envelope.command {
            ClientCommand::CreateTask {
                project_id,
                title,
                work_mode,
                base_branch,
                triple,
                channel_id,
                permission_level,
                team_template_id,
            } => {
                self.handle_create_task(
                    envelope.client_cmd_id,
                    &envelope.client_pubkey_hex,
                    project_id,
                    title,
                    work_mode,
                    base_branch,
                    triple,
                    channel_id,
                    permission_level,
                    team_template_id,
                    now_ms,
                )
                .await
            }
            ClientCommand::CancelTask { task_id } => {
                self.handle_cancel_task(
                    envelope.client_cmd_id,
                    &envelope.client_pubkey_hex,
                    task_id,
                    now_ms,
                )
                .await
            }
            _ => Err(AppError {
                code: ErrorCode::InvalidProjectConfig,
                host_id: Some(self.host_id.clone()),
                harness: None,
                summary: "当前处理器仅接收任务生命周期指令".to_owned(),
                recovery: RecoveryAction {
                    kind: "retry_operation".to_owned(),
                    label: "重试操作".to_owned(),
                },
                drift_conflict: None,
                conflict_files: None,
            }),
        }
    }

    /// Transitions a task's status atomically inside SQLite's single-writer transaction
    /// with strict 9-state lifecycle validation and `main_dir` revival mutex protection.
    pub async fn transition_task_status(
        &self,
        cmd_id: Uuid,
        client_pubkey_hex: &str,
        task_id: &str,
        next_status: TaskStatus,
        reason: Option<String>,
        now_ms: i64,
    ) -> Result<u64, AppError> {
        let safe_reason = reason.map(|r| self.redactor.redact(&r));
        let outcome = self
            .store
            .commit_idempotent(
                cmd_id,
                client_pubkey_hex,
                HostMutation::UpdateTaskStatus {
                    task_id: task_id.to_owned(),
                    status: next_status,
                    reason: safe_reason,
                    updated_at_ms: now_ms,
                },
            )
            .await
            .map_err(|e| match e {
                cc_db::DbError::TaskNotFound(_) => AppError {
                    code: ErrorCode::InvalidProjectConfig,
                    host_id: Some(self.host_id.clone()),
                    harness: None,
                    summary: "目标任务不存在，请刷新任务列表后重试".to_owned(),
                    recovery: RecoveryAction {
                        kind: "sync_latest_events".to_owned(),
                        label: "同步最新状态".to_owned(),
                    },
                    drift_conflict: None,
                    conflict_files: None,
                },
                other => other.to_app_error(Some(self.host_id.clone())),
            })?;

        match outcome {
            CommitOutcome::Applied { envelope } => {
                let seq = envelope.event_seq;
                let _ = self.broadcast_tx.send(*envelope);
                Ok(seq)
            }
            CommitOutcome::Duplicate { result_seq } => Ok(result_seq),
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn handle_create_task(
        &self,
        client_cmd_id: Uuid,
        client_pubkey_hex: &str,
        project_id: String,
        title: String,
        work_mode: WorkMode,
        base_branch: Option<String>,
        mut triple: ExecutorTriple,
        channel_id: Option<String>,
        permission_level: Option<PermissionLevel>,
        team_template_id: Option<String>,
        now_ms: i64,
    ) -> Result<TaskCommandOutcome, AppError> {
        if let Some(result_seq) = self
            .store
            .find_dedup_seq(client_cmd_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            return Ok(TaskCommandOutcome::DuplicateIgnored { result_seq });
        }

        let trimmed_title = title.trim();
        if trimmed_title.is_empty() || trimmed_title.chars().count() > 120 {
            return Err(AppError {
                code: ErrorCode::InvalidProjectConfig,
                host_id: Some(self.host_id.clone()),
                harness: None,
                summary: "任务标题不能为空且长度不得超过 120 个字符".to_owned(),
                recovery: RecoveryAction {
                    kind: "edit_task_form".to_owned(),
                    label: "补充任务标题".to_owned(),
                },
                drift_conflict: None,
                conflict_files: None,
            });
        }
        // Redact title BEFORE deriving Git branch name so raw secrets never enter Git refs (`CS-10`)
        let safe_title = self.redactor.redact(trimmed_title);

        // Serialize worktree provisioning & main_dir write-mutex checks across concurrent clients (`S-09` §4.2)
        let _guard = self.create_lock.lock().await;
        if let Some(result_seq) = self
            .store
            .find_dedup_seq(client_cmd_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            return Ok(TaskCommandOutcome::DuplicateIgnored { result_seq });
        }

        let Some(project) = self
            .store
            .get_project(&project_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        else {
            return Err(AppError {
                code: ErrorCode::InvalidProjectConfig,
                host_id: Some(self.host_id.clone()),
                harness: None,
                summary: "所属项目不存在，请刷新项目列表后重试".to_owned(),
                recovery: RecoveryAction {
                    kind: "sync_latest_events".to_owned(),
                    label: "同步最新状态".to_owned(),
                },
                drift_conflict: None,
                conflict_files: None,
            });
        };

        let host_settings = self
            .store
            .get_effective_settings()
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;

        let raw_base = base_branch
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&project.default_branch);
        let resolved_base_branch = validate_task_branch_name(raw_base, Some(&self.host_id))?;
        if self.redactor.redact(&resolved_base_branch) != resolved_base_branch {
            return Err(AppError::from_code(
                ErrorCode::GitWorktreeCreateFailed,
                Some(self.host_id.clone()),
                None,
            ));
        }

        // FD-7 §7.1: single-task permission_level override NEVER mutates Project or Host defaults
        let resolved_permission = permission_level.unwrap_or(host_settings.permission_level);
        let disposal_policy = host_settings.disposal_policy;

        // S-25 §一 #1: optional 5-role Team Template snapshot (copied into tasks.team_template_json
        // so deleting/editing the template later never affects existing tasks).
        let clean_template_id = team_template_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let (initial_status, team_template_json, team_topology) =
            if let Some(ref tpl_id) = clean_template_id {
                let Some(mut tpl) = self
                    .store
                    .get_team_template(tpl_id)
                    .await
                    .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
                else {
                    return Err(AppError::from_code(
                        ErrorCode::InvalidTeamTemplate,
                        Some(self.host_id.clone()),
                        None,
                    )
                    .with_summary("所选 5 角色团队模板不存在，请刷新模板列表后重试"));
                };
                redact_team_template(&mut tpl, &self.redactor);
                let quota_snapshots: Vec<QuotaSnapshotDto> = self
                    .store
                    .list_quota_snapshots()
                    .await
                    .unwrap_or_default()
                    .into_iter()
                    .map(|q| QuotaSnapshotDto {
                        harness: q.harness,
                        channel_id: q.channel_id,
                        usage_pct: q.usage_pct,
                        health: q.health,
                        resets_at_ms: q.resets_at_ms,
                        updated_at_ms: q.updated_at_ms,
                    })
                    .collect();
                let doctor = self.store.get_host_doctor_report().await.ok().flatten();
                let roles: Vec<RoleSessionRuntimeSummary> = tpl
                    .bindings
                    .iter()
                    .map(|binding| {
                        let resolved = resolve_role_execution_target(
                            &binding.role,
                            &tpl,
                            resolved_permission,
                            &quota_snapshots,
                            &host_settings,
                            doctor.as_ref(),
                            now_ms,
                        );
                        RoleSessionRuntimeSummary {
                            role: binding.role.clone(),
                            resolved_triple: resolved.triple,
                            permission_level: resolved.permission_level,
                            active_process: false,
                            waiting_write_lease: false,
                            context_usage_pct: 0.0,
                            updated_at_ms: now_ms,
                        }
                    })
                    .collect();
                let orch = StoredTaskOrchestrationState {
                    template_id: Some(tpl.template_id.clone()),
                    template: Some(tpl),
                    active_plan: None,
                    plan_history: Vec::new(),
                    roles,
                    subtasks: Vec::new(),
                    agents_md_proposals: Vec::new(),
                    supervisor: None,
                    escalation_history: Vec::new(),
                };
                let serialized = serde_json::to_string(&orch).map_err(|_| {
                    AppError::from_code(
                        ErrorCode::InvalidTeamTemplate,
                        Some(self.host_id.clone()),
                        None,
                    )
                })?;
                let snapshot = orch.to_topology_snapshot().map(Box::new);
                (TaskStatus::Planning, Some(serialized), snapshot)
            } else {
                (TaskStatus::Queued, None, None)
            };

        if work_mode == WorkMode::MainDir
            && resolved_permission != PermissionLevel::ReadOnly
            && self
                .store
                .find_active_main_dir_write_task(&project_id)
                .await
                .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
                .is_some()
        {
            return Err(AppError::from_code(
                ErrorCode::WorkspaceMainDirBusy,
                Some(self.host_id.clone()),
                None,
            ));
        }

        let task_id = format!("task-{}", Uuid::now_v7().simple());
        let repo_path = PathBuf::from(&project.repo_path);

        let (branch_name, created_worktree_path): (Option<String>, Option<PathBuf>) =
            match work_mode {
                WorkMode::Worktree => {
                    let branch = derive_task_branch_name(&safe_title, &task_id);
                    let wt_path = self
                        .config
                        .managed_worktree_root
                        .join(&project_id)
                        .join(&task_id);
                    create_isolated_worktree(
                        &self.config.git_bin,
                        &repo_path,
                        &wt_path,
                        &branch,
                        &resolved_base_branch,
                        Some(&self.host_id),
                    )
                    .await?;
                    (Some(branch), Some(wt_path))
                }
                WorkMode::MainDir => {
                    ensure_agents_task_layout(&self.config.git_bin, &repo_path)
                        .await
                        .map_err(|_| {
                            AppError::from_code(
                                ErrorCode::GitWorktreeCreateFailed,
                                Some(self.host_id.clone()),
                                None,
                            )
                        })?;
                    (Some(resolved_base_branch.clone()), None)
                }
            };

        let normalized_wt = created_worktree_path.as_ref().map(|wt| {
            normalize_repo_path(
                &wt.to_string_lossy(),
                self.config.home_dir.as_deref(),
                Some(&self.host_id),
            )
            .unwrap_or_else(|_| wt.to_string_lossy().into_owned())
        });

        triple.model_id = self.redactor.redact(&triple.model_id);
        let resolved_channel = channel_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| self.redactor.redact(s))
            .unwrap_or_else(|| "default".to_owned());
        let detail = TaskDetail {
            host_id: self.host_id.clone(),
            task_id: task_id.clone(),
            project_id: project_id.clone(),
            title: safe_title,
            work_mode,
            status: initial_status,
            last_turn_seq: 0,
            permission_level: resolved_permission,
            default_triple: triple.clone(),
            channel_id: Some(resolved_channel.clone()),
            disposal_policy,
            branch_name: branch_name.clone(),
            base_branch: Some(resolved_base_branch),
            worktree_path: normalized_wt.map(|w| self.redactor.redact(&w)),
            pending_approval_count: 0,
            session_trust_rules: Vec::new(),
            checkpoints: None,
            safe_switchback: None,
            external_takeover: None,
            goal_state: None,
            active_plan: None,
            team_topology,
            muted_until_ms: None,
            archived_at_ms: None,
            created_at_ms: now_ms,
            updated_at_ms: now_ms,
        };

        let commit_res = self
            .store
            .commit_idempotent(
                client_cmd_id,
                client_pubkey_hex,
                HostMutation::CreateTask {
                    task_id: detail.task_id.clone(),
                    project_id: detail.project_id.clone(),
                    title: detail.title.clone(),
                    work_mode: detail.work_mode,
                    branch_name: detail.branch_name.clone(),
                    base_branch: detail.base_branch.clone(),
                    worktree_path: detail.worktree_path.clone(),
                    status: detail.status,
                    permission_level: detail.permission_level,
                    default_triple: detail.default_triple.clone(),
                    channel_id: Some(resolved_channel),
                    team_template_json,
                    created_at_ms: detail.created_at_ms,
                    event: DomainEvent::TaskCreated {
                        task: detail.clone(),
                    },
                },
            )
            .await;

        match commit_res {
            Ok(CommitOutcome::Applied { envelope }) => {
                let seq = envelope.event_seq;
                let _ = self.broadcast_tx.send(*envelope);
                Ok(TaskCommandOutcome::TaskCreated {
                    task: Box::new(detail),
                    event_seq: seq,
                })
            }
            Ok(CommitOutcome::Duplicate { result_seq }) => {
                if let Some(wt) = &created_worktree_path {
                    let _ = remove_isolated_worktree(
                        &self.config.git_bin,
                        &repo_path,
                        wt,
                        branch_name.as_deref(),
                    )
                    .await;
                }
                Ok(TaskCommandOutcome::DuplicateIgnored { result_seq })
            }
            Err(db_err) => {
                if let Some(wt) = &created_worktree_path {
                    let _ = remove_isolated_worktree(
                        &self.config.git_bin,
                        &repo_path,
                        wt,
                        branch_name.as_deref(),
                    )
                    .await;
                }
                Err(db_err.to_app_error(Some(self.host_id.clone())))
            }
        }
    }

    async fn handle_cancel_task(
        &self,
        client_cmd_id: Uuid,
        client_pubkey_hex: &str,
        task_id: String,
        now_ms: i64,
    ) -> Result<TaskCommandOutcome, AppError> {
        if let Some(result_seq) = self
            .store
            .find_dedup_seq(client_cmd_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            return Ok(TaskCommandOutcome::DuplicateIgnored { result_seq });
        }

        let task_opt = self.store.get_task(&task_id).await.ok().flatten();
        let seq = self
            .transition_task_status(
                client_cmd_id,
                client_pubkey_hex,
                &task_id,
                TaskStatus::Cancelled,
                Some("用户取消任务".to_owned()),
                now_ms,
            )
            .await?;

        if let Some(ref task) = task_opt {
            let ckpt_root = task
                .worktree_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from);
            let resolved_root = match ckpt_root {
                Some(p) => Some(p),
                None => self
                    .store
                    .get_project(&task.project_id)
                    .await
                    .ok()
                    .flatten()
                    .map(|p| PathBuf::from(p.repo_path.trim()))
                    .filter(|p| !p.as_os_str().is_empty()),
            };
            if let Some(root) = resolved_root {
                crate::checkpoint::purge_task_checkpoint_namespace(
                    &self.config.git_bin,
                    &root,
                    &task_id,
                )
                .await;
            }
        }

        if let Some(hook) = &self.on_task_cancelled {
            hook(&task_id);
        }

        Ok(TaskCommandOutcome::TaskCancelled {
            task_id,
            event_seq: seq,
        })
    }

    /// Helper exposing safe worktree cleanup for archival / teardown paths.
    pub async fn cleanup_worktree_for_path(
        &self,
        repo_path: &Path,
        worktree_path: &Path,
    ) -> Result<(), std::io::Error> {
        remove_isolated_worktree(&self.config.git_bin, repo_path, worktree_path, None).await
    }
}
