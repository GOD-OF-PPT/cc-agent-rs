//! Isolated Git Worktree Provisioning, Teardown & `.agents/task/` Layout (`S-09` / `UC-04` / `B-05`).
//!
//! 100% pure-Rust async orchestration invoking the host `git` binary with `GIT_TERMINAL_PROMPT=0`
//! (zero C `libgit2` / `cmake` dependency per `CS-10`).

use cc_protocol::{AppError, ErrorCode};
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

const GIT_WORKTREE_TIMEOUT: Duration = Duration::from_secs(30);
const AGENTS_EXCLUDE_ENTRY: &str = "/.agents/";

/// Derives a safe, valid Git branch name `cc/<slug>-<short_id>` from a pre-redacted task title & ID.
pub fn derive_task_branch_name(title: &str, task_id: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in title.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !slug.is_empty() && !prev_dash {
            slug.push('-');
            prev_dash = true;
        }
        if slug.len() >= 28 {
            break;
        }
    }
    let clean_slug = slug.trim_matches('-');
    let slug_part = if clean_slug.is_empty() {
        "task"
    } else {
        clean_slug
    };

    let short_id: String = task_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .rev()
        .take(6)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let suffix = if short_id.is_empty() {
        "000001".to_owned()
    } else {
        short_id.to_ascii_lowercase()
    };

    format!("cc/{slug_part}-{suffix}")
}

/// Normalizes lexical `.` / `..` components and canonicalizes the deepest existing ancestor so
/// symlink / macOS `/var` vs `/private/var` / `..` tricks cannot bypass `B-05` containment checks.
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

async fn run_git_rev_parse(git_bin: &Path, dir: &Path, flag: &str) -> Result<PathBuf, std::io::Error> {
    let output = tokio::time::timeout(
        GIT_WORKTREE_TIMEOUT,
        Command::new(git_bin)
            .args(["-C"])
            .arg(dir)
            .args(["rev-parse", flag])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .env("GIT_TERMINAL_PROMPT", "0")
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "git rev-parse timed out"))??;

    if !output.status.success() {
        return Err(std::io::Error::other(format!(
            "git rev-parse {flag} failed for workspace"
        )));
    }

    let raw = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let parsed = PathBuf::from(&raw);
    let joined = if parsed.is_absolute() {
        parsed
    } else {
        dir.join(parsed)
    };
    Ok(resolve_canonical_with_ancestor(&joined))
}

/// Checks whether `repo_path` is already a linked Git worktree (not a primary repository checkout),
/// blocking grandchild sub-worktree nesting (`B-05` / `FD-5`).
async fn is_linked_git_worktree(git_bin: &Path, repo_path: &Path) -> Result<bool, std::io::Error> {
    if let Ok(meta) = tokio::fs::metadata(repo_path.join(".git")).await
        && meta.is_file()
    {
        return Ok(true);
    }
    let git_dir = run_git_rev_parse(git_bin, repo_path, "--git-dir").await?;
    let common_dir = run_git_rev_parse(git_bin, repo_path, "--git-common-dir").await?;
    Ok(git_dir != common_dir)
}

/// Creates `<workspace_dir>/.agents/task/assets` and idempotently hides `/.agents/` in
/// `<git-common-dir>/info/exclude` so `git status --porcelain` stays 100% clean in both
/// `main_dir` and linked Git worktrees (`S-09` §一 #1).
pub async fn ensure_agents_task_layout(
    git_bin: &Path,
    workspace_dir: &Path,
) -> Result<(), std::io::Error> {
    tokio::fs::create_dir_all(workspace_dir.join(".agents").join("task").join("assets")).await?;

    let resolved_common = run_git_rev_parse(git_bin, workspace_dir, "--git-common-dir").await?;
    let info_dir = resolved_common.join("info");
    tokio::fs::create_dir_all(&info_dir).await?;
    let exclude_file = info_dir.join("exclude");

    let existing = match tokio::fs::read_to_string(&exclude_file).await {
        Ok(content) => content,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(err),
    };

    let already_hidden = existing.lines().any(|line| {
        let trimmed = line.trim();
        trimmed == AGENTS_EXCLUDE_ENTRY || trimmed == ".agents/" || trimmed == ".agents"
    });
    if !already_hidden {
        let mut updated = existing;
        if !updated.is_empty() && !updated.ends_with('\n') {
            updated.push('\n');
        }
        updated.push_str(AGENTS_EXCLUDE_ENTRY);
        updated.push('\n');
        tokio::fs::write(&exclude_file, updated).await?;
    }

    Ok(())
}

