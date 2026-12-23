//! 5-Policy Task Disposal, Deterministic `gh`-less Compare PR URL Fallback & Safe Merge Conflict Abort
//! (`S-16` / `UC-08` / `B-02` / `FD-7` §7.2).
//!
//! - Zero `libgit2` / `cmake` dependency: 100% async `git` + optional `gh` CLI orchestration (`CS-10`).
//! - Never asks for separate GitHub API tokens (`B-02`): uses `gh` if authenticated, otherwise
//!   deterministically pushes the branch and constructs a pre-filled GitHub/GitLab Compare PR URL.
//! - On local `merge` conflict or dirty primary checkout: immediately executes `git merge --abort`
//!   so `git status --porcelain` stays 100% clean, persists `DomainEvent::TaskDisposed { conflict_files }`,
//!   and returns `DISPOSAL_MERGE_CONFLICT` with structured conflict files for one-click AI rebase resolution.

use crate::checkpoint::purge_task_checkpoint_namespace;
use crate::project_manager::check_layer0_dangerous_command;
use crate::workspace_inspector::validate_safe_worktree_rel_path;
use cc_adapters::{configure_tokio_command_process_group, create_native_process_tree_guard};
use cc_crypto::SecretRedactor;
use cc_protocol::{AppError, DisposalPolicy, ErrorCode, ProjectSummary, TaskDetail};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::mpsc;

/// Live deploy command lifecycle & output stream events emitted while `merge_push_deploy` runs (`S-16` §一.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeployLogEvent {
    Started { command: String },
    Chunk { text: String },
    Finished { ok: bool, exit_code: Option<i32>, duration_ms: u64 },
}

const GIT_DISPOSAL_TIMEOUT: Duration = Duration::from_secs(45);
const DEPLOY_COMMAND_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_DEPLOY_OUTPUT_BYTES: usize = 64 * 1024;

/// Request passed to the injectable `GhPrProvider` seam (`CS-08`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GhPrCreateRequest {
    pub worktree_path: PathBuf,
    pub base_branch: String,
    pub head_branch: String,
    pub title: String,
    pub body: String,
}

/// Outcome returned by `GhPrProvider::try_create_pr`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GhPrAttemptOutcome {
    /// `gh` is installed & authenticated and successfully created the Pull Request.
    Created { pr_url: String },
    /// `gh` is missing, not authenticated, or unavailable -> fall back deterministically to Compare PR URL.
    UnavailableFallback,
}

/// Deep testable seam abstracting `gh auth status` + `gh pr create` (`CS-08`).
pub trait GhPrProvider: Send + Sync + 'static {
    fn try_create_pr(
        &self,
        req: GhPrCreateRequest,
    ) -> Pin<Box<dyn Future<Output = GhPrAttemptOutcome> + Send + '_>>;
}

/// Production `gh` CLI provider invoking `gh auth status` followed by `gh pr create`.
#[derive(Debug, Clone)]
pub struct SystemGhPrProvider {
    gh_bin: PathBuf,
}

impl SystemGhPrProvider {
    pub fn new(gh_bin: impl Into<PathBuf>) -> Self {
        Self {
            gh_bin: gh_bin.into(),
        }
    }
}

impl Default for SystemGhPrProvider {
    fn default() -> Self {
        Self::new("gh")
    }
}

impl GhPrProvider for SystemGhPrProvider {
    fn try_create_pr(
        &self,
        req: GhPrCreateRequest,
    ) -> Pin<Box<dyn Future<Output = GhPrAttemptOutcome> + Send + '_>> {
        Box::pin(async move {
            let auth_check = tokio::time::timeout(
                Duration::from_secs(10),
                Command::new(&self.gh_bin)
                    .current_dir(&req.worktree_path)
                    .args(["auth", "status"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .env("GH_PROMPT_DISABLED", "1")
                    .env("GIT_TERMINAL_PROMPT", "0")
                    .kill_on_drop(true)
                    .status(),
            )
            .await;

            if !matches!(auth_check, Ok(Ok(status)) if status.success()) {
                return GhPrAttemptOutcome::UnavailableFallback;
            }

            let create_out = tokio::time::timeout(
                GIT_DISPOSAL_TIMEOUT,
                Command::new(&self.gh_bin)
                    .current_dir(&req.worktree_path)
                    .args([
                        "pr",
                        "create",
                        "--base",
                        &req.base_branch,
                        "--head",
                        &req.head_branch,
                        "--title",
                        &req.title,
                        "--body",
                        &req.body,
                    ])
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .env("GH_PROMPT_DISABLED", "1")
                    .env("GIT_TERMINAL_PROMPT", "0")
                    .kill_on_drop(true)
                    .output(),
            )
            .await;

            if let Ok(Ok(out)) = create_out
                && out.status.success()
            {
                let stdout = String::from_utf8_lossy(&out.stdout);
                if let Some(url) = stdout
                    .lines()
                    .map(str::trim)
                    .find(|l| l.starts_with("https://") || l.starts_with("http://"))
                {
                    return GhPrAttemptOutcome::Created {
                        pr_url: url.to_owned(),
                    };
                }
            }

            GhPrAttemptOutcome::UnavailableFallback
        })
    }
}

/// Deterministic scripted `GhPrProvider` used in vertical Rust TDD (`CS-08` / `S-16` §6.2).
#[derive(Debug, Clone)]
pub struct ScriptedGhPrProvider {
    outcome: GhPrAttemptOutcome,
}

impl ScriptedGhPrProvider {
    pub fn created(pr_url: impl Into<String>) -> Self {
        Self {
            outcome: GhPrAttemptOutcome::Created {
                pr_url: pr_url.into(),
            },
        }
    }

