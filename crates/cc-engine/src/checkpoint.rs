//! Zero-History-Pollution Private Git Tree Turn Checkpoints & External Drift Guard (`S-16` / `FD-4` / `B-05`).
//!
//! - Uses a per-snapshot temporary `GIT_INDEX_FILE` inside the resolved `--git-dir` (supporting both
//!   primary checkouts and linked Git worktrees where `.git` is a pointer file) + `git write-tree` +
//!   private namespace `refs/cc-agent/checkpoints/<task_id>/turn-<seq>-{pre,post}`.
//! - NEVER creates temporary commits on user branches and NEVER touches `git stash` or the user's real index.
//! - Respects `.gitignore`, excludes `/.agents/`, skips untracked files `> 10 MiB` (`oversized_untracked`),
//!   retains a sliding window of the latest `10` turns, and guards external IDE edits via `BLAKE3`.

use crate::workspace_inspector::validate_safe_worktree_rel_path;
use cc_crypto::SecretRedactor;
use cc_protocol::{AppError, DriftConflictDetail, ErrorCode, RollbackStrategy};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::process::Command;

/// Maximum sliding-window checkpoints retained per task (`FD-4` §4.1).
pub const MAX_CHECKPOINT_WINDOW: usize = 10;

/// Untracked non-ignored files strictly larger than `10 MiB` are skipped from checkpoint trees (`FD-4` §4.1).
pub const MAX_CHECKPOINT_UNTRACKED_BYTES: u64 = 10 * 1024 * 1024;

/// Sentinel fingerprint value recorded in `post_files_blake3` when a turn deleted a file.
pub const DELETED_FILE_SENTINEL: &str = "__DELETED__";

const GIT_CKPT_TIMEOUT: Duration = Duration::from_secs(20);
static TEMP_INDEX_NONCE: AtomicU64 = AtomicU64::new(1);

/// Snapshot captured immediately before a turn executes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedPreTurnTree {
    pub pre_tree_oid: String,
    pub oversized_untracked: Vec<String>,
}

/// Snapshot captured after a turn settles, including affected-file `BLAKE3` fingerprints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedPostTurnTree {
    pub post_tree_oid: String,
    pub post_files_blake3: BTreeMap<String, String>,
    pub oversized_untracked: Vec<String>,
}

/// Summary returned after atomically restoring files to `target_turn_seq`'s pre-turn tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RollbackExecutionSummary {
    pub target_turn_seq: u32,
    pub strategy: RollbackStrategy,
    pub restored_files: u32,
    pub kept_external_files: u32,
    pub restored_prompt: String,
    pub restored_mentions: Vec<cc_protocol::ContextMention>,
    pub restored_asset_hashes: Vec<String>,
    pub removed_ref_turns: Vec<u32>,
}

struct TempIndexGuard {
    path: PathBuf,
}

impl TempIndexGuard {
    fn new(git_dir: &Path, safe_task_id: &str) -> Self {
        let nonce = TEMP_INDEX_NONCE.fetch_add(1, Ordering::Relaxed);
        let path = git_dir.join(format!("cc-agent-ckpt-{safe_task_id}-{nonce}.idx"));
        let _ = std::fs::remove_file(&path);
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempIndexGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Sanitizes a `task_id` into a safe Git ref path component (`[a-zA-Z0-9._-]`).
pub fn sanitize_checkpoint_task_id(task_id: &str) -> String {
    let cleaned: String = task_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "task".to_owned()
    } else {
        cleaned
    }
}

/// Returns the private Git ref name for a turn's `pre` or `post` tree snapshot (`FD-4` §4.1).
pub fn checkpoint_ref_name(task_id: &str, turn_seq: u32, phase: &str) -> String {
    let safe = sanitize_checkpoint_task_id(task_id);
    format!("refs/cc-agent/checkpoints/{safe}/turn-{turn_seq}-{phase}")
}

fn git_cmd(git_bin: &Path, worktree: &Path) -> Command {
    let mut cmd = Command::new(git_bin);
    cmd.arg("-C")
        .arg(worktree)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .kill_on_drop(true);
    cmd
}

async fn run_git_output(mut cmd: Command) -> Result<std::process::Output, std::io::Error> {
    tokio::time::timeout(GIT_CKPT_TIMEOUT, cmd.output())
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "git command timed out"))?
}

