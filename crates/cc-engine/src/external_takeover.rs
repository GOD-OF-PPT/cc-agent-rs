//! External CLI session discovery, zero-copy redacted preview, TOCTOU lock guard,
//! idempotent takeover, release, and byte-cursor delta catch-up (`S-22` / `UC-11` / `M2 5/5`).

use cc_adapters::{
    DiscoveredExternalSession, ExternalSessionScanner, build_official_resume_command,
};
use cc_crypto::SecretRedactor;
use cc_db::{
    CommitOutcome, ExternalSessionSyncCommit, ExternalTakeoverCommit, HostStore,
    StoredExternalTakeoverMeta, parse_external_takeover_meta_from_lineage,
};
use cc_protocol::{
    AppError, DisposalPolicy, EffortLevel, ErrorCode, EventEnvelope, ExecutorTriple,
    ExternalPreviewEntry, ExternalSessionPreview, ExternalSessionSummary, HarnessKind,
    PermissionLevel, ProjectSummary, RoleSlot, TaskDetail, TaskStatus, WorkMode,
    builtin_project_fallback_chain,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// Outcome returned by [`takeover_external_session`].
#[derive(Debug, Clone)]
pub struct ExternalTakeoverOutcome {
    pub task_id: String,
    pub external_id: String,
    pub harness: HarnessKind,
    pub delta_items: u32,
    pub event_seq: u64,
    pub converged_duplicate: bool,
    pub envelopes: Vec<EventEnvelope>,
}

/// Outcome returned by [`release_external_session`] and [`sync_external_session_delta`].
#[derive(Debug, Clone)]
pub struct ExternalSyncOutcome {
    pub task_id: String,
    pub external_id: String,
    pub harness: HarnessKind,
    pub released: bool,
    pub resume_command: String,
    pub delta_items: u32,
    pub event_seq: u64,
    pub envelope: Option<EventEnvelope>,
}

/// Collects `(managed_native_ids, taken_over_map)` from `HostStore` so discovery filters out
/// self-spawned cc-agent-rs sessions while annotating already taken-over external sessions (`S-22`).
pub async fn collect_external_session_index<S: HostStore>(
    store: &S,
) -> Result<(HashSet<(HarnessKind, String)>, HashMap<(HarnessKind, String), String>), AppError> {
    let sessions = store
        .list_all_sessions()
        .await
        .map_err(|e| e.to_app_error(None))?;
    let tasks = store
        .list_tasks(None)
        .await
        .map_err(|e| e.to_app_error(None))?;

    let mut active_task_ids: HashSet<String> = HashSet::new();
    let mut taken_over_map: HashMap<(HarnessKind, String), String> = HashMap::new();
    for t in &tasks {
        if !matches!(t.status, TaskStatus::Completed | TaskStatus::Cancelled) {
            active_task_ids.insert(t.task_id.clone());
            if let Some(ref ext) = t.external_takeover {
                taken_over_map
                    .entry((ext.harness, ext.external_id.clone()))
                    .or_insert_with(|| t.task_id.clone());
            }
        }
    }

    let mut managed_native_ids: HashSet<(HarnessKind, String)> = HashSet::new();
    for s in sessions {
        if let Some(ref ext_id) = s.external_thread_id {
            let trimmed = ext_id.trim();
            if trimmed.is_empty() {
                continue;
            }
            let matches_external_origin = s.session_kind == "external_takeover"
                || parse_external_takeover_meta_from_lineage(&s.lineage_bridge_json).is_some_and(
                    |meta| meta.harness == s.triple.harness && meta.external_id == trimmed,
                );
            if !matches_external_origin {
                managed_native_ids.insert((s.triple.harness, trimmed.to_owned()));
            } else if active_task_ids.contains(&s.task_id) {
                taken_over_map
                    .entry((s.triple.harness, trimmed.to_owned()))
                    .or_insert_with(|| s.task_id.clone());
            }
        }
    }

    Ok((managed_native_ids, taken_over_map))
}

/// Incrementally lists discoverable external CLI sessions on the Host (`S-22` §一 #1).
pub async fn list_external_sessions<S: HostStore>(
    store: &S,
    scanner: &ExternalSessionScanner,
) -> Result<Vec<ExternalSessionSummary>, AppError> {
    let (managed_native_ids, taken_over_map) = collect_external_session_index(store).await?;
    let discovered = scanner.discover_sessions(&managed_native_ids, &taken_over_map);
    Ok(discovered.into_iter().map(|d| d.summary).collect())
}

/// Generates a zero-copy redacted preview + live lock status for a single external session (`S-22`).
pub async fn preview_external_session<S: HostStore>(
    host_id: &str,
    store: &S,
    scanner: &ExternalSessionScanner,
    external_id: &str,
    harness: HarnessKind,
) -> Result<ExternalSessionPreview, AppError> {
    let trimmed = external_id.trim();
    if trimmed.is_empty() {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            Some(host_id.to_owned()),
            Some(harness),
        )
        .with_summary("外部会话 ID 不能为空"));
    }
    let (managed_native_ids, taken_over_map) = collect_external_session_index(store).await?;
    scanner
        .preview_session(harness, trimmed, &managed_native_ids, &taken_over_map)
        .ok_or_else(|| {
            AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(host_id.to_owned()),
                Some(harness),
            )
            .with_summary("未在本机找到该外部终端会话，请刷新列表后重试")
        })
}