    pub fn unavailable() -> Self {
        Self {
            outcome: GhPrAttemptOutcome::UnavailableFallback,
        }
    }
}

impl GhPrProvider for ScriptedGhPrProvider {
    fn try_create_pr(
        &self,
        _req: GhPrCreateRequest,
    ) -> Pin<Box<dyn Future<Output = GhPrAttemptOutcome> + Send + '_>> {
        let outcome = self.outcome.clone();
        Box::pin(async move { outcome })
    }
}

/// Result of executing a `DisposeTask` workflow against the real Git worktree/repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisposalExecutionOutcome {
    pub policy: DisposalPolicy,
    pub mark_completed: bool,
    pub pr_url: Option<String>,
    pub compare_url: Option<String>,
    pub conflict_files: Vec<String>,
    pub deploy_output: Option<String>,
    pub error: Option<AppError>,
}

fn percent_encode_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn percent_encode_branch_path(branch: &str) -> String {
    branch
        .split('/')
        .map(percent_encode_component)
        .collect::<Vec<_>>()
        .join("/")
}

/// Parses an HTTPS / SSH / `git@` remote URL into `(host, owner_and_repo_path)`.
fn parse_git_remote_host_and_path(remote_url: &str) -> Option<(String, String)> {
    let trimmed = remote_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }

    // SCP-like SSH form: `git@github.com:owner/repo.git`
    if let Some(at_rest) = trimmed.strip_prefix("git@")
        && let Some((host, path)) = at_rest.split_once(':')
    {
        let clean_path = path
            .trim_start_matches('/')
            .trim_end_matches(".git")
            .trim_matches('/')
            .to_owned();
        if !host.is_empty() && clean_path.contains('/') {
            return Some((host.to_ascii_lowercase(), clean_path));
        }
    }

    // Scheme form: `https://github.com/owner/repo.git`, `http://...`, `ssh://git@gitlab.com/group/repo.git`
    let after_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .or_else(|| trimmed.strip_prefix("ssh://"))?;
    let (authority, path_raw) = after_scheme.split_once('/')?;
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = host_port
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let clean_path = path_raw
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .trim_end_matches(".git")
        .trim_matches('/')
        .to_owned();

    if host.is_empty() || !clean_path.contains('/') {
        return None;
    }
    Some((host, clean_path))
}

/// Pure-Rust deterministic pre-filled Compare PR / Merge Request URL builder (`FD-7` §7.2).
///
/// Supports GitHub (`github.com` / enterprise), GitLab (`gitlab.com` / `gitlab.*`), and generic
/// HTTPS Git hosts without requiring any GitHub API token (`B-02`).
pub fn build_compare_pr_url(
    remote_url: &str,
    base_branch: &str,
    head_branch: &str,
    title: &str,
    body: &str,
) -> Option<String> {
    let (host, repo_path) = parse_git_remote_host_and_path(remote_url)?;
    let enc_title = percent_encode_component(title.trim());
    let enc_body = percent_encode_component(body.trim());

    if host.contains("gitlab") {
        let enc_source = percent_encode_component(head_branch.trim());
        let enc_target = percent_encode_component(base_branch.trim());
        return Some(format!(
            "https://{host}/{repo_path}/-/merge_requests/new?merge_request%5Bsource_branch%5D={enc_source}&merge_request%5Btarget_branch%5D={enc_target}&merge_request%5Btitle%5D={enc_title}&merge_request%5Bdescription%5D={enc_body}"
        ));
    }

    let enc_base = percent_encode_branch_path(base_branch.trim());
    let enc_head = percent_encode_branch_path(head_branch.trim());
    Some(format!(
        "https://{host}/{repo_path}/compare/{enc_base}...{enc_head}?expand=1&title={enc_title}&body={enc_body}"
    ))
}