/// Resolves the real `--git-dir` directory for `worktree` (works for both primary repos and linked worktrees).
pub async fn resolve_git_dir(git_bin: &Path, worktree: &Path) -> Option<PathBuf> {
    if !worktree.is_dir() {
        return None;
    }
    let mut cmd = git_cmd(git_bin, worktree);
    cmd.args(["rev-parse", "--git-dir"]);
    let out = run_git_output(cmd).await.ok()?;
    if !out.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if raw.is_empty() {
        return None;
    }
    let parsed = PathBuf::from(raw);
    if parsed.is_absolute() {
        Some(parsed)
    } else {
        Some(worktree.join(parsed))
    }
}

/// Parses NUL-delimited `git status --porcelain=v1 -z --untracked-files=all` output into
/// `(status_xy, rel_path)` pairs.
fn parse_status_z(stdout: &[u8]) -> Vec<(String, String)> {
    let mut results = Vec::new();
    let mut iter = stdout.split(|&b| b == 0).peekable();
    while let Some(entry) = iter.next() {
        if entry.len() < 4 {
            continue;
        }
        let xy = String::from_utf8_lossy(&entry[0..2]).into_owned();
        let path = String::from_utf8_lossy(&entry[3..]).into_owned();
        // Renamed / copied entries emit a second NUL-terminated original path that must be consumed.
        if xy.starts_with('R') || xy.starts_with('C') || xy.ends_with('R') || xy.ends_with('C') {
            let _ = iter.next();
        }
        results.push((xy, path));
    }
    results
}

fn is_internal_excluded_path(rel_path: &str) -> bool {
    let norm = rel_path.replace('\\', "/");
    norm == ".agents"
        || norm.starts_with(".agents/")
        || norm == ".git"
        || norm.starts_with(".git/")
}

async fn scan_oversized_untracked(
    git_bin: &Path,
    worktree: &Path,
) -> Result<(Vec<String>, Vec<(String, String)>), std::io::Error> {
    let mut cmd = git_cmd(git_bin, worktree);
    cmd.args(["status", "--porcelain=v1", "-z", "--untracked-files=all"]);
    let out = run_git_output(cmd).await?;
    if !out.status.success() {
        return Err(std::io::Error::other("git status failed"));
    }
    let entries = parse_status_z(&out.stdout);
    let mut oversized = BTreeSet::new();
    for (xy, rel_path) in &entries {
        if xy != "??" || is_internal_excluded_path(rel_path) {
            continue;
        }
        if validate_safe_worktree_rel_path(rel_path).is_err() {
            continue;
        }
        let full = worktree.join(rel_path);
        if let Ok(meta) = tokio::fs::symlink_metadata(&full).await
            && meta.is_file()
            && meta.len() > MAX_CHECKPOINT_UNTRACKED_BYTES
        {
            oversized.insert(rel_path.replace('\\', "/"));
        }
    }
    Ok((oversized.into_iter().collect(), entries))
}

async fn has_head_commit(git_bin: &Path, worktree: &Path) -> bool {
    let mut cmd = git_cmd(git_bin, worktree);
    cmd.args(["rev-parse", "--verify", "--quiet", "HEAD"]);
    matches!(run_git_output(cmd).await, Ok(out) if out.status.success())
}

async fn run_git_output_with_stdin(
    mut cmd: Command,
    stdin_bytes: &[u8],
) -> Result<std::process::Output, std::io::Error> {
    use tokio::io::AsyncWriteExt;
    cmd.stdin(Stdio::piped());
    let mut child = cmd.spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(stdin_bytes).await?;
        stdin.shutdown().await?;
    }
    tokio::time::timeout(GIT_CKPT_TIMEOUT, child.wait_with_output())
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "git command timed out"))?
}

