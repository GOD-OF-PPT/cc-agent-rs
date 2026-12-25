//! Dirty-Protected Worktree, Large Asset & Private Checkpoint Garbage Collection (`S-30` / `FD-4` §4.1 / `B-07`).
//!
//! 100% pure-Rust async orchestration invoking the host `git` binary with `GIT_TERMINAL_PROMPT=0`
//! (zero C `libgit2` / `cmake` dependency, zero `unsafe`, fail-safe dirty protection).

use crate::checkpoint::purge_task_checkpoint_namespace;
use crate::worktree::remove_isolated_worktree;
use cc_crypto::SecretRedactor;
use cc_db::{HostStore, RecordWorktreeGcOutcome};
use cc_protocol::{
    AppError, ErrorCode, EventEnvelope, ProjectSummary, TaskDetail, WorkMode, WorktreeGcCandidate,
    is_archivable_terminal_status,
};
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;
use uuid::Uuid;

const GIT_GC_TIMEOUT: Duration = Duration::from_secs(20);

/// Result of running a live dirty-state inspection on a candidate Git worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeDirtyInspection {
    pub dirty_protected: bool,
    pub dirty_reason: Option<String>,
}

/// Structured outcome of [`execute_worktree_gc_on_host`].
#[derive(Debug, Clone)]
pub enum WorktreeGcExecutionOutcome {
    Executed {
        cleaned_task_ids: Vec<String>,
        skipped_dirty_task_ids: Vec<String>,
        freed_bytes: u64,
        envelope: Box<EventEnvelope>,
    },
    DuplicateIgnored {
        result_seq: u64,
    },
}

fn expand_tilde_path(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\"))
        && let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(raw)
}

/// Normalizes `.` / `..` components and canonicalizes the deepest existing ancestor so symlinks
/// and macOS `/var` vs `/private/var` aliases never defeat `B-05` containment checks.
fn resolve_canonical_with_ancestor(path: &Path) -> PathBuf {
    let mut lexical = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                lexical.pop();
            }
            other => lexical.push(other.as_os_str()),
        }
    }

    if let Ok(canon) = std::fs::canonicalize(&lexical) {
        return canon;
    }

    let mut tail = Vec::new();
    let mut cursor = lexical.as_path();
    while let Some(parent) = cursor.parent() {
        if let Some(name) = cursor.file_name() {
            tail.push(name.to_os_string());
        }
        if let Ok(canon_parent) = std::fs::canonicalize(parent) {
            let mut resolved = canon_parent;
            for seg in tail.into_iter().rev() {
                resolved.push(seg);
            }
            return resolved;
        }
        cursor = parent;
    }

    lexical
}

/// Returns `true` iff `worktree_path` is strictly disjoint from `repo_path` (`B-05`):
/// neither identical to, nested inside, nor an ancestor of the primary repository checkout.
pub fn is_safe_worktree_gc_path(repo_path: &Path, worktree_path: &Path) -> bool {
    let canon_repo = resolve_canonical_with_ancestor(repo_path);
    let canon_wt = resolve_canonical_with_ancestor(worktree_path);
    !canon_wt.starts_with(&canon_repo) && !canon_repo.starts_with(&canon_wt)
}

/// Computes `(total_bytes, asset_bytes)` iteratively without following symlinks so symlink loops
/// or links pointing outside the worktree can never inflate counts or escape containment.
pub async fn compute_worktree_disk_usage(worktree_path: &Path) -> (u64, u64) {
    let root = worktree_path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let total = walk_dir_bytes_no_follow(&root);
        let assets_dir = root.join(".agents").join("task").join("assets");
        let assets = walk_dir_bytes_no_follow(&assets_dir);
        (total, assets)
    })
    .await
    .unwrap_or((0, 0))
}