fn default_triple_for_harness(harness: HarnessKind) -> ExecutorTriple {
    match harness {
        HarnessKind::Claude => ExecutorTriple {
            harness,
            model_id: "claude-opus-5-5".to_owned(),
            effort: EffortLevel::High,
        },
        HarnessKind::Agy => ExecutorTriple {
            harness,
            model_id: "claude-opus-5-5-high".to_owned(),
            effort: EffortLevel::High,
        },
        HarnessKind::Droid => ExecutorTriple {
            harness,
            model_id: "claude-opus-5-5".to_owned(),
            effort: EffortLevel::High,
        },
        HarnessKind::Codex => ExecutorTriple {
            harness,
            model_id: "gpt-6.2-sol".to_owned(),
            effort: EffortLevel::Xhigh,
        },
    }
}

fn normalize_path_key(raw: &str) -> String {
    let p = Path::new(raw.trim());
    std::fs::canonicalize(p)
        .unwrap_or_else(|_| p.to_path_buf())
        .to_string_lossy()
        .trim_end_matches(['/', '\\'])
        .to_owned()
}

fn derive_project_name(repo_path: &str) -> String {
    Path::new(repo_path)
        .file_name()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("external-workspace")
        .to_owned()
}

/// Context payload for [`takeover_external_session`].
pub struct TakeoverExternalSessionCtx<'a> {
    pub host_id: &'a str,
    pub cmd_id: Uuid,
    pub client_pubkey: &'a str,
    pub external_id: &'a str,
    pub harness: HarnessKind,
    pub now_ms: i64,
}