async fn write_private_tree_snapshot(
    git_bin: &Path,
    worktree: &Path,
    git_dir: &Path,
    task_id: &str,
    turn_seq: u32,
    phase: &str,
) -> Result<(String, Vec<String>), std::io::Error> {
    let (oversized_untracked, entries) = scan_oversized_untracked(git_bin, worktree).await?;
    let oversized_set: BTreeSet<&str> = oversized_untracked.iter().map(String::as_str).collect();
    let safe_id = sanitize_checkpoint_task_id(task_id);
    let temp_idx = TempIndexGuard::new(git_dir, &safe_id);

    // Seed temporary index from HEAD when available (gracefully supports unborn branches too).
    if has_head_commit(git_bin, worktree).await {
        let mut read_tree = git_cmd(git_bin, worktree);
        read_tree
            .env("GIT_INDEX_FILE", temp_idx.path())
            .args(["read-tree", "HEAD"]);
        let out = run_git_output(read_tree).await?;
        if !out.status.success() {
            return Err(std::io::Error::other("git read-tree HEAD failed"));
        }
    }

    // 1. Update all tracked modifications & deletions into the temporary index (never hashes untracked files).
    let mut add_u = git_cmd(git_bin, worktree);
    add_u
        .env("GIT_INDEX_FILE", temp_idx.path())
        .args(["add", "-u"]);
    let add_u_out = run_git_output(add_u).await?;
    if !add_u_out.status.success() {
        return Err(std::io::Error::other(format!(
            "git add -u into temporary index failed: {}",
            String::from_utf8_lossy(&add_u_out.stderr).trim()
        )));
    }

    // 2. Stage non-ignored untracked files <= 10 MiB AND staged-new/renamed/copied files
    //    (excluding `.agents/`) via NUL-delimited pathspecs so `> 10 MiB` untracked files are
    //    NEVER hashed into `.git/objects` and ignored `.agents/` never fails `git add`.
    let mut paths_to_add_nul = Vec::new();
    for (xy, rel_path) in &entries {
        if is_internal_excluded_path(rel_path) {
            continue;
        }
        let mut chars = xy.chars();
        let x = chars.next().unwrap_or(' ');
        let y = chars.next().unwrap_or(' ');
        let is_untracked = xy == "??";
        let is_staged_addition = matches!(x, 'A' | 'R' | 'C') && y != 'D';
        if !is_untracked && !is_staged_addition {
            continue;
        }
        let norm = rel_path.replace('\\', "/");
        if is_untracked && oversized_set.contains(norm.as_str()) {
            continue;
        }
        if validate_safe_worktree_rel_path(&norm).is_err() {
            continue;
        }
        paths_to_add_nul.extend_from_slice(rel_path.as_bytes());
        paths_to_add_nul.push(0);
    }
    if !paths_to_add_nul.is_empty() {
        let mut add_new = git_cmd(git_bin, worktree);
        add_new
            .env("GIT_INDEX_FILE", temp_idx.path())
            .args(["add", "--pathspec-from-file=-", "--pathspec-file-nul"]);
        let add_new_out = run_git_output_with_stdin(add_new, &paths_to_add_nul).await?;
        if !add_new_out.status.success() {
            return Err(std::io::Error::other(format!(
                "git add untracked into temporary index failed: {}",
                String::from_utf8_lossy(&add_new_out.stderr).trim()
            )));
        }
    }

    // 3. Ensure `.agents` is never included in the temporary snapshot tree even if previously tracked.
    let mut rm_agents = git_cmd(git_bin, worktree);
    rm_agents
        .env("GIT_INDEX_FILE", temp_idx.path())
        .args(["rm", "-rf", "--cached", "--ignore-unmatch", "--quiet", "--", ".agents"]);
    let _ = run_git_output(rm_agents).await;

    let mut write_tree = git_cmd(git_bin, worktree);
    write_tree
        .env("GIT_INDEX_FILE", temp_idx.path())
        .arg("write-tree");
    let wt_out = run_git_output(write_tree).await?;
    if !wt_out.status.success() {
        return Err(std::io::Error::other(format!(
            "git write-tree failed: {}",
            String::from_utf8_lossy(&wt_out.stderr).trim()
        )));
    }
    let tree_oid = String::from_utf8_lossy(&wt_out.stdout).trim().to_owned();
    if tree_oid.is_empty() {
        return Err(std::io::Error::other("git write-tree returned empty OID"));
    }

    // Anchor the tree under private namespace `refs/cc-agent/checkpoints/<task_id>/turn-<seq>-<phase>`.
    let ref_name = checkpoint_ref_name(task_id, turn_seq, phase);
    let mut update_ref = git_cmd(git_bin, worktree);
    update_ref.args(["update-ref", &ref_name, &tree_oid]);
    let ref_out = run_git_output(update_ref).await?;
    if !ref_out.status.success() {
        return Err(std::io::Error::other(format!(
            "git update-ref {ref_name} failed: {}",
            String::from_utf8_lossy(&ref_out.stderr).trim()
        )));
    }

    Ok((tree_oid, oversized_untracked))
}