fn walk_dir_bytes_no_follow(root: &Path) -> u64 {
    let Ok(root_meta) = std::fs::symlink_metadata(root) else {
        return 0;
    };
    if root_meta.file_type().is_symlink() {
        return 0;
    }
    if root_meta.is_file() {
        return root_meta.len();
    }
    if !root_meta.is_dir() {
        return 0;
    }

    let mut total: u64 = 0;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

fn is_internal_agents_status_line(line: &str) -> bool {
    let Some(rest) = line.get(3..) else {
        return false;
    };
    let path_part = rest.trim().trim_matches('"').replace('\\', "/");
    path_part == ".agents" || path_part.starts_with(".agents/")
}

async fn run_git_capture(
    git_bin: &Path,
    dir: &Path,
    args: &[&str],
) -> Result<std::process::Output, std::io::Error> {
    tokio::time::timeout(
        GIT_GC_TIMEOUT,
        Command::new(git_bin)
            .arg("-C")
            .arg(dir)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("LC_ALL", "C")
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "git command timed out"))?
}

async fn git_ref_exists(git_bin: &Path, dir: &Path, rev: &str) -> bool {
    matches!(
        run_git_capture(git_bin, dir, &["rev-parse", "--verify", "--quiet", rev]).await,
        Ok(out) if out.status.success()
    )
}

async fn git_rev_list_ahead_count(
    git_bin: &Path,
    dir: &Path,
    base_rev: &str,
) -> Result<u64, std::io::Error> {
    let range = format!("{base_rev}..HEAD");
    let out = run_git_capture(git_bin, dir, &["rev-list", "--count", &range]).await?;
    if !out.status.success() {
        return Err(std::io::Error::other("git rev-list --count failed"));
    }
    let raw = String::from_utf8_lossy(&out.stdout);
    raw.trim()
        .parse::<u64>()
        .map_err(|e| std::io::Error::other(format!("invalid rev-list count: {e}")))
}

/// Fail-safe live dirty inspection for a Git worktree (`S-30` §一 #3 & §四 4.2 TOCTOU):
/// 1. Checks `git status --porcelain --untracked-files=normal` (ignoring `.agents/`);
/// 2. Checks unpushed commits against `@{upstream}` / `refs/remotes/origin/<branch>`, or unmerged
///    local commits against `<base_branch>` when no remote tracking ref exists;
/// 3. Any unexpected Git failure defaults to `dirty_protected = true` so code is NEVER lost.
pub async fn inspect_worktree_dirty_state(
    git_bin: &Path,
    worktree_path: &Path,
    branch_name: Option<&str>,
    base_branch: Option<&str>,
    default_branch: Option<&str>,
) -> WorktreeDirtyInspection {
    // 1. Working tree modifications / untracked files
    let status_out = match run_git_capture(
        git_bin,
        worktree_path,
        &["status", "--porcelain", "--untracked-files=normal"],
    )
    .await
    {
        Ok(out) if out.status.success() => out,
        _ => {
            return WorktreeDirtyInspection {
                dirty_protected: true,
                dirty_reason: Some("Git 状态检查失败，已默认保护以防改动丢失".to_owned()),
            };
        }
    };

    let dirty_file_count = String::from_utf8_lossy(&status_out.stdout)
        .lines()
        .filter(|line| !line.trim().is_empty() && !is_internal_agents_status_line(line))
        .count();
    if dirty_file_count > 0 {
        return WorktreeDirtyInspection {
            dirty_protected: true,
            dirty_reason: Some(format!(
                "含 {dirty_file_count} 项未提交的本地代码改动或未追踪文件"
            )),
        };
    }

    // 2. Unpushed commits against configured upstream or `origin/<branch>`
    if git_ref_exists(git_bin, worktree_path, "@{upstream}").await {
        return match git_rev_list_ahead_count(git_bin, worktree_path, "@{upstream}").await {
            Ok(0) => WorktreeDirtyInspection {
                dirty_protected: false,
                dirty_reason: None,
            },
            Ok(ahead) => WorktreeDirtyInspection {
                dirty_protected: true,
                dirty_reason: Some(format!("含 {ahead} 个未推送至远程跟踪分支的提交")),
            },
            Err(_) => WorktreeDirtyInspection {
                dirty_protected: true,
                dirty_reason: Some("无法验证远程推送进度，已默认保护".to_owned()),
            },
        };
    }

    if let Some(branch) = branch_name.map(str::trim).filter(|s| !s.is_empty()) {
        let remote_branch = format!("refs/remotes/origin/{branch}");
        if git_ref_exists(git_bin, worktree_path, &remote_branch).await {
            return match git_rev_list_ahead_count(git_bin, worktree_path, &remote_branch).await {
                Ok(0) => WorktreeDirtyInspection {
                    dirty_protected: false,
                    dirty_reason: None,
                },
                Ok(ahead) => WorktreeDirtyInspection {
                    dirty_protected: true,
                    dirty_reason: Some(format!("含 {ahead} 个未推送至 origin/{branch} 的提交")),
                },
                Err(_) => WorktreeDirtyInspection {
                    dirty_protected: true,
                    dirty_reason: Some("无法验证 origin 分支推送状态，已默认保护".to_owned()),
                },
            };
        }
    }

    // 3. No remote tracking branch for this task branch -> verify commits are merged into base branch
    let mut candidate_bases: Vec<String> = Vec::new();
    for raw in [base_branch, default_branch, Some("main"), Some("master")]
        .into_iter()
        .flatten()
    {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let origin_ref = format!("refs/remotes/origin/{trimmed}");
            if !candidate_bases.contains(&origin_ref) {
                candidate_bases.push(origin_ref);
            }
            let local_ref = format!("refs/heads/{trimmed}");
            if !candidate_bases.contains(&local_ref) {
                candidate_bases.push(local_ref);
            }
        }
    }

    let mut resolved_base: Option<String> = None;
    for candidate in &candidate_bases {
        if git_ref_exists(git_bin, worktree_path, candidate).await {
            resolved_base = Some(candidate.clone());
            break;
        }
    }

    let Some(base_ref) = resolved_base else {
        return WorktreeDirtyInspection {
            dirty_protected: true,
            dirty_reason: Some("无法定位基线分支以验证合并状态，已默认保护".to_owned()),
        };
    };

    match git_rev_list_ahead_count(git_bin, worktree_path, &base_ref).await {
        Ok(0) => WorktreeDirtyInspection {
            dirty_protected: false,
            dirty_reason: None,
        },
        Ok(ahead) => WorktreeDirtyInspection {
            dirty_protected: true,
            dirty_reason: Some(format!("含 {ahead} 个未合并/未推送的本地提交")),
        },
        Err(_) => WorktreeDirtyInspection {
            dirty_protected: true,
            dirty_reason: Some("无法验证分支合并状态，已默认保护".to_owned()),
        },
    }
}