/// Provisions a single isolated Git worktree for a task (`B-05`: max 1 worktree per task,
/// never nested inside another worktree or repository) and initializes `.agents/task/` hidden from `git status`.
pub async fn create_isolated_worktree(
    git_bin: &Path,
    repo_path: &Path,
    worktree_path: &Path,
    branch_name: &str,
    base_branch: &str,
    host_id: Option<&str>,
) -> Result<(), AppError> {
    let mk_err = || {
        AppError::from_code(
            ErrorCode::GitWorktreeCreateFailed,
            host_id.map(str::to_owned),
            None,
        )
    };

    // Guard 1 (`B-05`): Reject creating grandchild sub-worktree from an existing linked worktree
    match is_linked_git_worktree(git_bin, repo_path).await {
        Ok(true) | Err(_) => return Err(mk_err()),
        Ok(false) => {}
    }

    // Guard 2 (`B-05`): Canonical bidirectional containment guard against symlinks / `..` nesting
    let canon_repo = resolve_canonical_with_ancestor(repo_path);
    let canon_wt = resolve_canonical_with_ancestor(worktree_path);
    if canon_wt.starts_with(&canon_repo) || canon_repo.starts_with(&canon_wt) {
        return Err(mk_err());
    }

    if let Some(parent) = worktree_path.parent()
        && tokio::fs::create_dir_all(parent).await.is_err()
    {
        return Err(mk_err());
    }

    // Verify base_branch resolves to a valid commit before calling worktree add
    let verify_target = format!("{base_branch}^{{commit}}");
    let verified = tokio::time::timeout(
        GIT_WORKTREE_TIMEOUT,
        Command::new(git_bin)
            .arg("-C")
            .arg(repo_path)
            .args(["rev-parse", "--verify", "--quiet", &verify_target])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .env("GIT_TERMINAL_PROMPT", "0")
            .kill_on_drop(true)
            .status(),
    )
    .await;

    if !matches!(verified, Ok(Ok(status)) if status.success()) {
        return Err(mk_err());
    }

    let add_res = tokio::time::timeout(
        GIT_WORKTREE_TIMEOUT,
        Command::new(git_bin)
            .arg("-C")
            .arg(repo_path)
            .args(["worktree", "add", "-b", branch_name, "--"])
            .arg(worktree_path)
            .arg(base_branch)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("LC_ALL", "C")
            .kill_on_drop(true)
            .output(),
    )
    .await;

    let succeeded = matches!(add_res, Ok(Ok(ref out)) if out.status.success());
    if !succeeded {
        let _ = remove_isolated_worktree(git_bin, repo_path, worktree_path, Some(branch_name)).await;
        return Err(mk_err());
    }

    if ensure_agents_task_layout(git_bin, worktree_path)
        .await
        .is_err()
    {
        let _ = remove_isolated_worktree(git_bin, repo_path, worktree_path, Some(branch_name)).await;
        return Err(mk_err());
    }

    Ok(())
}

/// Removes an isolated Git worktree cleanly via `git worktree remove --force`, directory fallback,
/// `git worktree prune`, and optional branch deletion (`git branch -D`) so rollback leaves 0 residue.
pub async fn remove_isolated_worktree(
    git_bin: &Path,
    repo_path: &Path,
    worktree_path: &Path,
    branch_name: Option<&str>,
) -> Result<(), std::io::Error> {
    let _ = tokio::time::timeout(
        GIT_WORKTREE_TIMEOUT,
        Command::new(git_bin)
            .arg("-C")
            .arg(repo_path)
            .args(["worktree", "remove", "--force", "--"])
            .arg(worktree_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .env("GIT_TERMINAL_PROMPT", "0")
            .kill_on_drop(true)
            .status(),
    )
    .await;

    let dir_res = match tokio::fs::metadata(worktree_path).await {
        Ok(_) => tokio::fs::remove_dir_all(worktree_path).await,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    };

    // Prune stale `.git/worktrees/*` admin entries if fallback directory deletion occurred
    let _ = tokio::time::timeout(
        GIT_WORKTREE_TIMEOUT,
        Command::new(git_bin)
            .arg("-C")
            .arg(repo_path)
            .args(["worktree", "prune"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .env("GIT_TERMINAL_PROMPT", "0")
            .kill_on_drop(true)
            .status(),
    )
    .await;

    if let Some(branch) = branch_name {
        let _ = tokio::time::timeout(
            GIT_WORKTREE_TIMEOUT,
            Command::new(git_bin)
                .arg("-C")
                .arg(repo_path)
                .args(["branch", "-D", "--", branch])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .env("GIT_TERMINAL_PROMPT", "0")
                .kill_on_drop(true)
                .status(),
        )
        .await;
    }

    dir_res
}