async fn diff_tree_paths(
    git_bin: &Path,
    worktree: &Path,
    tree_a: &str,
    tree_b: &str,
) -> Result<Vec<String>, std::io::Error> {
    if tree_a == tree_b {
        return Ok(Vec::new());
    }
    let mut cmd = git_cmd(git_bin, worktree);
    cmd.args(["diff-tree", "-r", "--name-only", "-z", tree_a, tree_b]);
    let out = run_git_output(cmd).await?;
    if !out.status.success() {
        return Err(std::io::Error::other("git diff-tree failed"));
    }
    let mut paths = Vec::new();
    for raw in out.stdout.split(|&b| b == 0) {
        if raw.is_empty() {
            continue;
        }
        let s = String::from_utf8_lossy(raw).replace('\\', "/");
        if !is_internal_excluded_path(&s) && validate_safe_worktree_rel_path(&s).is_ok() {
            paths.push(s);
        }
    }
    Ok(paths)
}

async fn hash_worktree_path(worktree: &Path, rel_path: &str) -> Result<String, std::io::Error> {
    let full = worktree.join(rel_path);
    match tokio::fs::symlink_metadata(&full).await {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(DELETED_FILE_SENTINEL.to_owned()),
        Err(e) => Err(e),
        Ok(meta) if meta.file_type().is_symlink() => {
            let target = tokio::fs::read_link(&full).await?;
            let bytes = target.to_string_lossy().into_owned();
            Ok(blake3::hash(bytes.as_bytes()).to_hex().to_string())
        }
        Ok(_) => {
            let bytes = tokio::fs::read(&full).await?;
            Ok(blake3::hash(&bytes).to_hex().to_string())
        }
    }
}