/// Atomically takes over an external CLI session into a managed cc-agent-rs Task (`S-22` §一 #2–#3).
///
/// Enforces:
/// 1. Atomic TOCTOU active process/file lock re-check (`EXTERNAL_SESSION_LOCKED`).
/// 2. Dual-device single-task deduplication on `(harness, external_id)`.
/// 3. Auto-match or auto-register local Git project + initial redacted preview / re-takeover delta.
pub async fn takeover_external_session<S: HostStore>(
    store: &S,
    scanner: &ExternalSessionScanner,
    redactor: &SecretRedactor,
    ctx: TakeoverExternalSessionCtx<'_>,
) -> Result<ExternalTakeoverOutcome, AppError> {
    let TakeoverExternalSessionCtx {
        host_id,
        cmd_id,
        client_pubkey,
        external_id,
        harness,
        now_ms,
    } = ctx;
    let clean_ext_id = external_id.trim();
    if clean_ext_id.is_empty() {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            Some(host_id.to_owned()),
            Some(harness),
        )
        .with_summary("外部会话 ID 不能为空"));
    }

    if let Some(result_seq) = store
        .find_dedup_seq(cmd_id)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?
    {
        let existing_tid = find_existing_takeover_task(store, harness, clean_ext_id)
            .await
            .map(|(t, _)| t.task_id)
            .unwrap_or_default();
        return Ok(ExternalTakeoverOutcome {
            task_id: existing_tid,
            external_id: clean_ext_id.to_owned(),
            harness,
            delta_items: 0,
            event_seq: result_seq,
            converged_duplicate: true,
            envelopes: Vec::new(),
        });
    }

    let (managed_native_ids, taken_over_map) = collect_external_session_index(store).await?;
    let found: DiscoveredExternalSession = scanner
        .find_session(harness, clean_ext_id, &managed_native_ids, &taken_over_map)
        .ok_or_else(|| {
            AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(host_id.to_owned()),
                Some(harness),
            )
            .with_summary("未在本机找到该外部终端会话，可能已被移动或清理")
        })?;

    // Check if an existing non-terminal task already tracks this `(harness, external_id)`
    let existing = find_existing_takeover_task(store, harness, clean_ext_id).await;

    // Atomic TOCTOU lock & symlink-safety check right before state commit (`S-22` §4.2 row 1 / `B-03`)
    let file_meta = std::fs::symlink_metadata(&found.log_path).map_err(|_| {
        AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            Some(host_id.to_owned()),
            Some(harness),
        )
        .with_summary("外部会话日志文件不可访问，请刷新列表后重试")
    })?;
    if file_meta.file_type().is_symlink() || !file_meta.is_file() {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            Some(host_id.to_owned()),
            Some(harness),
        )
        .with_summary("已拦截符号链接外部会话日志，禁止接管非常规日志文件"));
    }
    let live_mtime_ms = file_meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(found.summary.updated_at_ms);
    if scanner.is_session_locked(harness, clean_ext_id, &found.log_path, live_mtime_ms) {
        return Err(AppError::from_code(
            ErrorCode::ExternalSessionLocked,
            Some(host_id.to_owned()),
            Some(harness),
        ));
    }

    let resume_command = redactor
        .redact_cow(&build_official_resume_command(harness, clean_ext_id))
        .into_owned();

    // If re-taking over a previously released task, read strictly the delta appended since cursor!
    let (initial_entries, synced_cursor_bytes): (Vec<ExternalPreviewEntry>, u64) =
        if let Some((_, ref prev_meta)) = existing {
            if prev_meta.released {
                let delta = scanner
                    .read_delta_since_cursor(
                        harness,
                        clean_ext_id,
                        &found.log_path,
                        prev_meta.synced_cursor_bytes,
                    )
                    .map_err(|e| {
                        AppError::from_code(
                            ErrorCode::InternalError,
                            Some(host_id.to_owned()),
                            Some(harness),
                        )
                        .with_summary(format!("增量读取外部会话失败：{e}"))
                    })?;
                if delta.locked_by_external {
                    return Err(AppError::from_code(
                        ErrorCode::ExternalSessionLocked,
                        Some(host_id.to_owned()),
                        Some(harness),
                    ));
                }
                (delta.entries, delta.new_cursor_bytes)
            } else {
                (Vec::new(), prev_meta.synced_cursor_bytes)
            }
        } else {
            let preview = scanner
                .preview_session(harness, clean_ext_id, &managed_native_ids, &taken_over_map)
                .ok_or_else(|| {
                    AppError::from_code(
                        ErrorCode::InvalidProjectConfig,
                        Some(host_id.to_owned()),
                        Some(harness),
                    )
                    .with_summary("读取外部会话脱敏预览失败")
                })?;
            if preview.summary.locked_by_external {
                return Err(AppError::from_code(
                    ErrorCode::ExternalSessionLocked,
                    Some(host_id.to_owned()),
                    Some(harness),
                ));
            }
            (preview.entries, found.cursor_bytes)
        };

    // Match existing project by normalized repo_path, or prepare an auto-registered ProjectSummary.
    let projects = store
        .list_projects()
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    let target_norm = normalize_path_key(&found.summary.repo_path);
    let matched_project = projects
        .iter()
        .find(|p| normalize_path_key(&p.repo_path) == target_norm);

    let (project_id, auto_register_project) = if let Some(p) = matched_project {
        (p.project_id.clone(), None)
    } else {
        let new_pid = format!("proj-{}", Uuid::now_v7());
        let repo_clean = redactor.redact_cow(&found.summary.repo_path).into_owned();
        let proj = ProjectSummary {
            project_id: new_pid.clone(),
            name: derive_project_name(&repo_clean),
            repo_path: repo_clean,
            github_repo: None,
            default_branch: found
                .summary
                .branch_name
                .clone()
                .unwrap_or_else(|| "main".to_owned()),
            safe_commands: Vec::new(),
            deploy_command: None,
            max_concurrent: 3,
            fallback_chain: builtin_project_fallback_chain(),
            created_at_ms: now_ms,
        };
        (new_pid, Some(proj))
    };

    let task_id = existing
        .as_ref()
        .map(|(t, _)| t.task_id.clone())
        .unwrap_or_else(|| format!("task-{}", Uuid::now_v7()));
    let meta = StoredExternalTakeoverMeta {
        external_id: clean_ext_id.to_owned(),
        harness,
        released: false,
        resume_command: resume_command.clone(),
        synced_cursor_bytes,
        log_path: Some(found.log_path.to_string_lossy().into_owned()),
    };
    let branch_name = found
        .summary
        .branch_name
        .clone()
        .or_else(|| Some("main".to_owned()));
    let title = if found.summary.title.trim().is_empty() {
        format!("接管外部会话 · {clean_ext_id}")
    } else {
        redactor.redact_cow(&found.summary.title).into_owned()
    };

    let task = TaskDetail {
        host_id: host_id.to_owned(),
        task_id: task_id.clone(),
        project_id,
        title,
        work_mode: WorkMode::MainDir,
        status: TaskStatus::PausedStandby,
        last_turn_seq: 0,
        permission_level: PermissionLevel::Supervised,
        default_triple: default_triple_for_harness(harness),
        channel_id: Some("default".to_owned()),
        disposal_policy: DisposalPolicy::KeepWorktree,
        branch_name: branch_name.clone(),
        base_branch: branch_name,
        worktree_path: Some(redactor.redact_cow(&found.summary.repo_path).into_owned()),
        pending_approval_count: 0,
        session_trust_rules: Vec::new(),
        checkpoints: None,
        safe_switchback: None,
        external_takeover: Some(Box::new(meta.to_public_info())),
        goal_state: None,
        active_plan: None,
        team_topology: None,
        muted_until_ms: None,
        archived_at_ms: None,
        created_at_ms: now_ms,
        updated_at_ms: now_ms,
    };

    let delta_items = u32::try_from(initial_entries.len()).unwrap_or(u32::MAX);
    let (commit, resolved_tid, envelopes) = store
        .commit_external_takeover_idempotent(
            cmd_id,
            client_pubkey,
            ExternalTakeoverCommit {
                auto_register_project,
                task,
                meta,
                initial_entries,
                updated_at_ms: now_ms,
            },
        )
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;

    match commit {
        CommitOutcome::Duplicate { result_seq } => Ok(ExternalTakeoverOutcome {
            task_id: resolved_tid,
            external_id: clean_ext_id.to_owned(),
            harness,
            delta_items: 0,
            event_seq: result_seq,
            converged_duplicate: true,
            envelopes: Vec::new(),
        }),
        CommitOutcome::Applied { envelope } => Ok(ExternalTakeoverOutcome {
            task_id: resolved_tid,
            external_id: clean_ext_id.to_owned(),
            harness,
            delta_items,
            event_seq: envelope.event_seq,
            converged_duplicate: false,
            envelopes,
        }),
    }
}