/// Constructs the structured `SendTurn` instruction dispatched when the user clicks
/// `[派当前执行器自动解冲突并跑测试]` after `DISPOSAL_MERGE_CONFLICT` (`S-16` §三 row 5).
pub fn build_merge_conflict_resolution_prompt(
    base_branch: &str,
    conflict_files: &[String],
) -> String {
    let mut prompt = format!(
        "尝试合并至基线分支 `{base_branch}` 时发生代码冲突（已安全中止合并）。\n\
         请在当前任务 Worktree 中执行 `git rebase {base_branch}`，逐一消解以下冲突文件并保持业务逻辑完整：\n"
    );
    if conflict_files.is_empty() {
        prompt.push_str("- 请先运行 `git status` 检查冲突文件列表\n");
    } else {
        for file in conflict_files {
            prompt.push_str(&format!("- `{file}`\n"));
        }
    }
    prompt.push_str(
        "\n完成 rebase 后请运行本项目完整测试与静态检查，确认全部通过且 `git status` 干净后汇报结果。",
    );
    prompt
}

fn git_cmd(git_bin: &Path, dir: &Path) -> Command {
    let mut cmd = Command::new(git_bin);
    cmd.arg("-C")
        .arg(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .kill_on_drop(true);
    cmd
}

async fn run_git(mut cmd: Command) -> Result<std::process::Output, std::io::Error> {
    tokio::time::timeout(GIT_DISPOSAL_TIMEOUT, cmd.output())
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "git command timed out"))?
}

fn looks_like_git_auth_error(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("permission denied (publickey)")
        || lower.contains("authentication failed")
        || lower.contains("could not read username")
        || lower.contains("invalid username or password")
        || lower.contains("terminal prompts disabled")
        || lower.contains("403")
        || lower.contains("401")
}

async fn has_git_author_configured(git_bin: &Path, dir: &Path) -> bool {
    let mut cmd = git_cmd(git_bin, dir);
    cmd.args(["config", "--get", "user.email"]);
    matches!(run_git(cmd).await, Ok(out) if out.status.success() && !String::from_utf8_lossy(&out.stdout).trim().is_empty())
}

async fn collect_dirty_files(
    git_bin: &Path,
    dir: &Path,
    tracked_only: bool,
) -> Result<Vec<String>, std::io::Error> {
    let mut cmd = git_cmd(git_bin, dir);
    if tracked_only {
        cmd.args(["status", "--porcelain=v1", "-z", "--untracked-files=no"]);
    } else {
        cmd.args(["status", "--porcelain=v1", "-z", "--untracked-files=all"]);
    }
    let out = run_git(cmd).await?;
    if !out.status.success() {
        return Err(std::io::Error::other("git status failed"));
    }
    let mut dirty = Vec::new();
    let mut iter = out.stdout.split(|&b| b == 0).peekable();
    while let Some(entry) = iter.next() {
        if entry.len() < 4 {
            continue;
        }
        let xy = String::from_utf8_lossy(&entry[0..2]);
        let path = String::from_utf8_lossy(&entry[3..]).replace('\\', "/");
        if xy.starts_with('R') || xy.starts_with('C') || xy.ends_with('R') || xy.ends_with('C') {
            let _ = iter.next();
        }
        if path != ".agents"
            && !path.starts_with(".agents/")
            && validate_safe_worktree_rel_path(&path).is_ok()
        {
            dirty.push(path);
        }
    }
    dirty.sort();
    dirty.dedup();
    Ok(dirty)
}