/// Captures a zero-pollution private Git tree snapshot immediately before a turn starts (`FD-4` §4.1).
pub async fn capture_pre_turn_tree(
    git_bin: &Path,
    worktree: &Path,
    task_id: &str,
    turn_seq: u32,
    host_id: Option<&str>,
) -> Result<CapturedPreTurnTree, AppError> {
    let Some(git_dir) = resolve_git_dir(git_bin, worktree).await else {
        return Err(AppError::from_code(
            ErrorCode::InternalError,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("当前目录不是有效的 Git 工作区，无法建立快照检查点"));
    };
    let (pre_tree_oid, oversized_untracked) =
        write_private_tree_snapshot(git_bin, worktree, &git_dir, task_id, turn_seq, "pre")
            .await
            .map_err(|_| {
                AppError::from_code(
                    ErrorCode::InternalError,
                    host_id.map(str::to_owned),
                    None,
                )
                .with_summary("创建轮次前工作区快照失败，未修改任何文件")
            })?;
    Ok(CapturedPreTurnTree {
        pre_tree_oid,
        oversized_untracked,
    })
}

/// Captures the post-turn private Git tree snapshot and computes `BLAKE3` fingerprints for all files
/// touched in `[pre_tree_oid -> post_tree_oid]` (`FD-4` §4.1–§4.2).
pub async fn capture_post_turn_tree(
    git_bin: &Path,
    worktree: &Path,
    task_id: &str,
    turn_seq: u32,
    pre_tree_oid: &str,
    host_id: Option<&str>,
) -> Result<CapturedPostTurnTree, AppError> {
    let Some(git_dir) = resolve_git_dir(git_bin, worktree).await else {
        return Err(AppError::from_code(
            ErrorCode::InternalError,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("当前目录不是有效的 Git 工作区，无法完成轮次后快照"));
    };
    let (post_tree_oid, oversized_untracked) =
        write_private_tree_snapshot(git_bin, worktree, &git_dir, task_id, turn_seq, "post")
            .await
            .map_err(|_| {
                AppError::from_code(
                    ErrorCode::InternalError,
                    host_id.map(str::to_owned),
                    None,
                )
                .with_summary("创建轮次后工作区快照失败")
            })?;

    let affected = diff_tree_paths(git_bin, worktree, pre_tree_oid, &post_tree_oid)
        .await
        .unwrap_or_default();
    let mut post_files_blake3 = BTreeMap::new();
    for rel_path in affected {
        if let Ok(hash) = hash_worktree_path(worktree, &rel_path).await {
            post_files_blake3.insert(rel_path, hash);
        }
    }

    Ok(CapturedPostTurnTree {
        post_tree_oid,
        post_files_blake3,
        oversized_untracked,
    })
}

async fn verify_tree_exists(git_bin: &Path, worktree: &Path, tree_oid: &str) -> bool {
    let target = format!("{tree_oid}^{{tree}}");
    let mut cmd = git_cmd(git_bin, worktree);
    cmd.args(["rev-parse", "--verify", "--quiet", &target]);
    matches!(run_git_output(cmd).await, Ok(out) if out.status.success())
}

async fn list_tree_entries(
    git_bin: &Path,
    worktree: &Path,
    tree_oid: &str,
) -> Result<HashMap<String, (String, String)>, std::io::Error> {
    let mut cmd = git_cmd(git_bin, worktree);
    cmd.args(["ls-tree", "-r", "-z", tree_oid]);
    let out = run_git_output(cmd).await?;
    if !out.status.success() {
        return Err(std::io::Error::other("git ls-tree failed"));
    }
    let mut entries = HashMap::new();
    for raw in out.stdout.split(|&b| b == 0) {
        if raw.is_empty() {
            continue;
        }
        let line = String::from_utf8_lossy(raw);
        let Some((meta, path)) = line.split_once('\t') else {
            continue;
        };
        let mut parts = meta.split_whitespace();
        let Some(mode) = parts.next() else { continue };
        let Some(_kind) = parts.next() else { continue };
        let Some(oid) = parts.next() else { continue };
        let norm_path = path.replace('\\', "/");
        entries.insert(norm_path, (mode.to_owned(), oid.to_owned()));
    }
    Ok(entries)
}

async fn read_git_blob(
    git_bin: &Path,
    worktree: &Path,
    blob_oid: &str,
) -> Result<Vec<u8>, std::io::Error> {
    let mut cmd = git_cmd(git_bin, worktree);
    cmd.args(["cat-file", "blob", blob_oid]);
    let out = run_git_output(cmd).await?;
    if !out.status.success() {
        return Err(std::io::Error::other("git cat-file blob failed"));
    }
    Ok(out.stdout)
}

fn prune_empty_parent_dirs(worktree_root: &Path, file_path: &Path) {
    let mut cur = file_path.parent();
    while let Some(dir) = cur {
        if dir == worktree_root || !dir.starts_with(worktree_root) {
            break;
        }
        match std::fs::remove_dir(dir) {
            Ok(()) => cur = dir.parent(),
            Err(_) => break,
        }
    }
}

fn redact_checkpoint_app_error(err: &mut AppError, redactor: &SecretRedactor) {
    err.summary = redactor.redact_cow(&err.summary).into_owned();
    if let Some(ref mut h) = err.host_id {
        *h = redactor.redact_cow(h).into_owned();
    }
    if let Some(ref mut drift) = err.drift_conflict {
        for f in &mut drift.drifted_files {
            *f = redactor.redact_cow(f).into_owned();
        }
    }
    if let Some(ref mut files) = err.conflict_files {
        for f in files.iter_mut() {
            *f = redactor.redact_cow(f).into_owned();
        }
    }
}

/// Executes External Drift Guard (`FD-4` §4.2) and restores `worktree` back to `target_turn_seq`'s
/// pre-turn snapshot without touching `git log` or `git stash`.
#[allow(clippy::too_many_arguments)]
pub async fn execute_turn_rollback(
    git_bin: &Path,
    worktree: &Path,
    redactor: &SecretRedactor,
    host_id: Option<&str>,
    task_id: &str,
    target_turn_seq: u32,
    strategy: RollbackStrategy,
    checkpoints: &[cc_db::StoredTurnCheckpointRecord],
) -> Result<RollbackExecutionSummary, AppError> {
    match execute_turn_rollback_inner(
        git_bin,
        worktree,
        redactor,
        host_id,
        task_id,
        target_turn_seq,
        strategy,
        checkpoints,
    )
    .await
    {
        Ok(mut summary) => {
            summary.restored_prompt = redactor.redact_cow(&summary.restored_prompt).into_owned();
            for m in &mut summary.restored_mentions {
                m.rel_path = redactor.redact_cow(&m.rel_path).into_owned();
            }
            for h in &mut summary.restored_asset_hashes {
                *h = redactor.redact_cow(h).into_owned();
            }
            Ok(summary)
        }
        Err(mut err) => {
            redact_checkpoint_app_error(&mut err, redactor);
            Err(err)
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn execute_turn_rollback_inner(
    git_bin: &Path,
    worktree: &Path,
    redactor: &SecretRedactor,
    host_id: Option<&str>,
    task_id: &str,
    target_turn_seq: u32,
    strategy: RollbackStrategy,
    checkpoints: &[cc_db::StoredTurnCheckpointRecord],
) -> Result<RollbackExecutionSummary, AppError> {
    let Some(target_ckpt) = checkpoints.iter().find(|c| c.turn_seq == target_turn_seq) else {
        return Err(AppError::from_code(
            ErrorCode::RollbackCheckpointExpired,
            host_id.map(str::to_owned),
            None,
        ));
    };

    if !verify_tree_exists(git_bin, worktree, &target_ckpt.pre_tree_oid).await {
        return Err(AppError::from_code(
            ErrorCode::RollbackCheckpointExpired,
            host_id.map(str::to_owned),
            None,
        ));
    }

    let mut affected_ckpts: Vec<&cc_db::StoredTurnCheckpointRecord> = checkpoints
        .iter()
        .filter(|c| c.turn_seq >= target_turn_seq)
        .collect();
    affected_ckpts.sort_by_key(|c| c.turn_seq);

    // Collect oversized untracked paths recorded in affected checkpoints so they are never deleted.
    let mut oversized_set: BTreeSet<String> = BTreeSet::new();
    let mut expected_post_hashes: BTreeMap<String, String> = BTreeMap::new();
    let mut ai_affected_paths: BTreeSet<String> = BTreeSet::new();

    for ckpt in &affected_ckpts {
        for big in &ckpt.oversized_untracked {
            oversized_set.insert(big.replace('\\', "/"));
        }
        for (path, hash) in &ckpt.post_files_blake3 {
            let norm = path.replace('\\', "/");
            if !is_internal_excluded_path(&norm) && validate_safe_worktree_rel_path(&norm).is_ok() {
                ai_affected_paths.insert(norm.clone());
                expected_post_hashes.insert(norm, hash.clone());
            }
        }
        if let Some(ref post_oid) = ckpt.post_tree_oid
            && let Ok(diff_paths) =
                diff_tree_paths(git_bin, worktree, &ckpt.pre_tree_oid, post_oid).await
        {
            for p in diff_paths {
                ai_affected_paths.insert(p);
            }
        }
    }

    // Check current working tree status (also discovers files touched by an interrupted/failed turn
    // lacking a `post_tree_oid` or extra edits for `ForceOverwriteAll`).
    let (current_oversized, status_entries) = scan_oversized_untracked(git_bin, worktree)
        .await
        .unwrap_or_default();
    for big in current_oversized {
        oversized_set.insert(big);
    }

    let latest_has_post = affected_ckpts
        .last()
        .is_some_and(|c| c.post_tree_oid.is_some());
    if !latest_has_post {
        for (_xy, rel) in &status_entries {
            let norm = rel.replace('\\', "/");
            if !is_internal_excluded_path(&norm)
                && !oversized_set.contains(&norm)
                && validate_safe_worktree_rel_path(&norm).is_ok()
            {
                ai_affected_paths.insert(norm);
            }
        }
    }

    // External Drift Guard (`FD-4` §4.2): verify current disk BLAKE3 against post-turn snapshot.
    let mut drifted_files: Vec<String> = Vec::new();
    for rel_path in &ai_affected_paths {
        if oversized_set.contains(rel_path) {
            continue;
        }
        if let Some(expected_hash) = expected_post_hashes.get(rel_path)
            && let Ok(current_hash) = hash_worktree_path(worktree, rel_path).await
            && &current_hash != expected_hash
        {
            drifted_files.push(rel_path.clone());
        }
    }
    drifted_files.sort();
    drifted_files.dedup();

    if strategy == RollbackStrategy::Clean && !drifted_files.is_empty() {
        let safe_drifted: Vec<String> = drifted_files
            .into_iter()
            .map(|f| redactor.redact_cow(&f).into_owned())
            .collect();
        let count = safe_drifted.len();
        return Err(AppError::from_code(
            ErrorCode::RollbackExternalDrift,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary(format!(
            "检测到你在外部编辑器修改了 {count} 个文件，已暂停自动覆盖"
        ))
        .with_drift_conflict(DriftConflictDetail {
            target_turn_seq,
            drifted_files: safe_drifted,
        }));
    }

    let skip_set: BTreeSet<String> = match strategy {
        RollbackStrategy::KeepExternalEdits => drifted_files.into_iter().collect(),
        RollbackStrategy::Clean | RollbackStrategy::ForceOverwriteAll => BTreeSet::new(),
    };

    let pre_entries = list_tree_entries(git_bin, worktree, &target_ckpt.pre_tree_oid)
        .await
        .map_err(|_| {
            AppError::from_code(
                ErrorCode::RollbackCheckpointExpired,
                host_id.map(str::to_owned),
                None,
            )
        })?;

    let mut paths_to_restore = ai_affected_paths;
    if strategy == RollbackStrategy::ForceOverwriteAll {
        for (_xy, rel) in &status_entries {
            let norm = rel.replace('\\', "/");
            if !is_internal_excluded_path(&norm)
                && !oversized_set.contains(&norm)
                && validate_safe_worktree_rel_path(&norm).is_ok()
            {
                paths_to_restore.insert(norm);
            }
        }
    }

    let mut restored_files: u32 = 0;
    let mut kept_external_files: u32 = 0;

    for rel_path in paths_to_restore {
        if oversized_set.contains(&rel_path) || is_internal_excluded_path(&rel_path) {
            continue;
        }
        if skip_set.contains(&rel_path) {
            kept_external_files += 1;
            continue;
        }
        if validate_safe_worktree_rel_path(&rel_path).is_err() {
            continue;
        }
        let target_abs = worktree.join(&rel_path);
        let safe_rel = redactor.redact_cow(&rel_path);
        if let Some((mode, blob_oid)) = pre_entries.get(&rel_path) {
            #[cfg(not(unix))]
            let _ = mode;
            let blob = read_git_blob(git_bin, worktree, blob_oid)
                .await
                .map_err(|_| {
                    AppError::from_code(
                        ErrorCode::InternalError,
                        host_id.map(str::to_owned),
                        None,
                    )
                    .with_summary(format!("读取检查点文件失败：{safe_rel}"))
                })?;
            if let Some(parent) = target_abs.parent() {
                tokio::fs::create_dir_all(parent).await.map_err(|_| {
                    AppError::from_code(
                        ErrorCode::InternalError,
                        host_id.map(str::to_owned),
                        None,
                    )
                    .with_summary(format!("重建目录失败：{safe_rel}"))
                })?;
            }
            if tokio::fs::symlink_metadata(&target_abs).await.is_ok() {
                let _ = tokio::fs::remove_file(&target_abs).await;
            }
            #[cfg(unix)]
            if mode == "120000" {
                let link_target = String::from_utf8_lossy(&blob).into_owned();
                tokio::fs::symlink(link_target, &target_abs)
                    .await
                    .map_err(|_| {
                        AppError::from_code(
                            ErrorCode::InternalError,
                            host_id.map(str::to_owned),
                            None,
                        )
                        .with_summary(format!("还原符号链接失败：{safe_rel}"))
                    })?;
                restored_files += 1;
                continue;
            }
            tokio::fs::write(&target_abs, &blob).await.map_err(|_| {
                AppError::from_code(ErrorCode::InternalError, host_id.map(str::to_owned), None)
                    .with_summary(format!("写回检查点文件失败：{safe_rel}"))
            })?;
            #[cfg(unix)]
            if mode == "100755" {
                use std::os::unix::fs::PermissionsExt;
                let _ = tokio::fs::set_permissions(&target_abs, std::fs::Permissions::from_mode(0o755))
                    .await;
            }
            restored_files += 1;
        } else if tokio::fs::symlink_metadata(&target_abs).await.is_ok() {
            tokio::fs::remove_file(&target_abs).await.map_err(|_| {
                AppError::from_code(ErrorCode::InternalError, host_id.map(str::to_owned), None)
                    .with_summary(format!("删除该轮新建文件失败：{safe_rel}"))
            })?;
            prune_empty_parent_dirs(worktree, &target_abs);
            restored_files += 1;
        }
    }

    let removed_ref_turns: Vec<u32> = affected_ckpts.iter().map(|c| c.turn_seq).collect();
    prune_checkpoint_refs(git_bin, worktree, task_id, &removed_ref_turns).await;

    Ok(RollbackExecutionSummary {
        target_turn_seq,
        strategy,
        restored_files,
        kept_external_files,
        restored_prompt: target_ckpt.user_prompt.clone(),
        restored_mentions: target_ckpt.mentions.clone(),
        restored_asset_hashes: target_ckpt.asset_hashes.clone(),
        removed_ref_turns,
    })
}

/// Deletes private `refs/cc-agent/checkpoints/<task_id>/turn-<seq>-{pre,post}` refs for pruned turns.
pub async fn prune_checkpoint_refs(
    git_bin: &Path,
    worktree: &Path,
    task_id: &str,
    turn_seqs: &[u32],
) {
    if turn_seqs.is_empty() || resolve_git_dir(git_bin, worktree).await.is_none() {
        return;
    }
    for &seq in turn_seqs {
        for phase in ["pre", "post"] {
            let ref_name = checkpoint_ref_name(task_id, seq, phase);
            let mut cmd = git_cmd(git_bin, worktree);
            cmd.args(["update-ref", "-d", &ref_name]);
            let _ = run_git_output(cmd).await;
        }
    }
}

/// Deletes the entire `refs/cc-agent/checkpoints/<task_id>/` private namespace on task cancel / archive / disposal.
pub async fn purge_task_checkpoint_namespace(git_bin: &Path, worktree: &Path, task_id: &str) {
    if resolve_git_dir(git_bin, worktree).await.is_none() {
        return;
    }
    let safe = sanitize_checkpoint_task_id(task_id);
    let prefix = format!("refs/cc-agent/checkpoints/{safe}/");
    let mut list_cmd = git_cmd(git_bin, worktree);
    list_cmd.args(["for-each-ref", "--format=%(refname)", &prefix]);
    let Ok(out) = run_git_output(list_cmd).await else {
        return;
    };
    if !out.status.success() {
        return;
    }
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let ref_name = line.trim();
        if !ref_name.is_empty() {
            let mut del = git_cmd(git_bin, worktree);
            del.args(["update-ref", "-d", ref_name]);
            let _ = run_git_output(del).await;
        }
    }
}