/// Context payload for [`release_external_session`].
pub struct ReleaseExternalSessionCtx<'a> {
    pub host_id: &'a str,
    pub cmd_id: Uuid,
    pub client_pubkey: &'a str,
    pub task_id: &'a str,
    pub is_task_running: bool,
    pub now_ms: i64,
}

/// Releases an externally taken-over task back to the user's local terminal CLI (`S-22` §一 #3).
pub async fn release_external_session<S: HostStore>(
    store: &S,
    redactor: &SecretRedactor,
    ctx: ReleaseExternalSessionCtx<'_>,
) -> Result<ExternalSyncOutcome, AppError> {
    let ReleaseExternalSessionCtx {
        host_id,
        cmd_id,
        client_pubkey,
        task_id,
        is_task_running,
        now_ms,
    } = ctx;
    if is_task_running {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            Some(host_id.to_owned()),
            None,
        )
        .with_summary("任务正在执行中，请先等待当前轮次落定或中断后再释放回本地终端"));
    }

    let Some(task) = store
        .get_task(task_id)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?
    else {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            Some(host_id.to_owned()),
            None,
        )
        .with_summary("目标任务不存在，无法释放外部会话"));
    };
    if matches!(task.status, TaskStatus::Completed | TaskStatus::Cancelled) {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            Some(host_id.to_owned()),
            Some(task.default_triple.harness),
        )
        .with_summary("已完结任务无法释放外部会话"));
    }

    let active_sess = store
        .get_active_session(task_id, RoleSlot::Implementer)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    let mut meta = active_sess
        .as_ref()
        .and_then(|s| parse_external_takeover_meta_from_lineage(&s.lineage_bridge_json))
        .or_else(|| {
            task.external_takeover.as_ref().map(|e| StoredExternalTakeoverMeta {
                external_id: e.external_id.clone(),
                harness: e.harness,
                released: e.released,
                resume_command: e.resume_command.clone(),
                synced_cursor_bytes: e.synced_cursor_bytes,
                log_path: None,
            })
        })
        .ok_or_else(|| {
            AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(host_id.to_owned()),
                Some(task.default_triple.harness),
            )
            .with_summary("当前任务并非接管的外部会话，无需释放回本地终端")
        })?;

    if meta.resume_command.trim().is_empty() {
        meta.resume_command = redactor
            .redact_cow(&build_official_resume_command(meta.harness, &meta.external_id))
            .into_owned();
    }
    meta.released = true;

    let ext_id = meta.external_id.clone();
    let harness = meta.harness;
    let resume_command = meta.resume_command.clone();
    let commit = store
        .commit_external_session_sync_idempotent(
            cmd_id,
            client_pubkey,
            ExternalSessionSyncCommit {
                task_id: task_id.to_owned(),
                meta,
                locked_by_external: false,
                appended_entries: Vec::new(),
                updated_at_ms: now_ms,
            },
        )
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;

    match commit {
        CommitOutcome::Duplicate { result_seq } => Ok(ExternalSyncOutcome {
            task_id: task_id.to_owned(),
            external_id: ext_id,
            harness,
            released: true,
            resume_command,
            delta_items: 0,
            event_seq: result_seq,
            envelope: None,
        }),
        CommitOutcome::Applied { envelope } => {
            let env = *envelope;
            let seq = env.event_seq;
            Ok(ExternalSyncOutcome {
                task_id: task_id.to_owned(),
                external_id: ext_id,
                harness,
                released: true,
                resume_command,
                delta_items: 0,
                event_seq: seq,
                envelope: Some(env),
            })
        }
    }
}