async fn ensure_worktree_changes_committed(
    git_bin: &Path,
    worktree: &Path,
    commit_title: &str,
    host_id: Option<&str>,
) -> Result<(), AppError> {
    let dirty = collect_dirty_files(git_bin, worktree, false)
        .await
        .map_err(|_| {
            AppError::from_code(ErrorCode::InternalError, host_id.map(str::to_owned), None)
                .with_summary("读取任务工作区 Git 状态失败")
        })?;
    if dirty.is_empty() {
        return Ok(());
    }

    let mut pathspecs_nul = Vec::new();
    for rel_path in &dirty {
        pathspecs_nul.extend_from_slice(rel_path.as_bytes());
        pathspecs_nul.push(0);
    }
    let mut add = git_cmd(git_bin, worktree);
    add.stdin(Stdio::piped())
        .args(["add", "-A", "--pathspec-from-file=-", "--pathspec-file-nul"]);
    let add_out = async {
        use tokio::io::AsyncWriteExt;
        let mut child = add.spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(&pathspecs_nul).await?;
            stdin.shutdown().await?;
        }
        tokio::time::timeout(GIT_DISPOSAL_TIMEOUT, child.wait_with_output())
            .await
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "git add timed out"))?
    }
    .await
    .map_err(|_| {
        AppError::from_code(ErrorCode::InternalError, host_id.map(str::to_owned), None)
            .with_summary("暂存工作区变更失败")
    })?;
    if !add_out.status.success() {
        return Err(
            AppError::from_code(ErrorCode::InternalError, host_id.map(str::to_owned), None)
                .with_summary("暂存工作区变更失败"),
        );
    }

    let mut commit = git_cmd(git_bin, worktree);
    if !has_git_author_configured(git_bin, worktree).await {
        commit.args([
            "-c",
            "user.name=cc-agent-rs",
            "-c",
            "user.email=cc-agent-rs@local.invalid",
        ]);
    }
    let msg = if commit_title.trim().is_empty() {
        "feat: deliver task workspace changes"
    } else {
        commit_title.trim()
    };
    commit.args(["commit", "-m", msg]);
    let commit_out = run_git(commit).await.map_err(|_| {
        AppError::from_code(ErrorCode::InternalError, host_id.map(str::to_owned), None)
            .with_summary("提交任务分支改动失败")
    })?;
    if !commit_out.status.success() {
        let stderr = String::from_utf8_lossy(&commit_out.stderr);
        if !stderr.contains("nothing to commit") {
            return Err(AppError::from_code(
                ErrorCode::InternalError,
                host_id.map(str::to_owned),
                None,
            )
            .with_summary("提交任务分支改动失败，请检查工作区状态"));
        }
    }
    Ok(())
}

async fn commits_ahead_of_base(
    git_bin: &Path,
    worktree: &Path,
    base_branch: &str,
    head_branch: &str,
) -> Result<u32, std::io::Error> {
    let range = format!("{base_branch}..{head_branch}");
    let mut cmd = git_cmd(git_bin, worktree);
    cmd.args(["rev-list", "--count", &range]);
    let out = run_git(cmd).await?;
    if !out.status.success() {
        return Err(std::io::Error::other("git rev-list failed"));
    }
    let parsed = String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse::<u32>()
        .unwrap_or(0);
    Ok(parsed)
}

async fn get_remote_origin_url(git_bin: &Path, dir: &Path) -> Option<String> {
    let mut cmd = git_cmd(git_bin, dir);
    cmd.args(["remote", "get-url", "origin"]);
    let out = run_git(cmd).await.ok()?;
    if !out.status.success() {
        return None;
    }
    let url = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if url.is_empty() { None } else { Some(url) }
}

async fn collect_unmerged_conflict_files(git_bin: &Path, repo_path: &Path) -> Vec<String> {
    let mut cmd = git_cmd(git_bin, repo_path);
    cmd.args(["diff", "--name-only", "--diff-filter=U", "-z"]);
    if let Ok(out) = run_git(cmd).await
        && out.status.success()
    {
        let mut files: Vec<String> = out
            .stdout
            .split(|&b| b == 0)
            .filter(|s| !s.is_empty())
            .map(|s| String::from_utf8_lossy(s).replace('\\', "/"))
            .filter(|p| validate_safe_worktree_rel_path(p).is_ok())
            .collect();
        files.sort();
        files.dedup();
        if !files.is_empty() {
            return files;
        }
    }
    Vec::new()
}

fn truncate_utf8_tail(raw: &str, max_bytes: usize) -> String {
    if raw.len() <= max_bytes {
        return raw.to_owned();
    }
    let mut start = raw.len() - max_bytes;
    while start < raw.len() && !raw.is_char_boundary(start) {
        start += 1;
    }
    raw[start..].to_owned()
}

fn redact_disposal_app_error(err: &mut AppError, redactor: &SecretRedactor) {
    err.summary = redactor.redact_cow(&err.summary).into_owned();
    if let Some(host) = &mut err.host_id {
        *host = redactor.redact_cow(host).into_owned();
    }
    if let Some(drift) = &mut err.drift_conflict {
        for f in &mut drift.drifted_files {
            *f = redactor.redact_cow(f).into_owned();
        }
    }
    if let Some(files) = &mut err.conflict_files {
        for f in files.iter_mut() {
            *f = redactor.redact_cow(f).into_owned();
        }
    }
}