/// Scans all concluded (`Completed | Failed | Cancelled`) `Worktree` tasks on this Host and
/// returns deterministic, secret-scrubbed [`WorktreeGcCandidate`] rows sorted safe-first by size.
pub async fn preview_worktree_gc_candidates<S: HostStore>(
    git_bin: &Path,
    store: &S,
    redactor: &SecretRedactor,
    host_id: &str,
) -> Result<Vec<WorktreeGcCandidate>, AppError> {
    let tasks = store
        .list_tasks(None)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    let projects = store
        .list_projects()
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    let project_map: HashMap<String, ProjectSummary> = projects
        .into_iter()
        .map(|p| (p.project_id.clone(), p))
        .collect();

    let mut candidates = Vec::new();
    for task in tasks {
        if task.work_mode != WorkMode::Worktree || !is_archivable_terminal_status(task.status) {
            continue;
        }
        let Some(raw_wt) = task.worktree_path.as_deref().map(str::trim).filter(|s| !s.is_empty())
        else {
            continue;
        };
        let Some(project) = project_map.get(&task.project_id) else {
            continue;
        };
        let repo_path = expand_tilde_path(project.repo_path.trim());
        let wt_path = expand_tilde_path(raw_wt);

        // `B-05`: never offer the primary repository checkout or its parent/child for GC.
        if !is_safe_worktree_gc_path(&repo_path, &wt_path) {
            continue;
        }
        let Ok(meta) = tokio::fs::symlink_metadata(&wt_path).await else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }

        let (approx_bytes, asset_bytes) = compute_worktree_disk_usage(&wt_path).await;
        let inspection = inspect_worktree_dirty_state(
            git_bin,
            &wt_path,
            task.branch_name.as_deref(),
            task.base_branch.as_deref(),
            Some(project.default_branch.as_str()),
        )
        .await;

        let branch_name = redactor
            .redact_cow(task.branch_name.as_deref().unwrap_or("detached"))
            .into_owned();
        let worktree_path = redactor.redact_cow(raw_wt).into_owned();
        let task_title = Some(redactor.redact_cow(&task.title).into_owned());
        let dirty_reason = inspection
            .dirty_reason
            .map(|r| redactor.redact_cow(&r).into_owned());

        candidates.push(WorktreeGcCandidate {
            task_id: task.task_id,
            branch_name,
            worktree_path,
            dirty_protected: inspection.dirty_protected,
            approx_bytes,
            task_title,
            dirty_reason,
            archived: task.archived_at_ms.is_some(),
            asset_bytes,
        });
    }

    // Deterministic order: safe candidates first (largest reclaimable first), then dirty-protected.
    candidates.sort_by(|a, b| {
        a.dirty_protected
            .cmp(&b.dirty_protected)
            .then_with(|| b.approx_bytes.cmp(&a.approx_bytes))
            .then_with(|| a.task_id.cmp(&b.task_id))
    });

    Ok(candidates)
}