/// Context payload for [`sync_external_session_delta`].
pub struct SyncExternalSessionDeltaCtx<'a> {
    pub host_id: &'a str,
    pub cmd_id: Uuid,
    pub client_pubkey: &'a str,
    pub task_id: &'a str,
    pub now_ms: i64,
}

/// Incrementally catches up dialogue entries appended in the external terminal since `synced_cursor_bytes` (`S-22`).
pub async fn sync_external_session_delta<S: HostStore>(
    store: &S,
    scanner: &ExternalSessionScanner,
    redactor: &SecretRedactor,
    ctx: SyncExternalSessionDeltaCtx<'_>,
) -> Result<ExternalSyncOutcome, AppError> {
    let SyncExternalSessionDeltaCtx {
        host_id,
        cmd_id,
        client_pubkey,
        task_id,
        now_ms,
    } = ctx;
    let Some(task) = store
        .get_task(task_id)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?
    else {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            Some(host_id.to_owned()),
            None,
        )
        .with_summary("目标任务不存在，无法同步外部增量"));
    };

    let active_sess = store
        .get_active_session(task_id, RoleSlot::Implementer)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    let mut meta = active_sess
        .as_ref()
        .and_then(|s| parse_external_takeover_meta_from_lineage(&s.lineage_bridge_json))
        .ok_or_else(|| {
            AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(host_id.to_owned()),
                Some(task.default_triple.harness),
            )
            .with_summary("当前任务未关联外部终端会话，无法执行差量追平")
        })?;

    // Resolve log_path from persisted metadata (rejecting symlinks) or re-discover from configured CLI roots
    let log_path: PathBuf = if let Some(ref p) = meta.log_path
        && std::fs::symlink_metadata(p).is_ok_and(|m| !m.file_type().is_symlink() && m.is_file())
    {
        PathBuf::from(p)
    } else {
        let (managed_native_ids, taken_over_map) = collect_external_session_index(store).await?;
        let found = scanner
            .find_session(meta.harness, &meta.external_id, &managed_native_ids, &taken_over_map)
            .ok_or_else(|| {
                AppError::from_code(
                    ErrorCode::InvalidProjectConfig,
                    Some(host_id.to_owned()),
                    Some(meta.harness),
                )
                .with_summary("未找到对应的外部终端日志文件，请确认文件未被清理")
            })?;
        meta.log_path = Some(found.log_path.to_string_lossy().into_owned());
        found.log_path
    };

    let delta = scanner
        .read_delta_since_cursor(meta.harness, &meta.external_id, &log_path, meta.synced_cursor_bytes)
        .map_err(|e| {
            AppError::from_code(
                ErrorCode::InternalError,
                Some(host_id.to_owned()),
                Some(meta.harness),
            )
            .with_summary(format!("按游标差量读取外部会话日志失败：{e}"))
        })?;

    meta.synced_cursor_bytes = delta.new_cursor_bytes;
    if meta.resume_command.trim().is_empty() {
        meta.resume_command = redactor
            .redact_cow(&build_official_resume_command(meta.harness, &meta.external_id))
            .into_owned();
    }
    let ext_id = meta.external_id.clone();
    let harness = meta.harness;
    let released = meta.released;
    let resume_command = meta.resume_command.clone();
    let delta_items = u32::try_from(delta.entries.len()).unwrap_or(u32::MAX);

    let commit = store
        .commit_external_session_sync_idempotent(
            cmd_id,
            client_pubkey,
            ExternalSessionSyncCommit {
                task_id: task_id.to_owned(),
                meta,
                locked_by_external: delta.locked_by_external,
                appended_entries: delta.entries,
                updated_at_ms: now_ms,
            },
        )
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;

    match commit {
        CommitOutcome::Duplicate { result_seq } => Ok(ExternalSyncOutcome {
            task_id: task_id.to_owned(),
            external_id: ext_id,
            harness,
            released,
            resume_command,
            delta_items: 0,
            event_seq: result_seq,
            envelope: None,
        }),
        CommitOutcome::Applied { envelope } => {
            let env = *envelope;
            let seq = env.event_seq;
            Ok(ExternalSyncOutcome {
                task_id: task_id.to_owned(),
                external_id: ext_id,
                harness,
                released,
                resume_command,
                delta_items,
                event_seq: seq,
                envelope: Some(env),
            })
        }
    }
}

async fn find_existing_takeover_task<S: HostStore>(
    store: &S,
    harness: HarnessKind,
    external_id: &str,
) -> Option<(TaskDetail, StoredExternalTakeoverMeta)> {
    let tasks = store.list_tasks(None).await.ok()?;
    for task in tasks {
        if matches!(task.status, TaskStatus::Completed | TaskStatus::Cancelled) {
            continue;
        }
        if let Ok(Some(sess)) = store
            .get_active_session(&task.task_id, RoleSlot::Implementer)
            .await
            && let Some(meta) = parse_external_takeover_meta_from_lineage(&sess.lineage_bridge_json)
            && meta.harness == harness
            && meta.external_id == external_id
        {
            return Some((task, meta));
        }
    }
    None
}