async fn run_deploy_command(
    repo_path: &Path,
    deploy_command: &str,
    redactor: &SecretRedactor,
    host_id: Option<&str>,
    deploy_log_tx: Option<&mpsc::Sender<DeployLogEvent>>,
) -> Result<String, (String, AppError)> {
    // Enforce Layer-0 constitutional safety guard before spawning any deploy command (`FD-3` §3.1).
    if let Err(mut guard_err) = check_layer0_dangerous_command(deploy_command, host_id) {
        redact_disposal_app_error(&mut guard_err, redactor);
        return Err((String::new(), guard_err));
    }

    let safe_cmd_preview = redactor.redact_cow(deploy_command).into_owned();
    if let Some(tx) = deploy_log_tx {
        let _ = tx
            .send(DeployLogEvent::Started {
                command: safe_cmd_preview,
            })
            .await;
    }

    let started = Instant::now();

    #[cfg(unix)]
    let mut cmd = {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", deploy_command]);
        c
    };
    #[cfg(windows)]
    let mut cmd = {
        let mut c = Command::new("cmd");
        c.args(["/C", deploy_command]);
        c
    };

    cmd.current_dir(repo_path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("GIT_TERMINAL_PROMPT", "0")
        .kill_on_drop(true);
    configure_tokio_command_process_group(&mut cmd);

    let mut child = cmd.spawn().map_err(|_| {
        (
            String::new(),
            AppError::from_code(
                ErrorCode::DisposalDeployFailed,
                host_id.map(str::to_owned),
                None,
            ),
        )
    })?;

    let proc_guard = create_native_process_tree_guard(None).ok();
    if let (Some(guard), Some(pid)) = (&proc_guard, child.id()) {
        let _ = guard.attach(pid);
    }

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let (chunk_tx, mut chunk_rx) = mpsc::channel::<Vec<u8>>(32);

    let spawn_reader = |pipe: Option<tokio::process::ChildStdout>, tx: mpsc::Sender<Vec<u8>>| {
        tokio::spawn(async move {
            if let Some(mut reader) = pipe {
                let mut buf = [0u8; 4096];
                while let Ok(n) = reader.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    if tx.send(buf[..n].to_vec()).await.is_err() {
                        break;
                    }
                }
            }
        })
    };
    let spawn_err_reader = |pipe: Option<tokio::process::ChildStderr>, tx: mpsc::Sender<Vec<u8>>| {
        tokio::spawn(async move {
            if let Some(mut reader) = pipe {
                let mut buf = [0u8; 4096];
                while let Ok(n) = reader.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    if tx.send(buf[..n].to_vec()).await.is_err() {
                        break;
                    }
                }
            }
        })
    };

    let out_task = spawn_reader(stdout_pipe, chunk_tx.clone());
    let err_task = spawn_err_reader(stderr_pipe, chunk_tx);

    let mut combined_redacted = String::new();
    let stream_and_wait = async {
        while let Some(raw_bytes) = chunk_rx.recv().await {
            let chunk_str = String::from_utf8_lossy(&raw_bytes);
            let safe_chunk = redactor.redact_cow(&chunk_str).into_owned();
            if !safe_chunk.is_empty() {
                combined_redacted.push_str(&safe_chunk);
                if combined_redacted.len() > MAX_DEPLOY_OUTPUT_BYTES * 2 {
                    combined_redacted =
                        truncate_utf8_tail(&combined_redacted, MAX_DEPLOY_OUTPUT_BYTES);
                }
                if let Some(tx) = deploy_log_tx {
                    let _ = tx.send(DeployLogEvent::Chunk { text: safe_chunk }).await;
                }
            }
        }
        let _ = out_task.await;
        let _ = err_task.await;
        child.wait().await
    };

    let wait_res = tokio::time::timeout(DEPLOY_COMMAND_TIMEOUT, stream_and_wait).await;
    let duration_ms = started.elapsed().as_millis().min(u64::MAX as u128) as u64;
    let status = match wait_res {
        Ok(Ok(st)) => {
            if let Some(guard) = &proc_guard {
                let _ = guard.terminate_tree();
            }
            st
        }
        Ok(Err(_)) | Err(_) => {
            if let Some(guard) = &proc_guard {
                let _ = guard.terminate_tree();
            }
            let msg = "部署命令执行超时，已安全终止子进程树".to_owned();
            if let Some(tx) = deploy_log_tx {
                let _ = tx.send(DeployLogEvent::Chunk { text: msg.clone() }).await;
                let _ = tx
                    .send(DeployLogEvent::Finished {
                        ok: false,
                        exit_code: None,
                        duration_ms,
                    })
                    .await;
            }
            return Err((
                msg,
                AppError::from_code(
                    ErrorCode::DisposalDeployFailed,
                    host_id.map(str::to_owned),
                    None,
                ),
            ));
        }
    };

    // Re-redact assembled output buffer so secrets split across 4 KiB pipe chunks are scrubbed before WAL persistence (`CS-10`).
    let bounded = redactor
        .redact_cow(&truncate_utf8_tail(&combined_redacted, MAX_DEPLOY_OUTPUT_BYTES))
        .into_owned();
    let ok = status.success();
    if let Some(tx) = deploy_log_tx {
        let _ = tx
            .send(DeployLogEvent::Finished {
                ok,
                exit_code: status.code(),
                duration_ms,
            })
            .await;
    }

    if ok {
        Ok(bounded)
    } else {
        Err((
            bounded,
            AppError::from_code(
                ErrorCode::DisposalDeployFailed,
                host_id.map(str::to_owned),
                None,
            ),
        ))
    }
}