/// Executes dirty-protected Worktree, `.agents/task/assets/` and private checkpoint ref GC on Host.
///
/// Must be called under the pump's exclusive `worktree_gc_lock` so concurrent requests serialize
/// deterministically and TOCTOU live dirty re-checks run immediately prior to every directory delete.
#[allow(clippy::too_many_arguments)]
pub async fn execute_worktree_gc_on_host<S: HostStore>(
    git_bin: &Path,
    store: &S,
    redactor: &SecretRedactor,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    task_ids: Vec<String>,
    force_dirty: bool,
    now_ms: i64,
) -> Result<WorktreeGcExecutionOutcome, AppError> {
    if let Some(result_seq) = store
        .find_dedup_seq(cmd_id)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?
    {
        return Ok(WorktreeGcExecutionOutcome::DuplicateIgnored { result_seq });
    }

    let mut unique_ids = Vec::new();
    let mut seen = HashSet::new();
    for raw_id in task_ids {
        let trimmed = raw_id.trim();
        if !trimmed.is_empty() && seen.insert(trimmed.to_owned()) {
            unique_ids.push(trimmed.to_owned());
        }
    }
    if unique_ids.is_empty() {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            Some(host_id.to_owned()),
            None,
        )
        .with_summary("请至少选择一个待回收的历史 Worktree 任务"));
    }

    let projects = store
        .list_projects()
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    let project_map: HashMap<String, ProjectSummary> = projects
        .into_iter()
        .map(|p| (p.project_id.clone(), p))
        .collect();

    // Pre-validate every requested task BEFORE deleting any files (`S-30` Non-Goals).
    let mut validated: Vec<(TaskDetail, ProjectSummary)> = Vec::with_capacity(unique_ids.len());
    for tid in &unique_ids {
        let Some(task) = store
            .get_task(tid)
            .await
            .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?
        else {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(host_id.to_owned()),
                None,
            )
            .with_summary("目标任务不存在或已被移除，请重新扫描 Worktree 清单"));
        };
        if !is_archivable_terminal_status(task.status) {
            return Err(AppError::from_code(
                ErrorCode::TaskNotTerminalForArchive,
                Some(host_id.to_owned()),
                None,
            ));
        }
        if task.work_mode != WorkMode::Worktree {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(host_id.to_owned()),
                None,
            )
            .with_summary("主目录模式任务不参与 Worktree 空间回收"));
        }
        let Some(project) = project_map.get(&task.project_id).cloned() else {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(host_id.to_owned()),
                None,
            )
            .with_summary("任务所属项目记录缺失，已中止 Worktree 回收"));
        };
        if let Some(raw_wt) = task.worktree_path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let repo_path = expand_tilde_path(project.repo_path.trim());
            let wt_path = expand_tilde_path(raw_wt);
            if !is_safe_worktree_gc_path(&repo_path, &wt_path) {
                return Err(AppError::from_code(
                    ErrorCode::InvalidProjectConfig,
                    Some(host_id.to_owned()),
                    None,
                )
                .with_summary("检测到异常 Worktree 路径与主仓库重叠，已拒绝清理"));
            }
        }
        validated.push((task, project));
    }

    let mut cleaned_task_ids = Vec::new();
    let mut skipped_dirty_task_ids = Vec::new();
    let mut freed_bytes: u64 = 0;

    for (task, project) in validated {
        let repo_path = expand_tilde_path(project.repo_path.trim());
        let Some(raw_wt) = task
            .worktree_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            // Already cleaned concurrently: converge smoothly and ensure private checkpoint refs are gone.
            purge_task_checkpoint_namespace(git_bin, &repo_path, &task.task_id).await;
            cleaned_task_ids.push(task.task_id);
            continue;
        };

        let wt_path = expand_tilde_path(raw_wt);
        match tokio::fs::symlink_metadata(&wt_path).await {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                purge_task_checkpoint_namespace(git_bin, &repo_path, &task.task_id).await;
                cleaned_task_ids.push(task.task_id);
                continue;
            }
            Err(_) => {
                return Err(AppError::from_code(
                    ErrorCode::InternalError,
                    Some(host_id.to_owned()),
                    None,
                )
                .with_summary("读取目标 Worktree 目录状态失败，请检查文件权限或锁占用"));
            }
            Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
                return Err(AppError::from_code(
                    ErrorCode::InvalidProjectConfig,
                    Some(host_id.to_owned()),
                    None,
                )
                .with_summary("目标 Worktree 路径不是有效隔离目录，已拒绝清理"));
            }
            Ok(_) => {}
        }

        // Mandatory TOCTOU second live dirty check immediately prior to deletion (`S-30` §四 4.2).
        let inspection = inspect_worktree_dirty_state(
            git_bin,
            &wt_path,
            task.branch_name.as_deref(),
            task.base_branch.as_deref(),
            Some(project.default_branch.as_str()),
        )
        .await;

        if inspection.dirty_protected && !force_dirty {
            skipped_dirty_task_ids.push(task.task_id);
            continue;
        }

        let (approx_bytes, _) = compute_worktree_disk_usage(&wt_path).await;

        // Prune private checkpoint ref namespace `refs/cc-agent/checkpoints/<task_id>/*` (`FD-4` §4.1).
        purge_task_checkpoint_namespace(git_bin, &wt_path, &task.task_id).await;
        purge_task_checkpoint_namespace(git_bin, &repo_path, &task.task_id).await;

        if let Err(err) =
            remove_isolated_worktree(git_bin, &repo_path, &wt_path, task.branch_name.as_deref())
                .await
        {
            let msg = redactor.redact_cow(&err.to_string()).into_owned();
            return Err(AppError::from_code(
                ErrorCode::InternalError,
                Some(host_id.to_owned()),
                None,
            )
            .with_summary(format!("清理 Worktree 目录失败，请检查文件锁占用：{msg}")));
        }

        freed_bytes = freed_bytes.saturating_add(approx_bytes);
        cleaned_task_ids.push(task.task_id);
    }

    if cleaned_task_ids.is_empty() && !skipped_dirty_task_ids.is_empty() {
        return Err(AppError::from_code(
            ErrorCode::WorktreeDirtyProtected,
            Some(host_id.to_owned()),
            None,
        ));
    }

    match store
        .record_worktree_gc_executed_idempotent(
            cmd_id,
            client_pubkey,
            cleaned_task_ids.clone(),
            skipped_dirty_task_ids.clone(),
            freed_bytes,
            now_ms,
        )
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?
    {
        RecordWorktreeGcOutcome::Applied { envelope } => Ok(WorktreeGcExecutionOutcome::Executed {
            cleaned_task_ids,
            skipped_dirty_task_ids,
            freed_bytes,
            envelope,
        }),
        RecordWorktreeGcOutcome::Duplicate { result_seq } => {
            Ok(WorktreeGcExecutionOutcome::DuplicateIgnored { result_seq })
        }
    }
}