/// Executes all 5 `DisposalPolicy` workflows against the real Git repository / worktree (`FD-7` §7.2).
#[allow(clippy::too_many_arguments)]
pub async fn execute_task_disposal(
    git_bin: &Path,
    gh_provider: &dyn GhPrProvider,
    redactor: &SecretRedactor,
    host_id: &str,
    project: &ProjectSummary,
    task: &TaskDetail,
    policy: DisposalPolicy,
    remote_url_override: Option<&str>,
    deploy_log_tx: Option<mpsc::Sender<DeployLogEvent>>,
) -> Result<DisposalExecutionOutcome, AppError> {
    match execute_task_disposal_inner(
        git_bin,
        gh_provider,
        redactor,
        host_id,
        project,
        task,
        policy,
        remote_url_override,
        deploy_log_tx,
    )
    .await
    {
        Ok(mut outcome) => {
            if let Some(ref mut pr) = outcome.pr_url {
                *pr = redactor.redact_cow(pr).into_owned();
            }
            if let Some(ref mut cmp) = outcome.compare_url {
                *cmp = redactor.redact_cow(cmp).into_owned();
            }
            if let Some(ref mut out) = outcome.deploy_output {
                *out = redactor.redact_cow(out).into_owned();
            }
            for f in &mut outcome.conflict_files {
                *f = redactor.redact_cow(f).into_owned();
            }
            if let Some(ref mut err) = outcome.error {
                redact_disposal_app_error(err, redactor);
            }
            Ok(outcome)
        }
        Err(mut err) => {
            redact_disposal_app_error(&mut err, redactor);
            Err(err)
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn execute_task_disposal_inner(
    git_bin: &Path,
    gh_provider: &dyn GhPrProvider,
    redactor: &SecretRedactor,
    host_id: &str,
    project: &ProjectSummary,
    task: &TaskDetail,
    policy: DisposalPolicy,
    remote_url_override: Option<&str>,
    deploy_log_tx: Option<mpsc::Sender<DeployLogEvent>>,
) -> Result<DisposalExecutionOutcome, AppError> {
    let repo_path = PathBuf::from(&project.repo_path);
    let worktree_path = task
        .worktree_path
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| repo_path.clone());
    let base_branch = task
        .base_branch
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&project.default_branch)
        .to_owned();
    let head_branch = task
        .branch_name
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&base_branch)
        .to_owned();

    match policy {
        DisposalPolicy::KeepWorktree => Ok(DisposalExecutionOutcome {
            policy,
            mark_completed: true,
            pr_url: None,
            compare_url: None,
            conflict_files: Vec::new(),
            deploy_output: None,
            error: None,
        }),
        DisposalPolicy::CreatePr => {
            ensure_worktree_changes_committed(git_bin, &worktree_path, &task.title, Some(host_id))
                .await?;
            if head_branch != base_branch {
                let ahead =
                    commits_ahead_of_base(git_bin, &worktree_path, &base_branch, &head_branch)
                        .await
                        .unwrap_or(0);
                if ahead == 0 {
                    return Err(AppError::from_code(
                        ErrorCode::InvalidProjectConfig,
                        Some(host_id.to_owned()),
                        None,
                    )
                    .with_summary("当前分支暂无相对基线分支的新变更"));
                }
            }

            let mut push = git_cmd(git_bin, &worktree_path);
            push.args(["push", "-u", "origin", &head_branch]);
            let push_out = run_git(push).await.map_err(|_| {
                AppError::from_code(ErrorCode::GitAuthFailed, Some(host_id.to_owned()), None)
            })?;
            if !push_out.status.success() {
                let stderr = String::from_utf8_lossy(&push_out.stderr);
                if looks_like_git_auth_error(&stderr) {
                    return Err(AppError::from_code(
                        ErrorCode::GitAuthFailed,
                        Some(host_id.to_owned()),
                        None,
                    ));
                }
                return Err(AppError::from_code(
                    ErrorCode::GitAuthFailed,
                    Some(host_id.to_owned()),
                    None,
                )
                .with_summary("推送分支至远端失败，请检查本机 Git 远端与鉴权配置"));
            }

            // Redact PR metadata BEFORE invoking `gh` or percent-encoding into Compare PR URLs (`CS-10`).
            let safe_title = redactor.redact_cow(&task.title).into_owned();
            let safe_base = redactor.redact_cow(&base_branch).into_owned();
            let safe_head = redactor.redact_cow(&head_branch).into_owned();
            let safe_pr_body = redactor
                .redact_cow(&format!(
                    "由 CC-AGENT-RS 任务 `{safe_title}` 自动交付。\n\n- 基线分支：`{safe_base}`\n- 任务分支：`{safe_head}`"
                ))
                .into_owned();
            let attempt = gh_provider
                .try_create_pr(GhPrCreateRequest {
                    worktree_path: worktree_path.clone(),
                    base_branch: safe_base.clone(),
                    head_branch: safe_head.clone(),
                    title: safe_title.clone(),
                    body: safe_pr_body.clone(),
                })
                .await;

            let (pr_url, compare_url) = match attempt {
                GhPrAttemptOutcome::Created { pr_url } => {
                    (Some(redactor.redact_cow(&pr_url).into_owned()), None)
                }
                GhPrAttemptOutcome::UnavailableFallback => {
                    let remote = match remote_url_override {
                        Some(r) => Some(r.to_owned()),
                        None => get_remote_origin_url(git_bin, &worktree_path).await,
                    };
                    let fallback = remote
                        .as_deref()
                        .and_then(|url| {
                            build_compare_pr_url(
                                url,
                                &safe_base,
                                &safe_head,
                                &safe_title,
                                &safe_pr_body,
                            )
                        })
                        .or_else(|| {
                            project.github_repo.as_deref().and_then(|slug| {
                                build_compare_pr_url(
                                    &format!("https://github.com/{slug}.git"),
                                    &safe_base,
                                    &safe_head,
                                    &safe_title,
                                    &safe_pr_body,
                                )
                            })
                        })
                        .map(|u| redactor.redact_cow(&u).into_owned());
                    (None, fallback)
                }
            };

            purge_task_checkpoint_namespace(git_bin, &worktree_path, &task.task_id).await;

            Ok(DisposalExecutionOutcome {
                policy,
                mark_completed: true,
                pr_url,
                compare_url,
                conflict_files: Vec::new(),
                deploy_output: None,
                error: None,
            })
        }
        DisposalPolicy::Merge
        | DisposalPolicy::MergeAndPush
        | DisposalPolicy::MergePushDeploy => {
            // Validate deploy_command upfront for `MergePushDeploy` before mutating git branches.
            let deploy_cmd_opt = if policy == DisposalPolicy::MergePushDeploy {
                let Some(cmd_str) = project
                    .deploy_command
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    return Err(AppError::from_code(
                        ErrorCode::InvalidProjectConfig,
                        Some(host_id.to_owned()),
                        None,
                    )
                    .with_summary(
                        "当前项目尚未配置部署命令（deploy_command），请先在项目设置中补充",
                    ));
                };
                check_layer0_dangerous_command(cmd_str, Some(host_id))?;
                Some(cmd_str.to_owned())
            } else {
                None
            };

            // Commit any uncommitted AI edits on the task branch prior to merge/push.
            ensure_worktree_changes_committed(git_bin, &worktree_path, &task.title, Some(host_id))
                .await?;

            // Guard State 1 (`Empty`) while allowing `[重试部署命令]` after a prior
            // `DISPOSAL_DEPLOY_FAILED` where merge+push already landed (`ahead == 0`, `S-16` §五).
            let mut already_merged_deploy_retry = false;
            if head_branch != base_branch {
                let ahead =
                    commits_ahead_of_base(git_bin, &worktree_path, &base_branch, &head_branch)
                        .await
                        .unwrap_or(0);
                if ahead == 0 {
                    if policy == DisposalPolicy::MergePushDeploy
                        && task.disposal_policy == DisposalPolicy::MergePushDeploy
                        && task.last_turn_seq > 0
                    {
                        already_merged_deploy_retry = true;
                    } else {
                        return Err(AppError::from_code(
                            ErrorCode::InvalidProjectConfig,
                            Some(host_id.to_owned()),
                            None,
                        )
                        .with_summary("当前分支暂无相对基线分支的新变更"));
                    }
                }
            }

            if !already_merged_deploy_retry {
                // Protect uncommitted tracked edits in primary repo_path before merging (`FD-7` §7.2).
                let primary_dirty: Vec<String> = collect_dirty_files(git_bin, &repo_path, true)
                    .await
                    .unwrap_or_default()
                    .into_iter()
                    .map(|f| redactor.redact_cow(&f).into_owned())
                    .collect();
                if !primary_dirty.is_empty() && head_branch != base_branch {
                    let mut err = AppError::from_code(
                        ErrorCode::DisposalMergeConflict,
                        Some(host_id.to_owned()),
                        None,
                    )
                    .with_summary(format!(
                        "目标主目录存在未提交改动，已安全中止合并至 {base_branch} 以保持工作区干净"
                    ))
                    .with_conflict_files(primary_dirty.clone());
                    redact_disposal_app_error(&mut err, redactor);
                    return Ok(DisposalExecutionOutcome {
                        policy,
                        mark_completed: false,
                        pr_url: None,
                        compare_url: None,
                        conflict_files: primary_dirty,
                        deploy_output: None,
                        error: Some(err),
                    });
                }

                if head_branch != base_branch {
                    let mut checkout = git_cmd(git_bin, &repo_path);
                    checkout.args(["checkout", &base_branch]);
                    let co_out = run_git(checkout).await.map_err(|_| {
                        AppError::from_code(
                            ErrorCode::DisposalMergeConflict,
                            Some(host_id.to_owned()),
                            None,
                        )
                    })?;
                    if !co_out.status.success() {
                        let mut err = AppError::from_code(
                            ErrorCode::DisposalMergeConflict,
                            Some(host_id.to_owned()),
                            None,
                        )
                        .with_summary(format!(
                            "切换至基线分支 {base_branch} 失败，请检查主目录状态"
                        ));
                        redact_disposal_app_error(&mut err, redactor);
                        return Err(err);
                    }

                    let mut merge = git_cmd(git_bin, &repo_path);
                    if !has_git_author_configured(git_bin, &repo_path).await {
                        merge.args([
                            "-c",
                            "user.name=cc-agent-rs",
                            "-c",
                            "user.email=cc-agent-rs@local.invalid",
                        ]);
                    }
                    merge.args(["merge", "--no-edit", &head_branch]);
                    let merge_out = run_git(merge).await.map_err(|_| {
                        AppError::from_code(
                            ErrorCode::DisposalMergeConflict,
                            Some(host_id.to_owned()),
                            None,
                        )
                    })?;

                    if !merge_out.status.success() {
                        let conflict_files: Vec<String> =
                            collect_unmerged_conflict_files(git_bin, &repo_path)
                                .await
                                .into_iter()
                                .map(|f| redactor.redact_cow(&f).into_owned())
                                .collect();
                        // CRITICAL (`FD-7` §7.2 & `S-16` §6.2): ALWAYS abort merge so `git status --porcelain` stays clean!
                        let mut abort = git_cmd(git_bin, &repo_path);
                        abort.args(["merge", "--abort"]);
                        let _ = run_git(abort).await;

                        let mut err = AppError::from_code(
                            ErrorCode::DisposalMergeConflict,
                            Some(host_id.to_owned()),
                            None,
                        )
                        .with_summary(format!(
                            "合并至 {base_branch} 存在冲突，已安全中止合并保持工作区干净"
                        ))
                        .with_conflict_files(conflict_files.clone());
                        redact_disposal_app_error(&mut err, redactor);
                        return Ok(DisposalExecutionOutcome {
                            policy,
                            mark_completed: false,
                            pr_url: None,
                            compare_url: None,
                            conflict_files,
                            deploy_output: None,
                            error: Some(err),
                        });
                    }
                }

                if matches!(
                    policy,
                    DisposalPolicy::MergeAndPush | DisposalPolicy::MergePushDeploy
                ) {
                    let mut push = git_cmd(git_bin, &repo_path);
                    push.args(["push", "origin", &base_branch]);
                    let push_out = run_git(push).await.map_err(|_| {
                        AppError::from_code(
                            ErrorCode::GitAuthFailed,
                            Some(host_id.to_owned()),
                            None,
                        )
                    })?;
                    if !push_out.status.success() {
                        return Err(AppError::from_code(
                            ErrorCode::GitAuthFailed,
                            Some(host_id.to_owned()),
                            None,
                        ));
                    }
                }
            }

            let mut deploy_output = None;
            if let Some(deploy_cmd) = deploy_cmd_opt {
                match run_deploy_command(
                    &repo_path,
                    &deploy_cmd,
                    redactor,
                    Some(host_id),
                    deploy_log_tx.as_ref(),
                )
                .await
                {
                    Ok(out) => {
                        deploy_output = Some(out);
                    }
                    Err((out, mut deploy_err)) => {
                        redact_disposal_app_error(&mut deploy_err, redactor);
                        return Ok(DisposalExecutionOutcome {
                            policy,
                            mark_completed: false,
                            pr_url: None,
                            compare_url: None,
                            conflict_files: Vec::new(),
                            deploy_output: if out.is_empty() { None } else { Some(out) },
                            error: Some(deploy_err),
                        });
                    }
                }
            }

            purge_task_checkpoint_namespace(git_bin, &worktree_path, &task.task_id).await;

            Ok(DisposalExecutionOutcome {
                policy,
                mark_completed: true,
                pr_url: None,
                compare_url: None,
                conflict_files: Vec::new(),
                deploy_output,
                error: None,
            })
        }
    }
}
