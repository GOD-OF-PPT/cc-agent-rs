//! Host Project Registry, Path Normalization (`D2-08`), Git Preflight/Init,
//! Streaming Remote `git clone --progress` with Atomic Cancel Cleanup, and
//! Project Settings Controller (`S-08` / `UC-03` / `B-02`).

use cc_crypto::SecretRedactor;
use cc_db::{CommitOutcome, HostMutation, HostStore, NewHostEvent};
use cc_protocol::{
    AppError, ClientCommand, ClientCommandEnvelope, DomainEvent, ErrorCode, EventEnvelope,
    ProjectPathPreflight, ProjectSummary, RecoveryAction,
};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::{Mutex, broadcast, watch};
use uuid::Uuid;

const PREFLIGHT_GIT_TIMEOUT: Duration = Duration::from_secs(2);
const CANCEL_CLEANUP_WAIT_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_URL_LEN: usize = 1024;
const MAX_CONCURRENT_MIN: u32 = 1;
const MAX_CONCURRENT_MAX: u32 = 16;

/// Runtime configuration for `ProjectManager`.
#[derive(Debug, Clone)]
pub struct ProjectManagerConfig {
    pub home_dir: Option<PathBuf>,
    pub managed_clone_root_override: Option<PathBuf>,
    pub git_bin: PathBuf,
    /// Strictly `false` in production (`S-08` §三/§五: rejects `file://` and local paths).
    /// Set to `true` ONLY in isolated Rust integration tests driving real `git clone --progress`
    /// against local bare repositories without network access (`S-08` §6.2).
    pub allow_local_bare_urls_for_testing: bool,
}

impl Default for ProjectManagerConfig {
    fn default() -> Self {
        Self {
            home_dir: std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .map(PathBuf::from),
            managed_clone_root_override: None,
            git_bin: PathBuf::from("git"),
            allow_local_bare_urls_for_testing: false,
        }
    }
}

impl ProjectManagerConfig {
    pub fn for_testing(home_dir: PathBuf, managed_clone_root: PathBuf) -> Self {
        Self {
            home_dir: Some(home_dir),
            managed_clone_root_override: Some(managed_clone_root),
            git_bin: PathBuf::from("git"),
            allow_local_bare_urls_for_testing: true,
        }
    }

    pub fn with_git_bin(mut self, git_bin: PathBuf) -> Self {
        self.git_bin = git_bin;
        self
    }
}

/// Result of handling an `S-08` `ClientCommand` in `ProjectManager`.
#[derive(Debug, Clone, PartialEq)]
pub enum ProjectCommandOutcome {
    ProjectRegistered {
        project: ProjectSummary,
        event_seq: u64,
    },
    ProjectUpdated {
        project: ProjectSummary,
        event_seq: u64,
    },
    CloneStarted {
        clone_job_id: String,
        target_path: String,
        event_seq: u64,
    },
    CloneCancelled {
        clone_job_id: String,
        cleaned_up: bool,
    },
    DuplicateIgnored {
        result_seq: u64,
    },
}

struct ActiveCloneHandle {
    normalized_target_path: String,
    cancel_tx: watch::Sender<bool>,
    done_rx: watch::Receiver<Option<Result<(), AppError>>>,
}

fn invalid_config_err(host_id: Option<&str>, summary: impl Into<String>) -> AppError {
    AppError {
        code: ErrorCode::InvalidProjectConfig,
        host_id: host_id.map(str::to_owned),
        harness: None,
        summary: summary.into(),
        recovery: RecoveryAction {
            kind: "edit_project_config".to_owned(),
            label: "检查项目配置".to_owned(),
        },
    }
}

fn is_windows_drive_prefix(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 2
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b.len() == 2 || b[2] == b'\\' || b[2] == b'/')
}

fn is_windows_style_path(s: &str) -> bool {
    s.starts_with(r"\\?\")
        || s.starts_with(r"\\")
        || is_windows_drive_prefix(s)
}

/// Cross-platform pure-Rust normalizer for Windows verbatim UNC (`\\?\UNC\...`), Windows
/// verbatim drive (`\\?\c:\...`), mixed Windows separators, and Unix trailing slashes (`D2-08`).
pub fn simplify_verbatim_and_drive_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    // 1. Windows verbatim UNC: `\\?\UNC\server\share\...` (case-insensitive UNC) -> `\\server\share\...`
    if let Some(rest) = trimmed.strip_prefix(r"\\?\") {
        let lower_prefix: String = rest.chars().take(4).collect::<String>().to_ascii_lowercase();
        if lower_prefix == "unc\\" || lower_prefix == "unc/" {
            let unc_body = &rest[4..];
            return normalize_windows_unc_body(unc_body);
        }
        if is_windows_drive_prefix(rest) {
            return normalize_windows_drive_path(rest);
        }
    }

    // 2. Plain Windows UNC: `\\server\share\...`
    if let Some(unc_body) = trimmed.strip_prefix(r"\\") {
        return normalize_windows_unc_body(unc_body);
    }

    // 3. Plain Windows drive path: `c:/Users/dev/repo/` -> `C:\Users\dev\repo`
    if is_windows_drive_prefix(trimmed) {
        return normalize_windows_drive_path(trimmed);
    }

    // 4. Unix path: collapse duplicate `/` and strip trailing `/` (preserve root `/`)
    let mut out = String::with_capacity(trimmed.len());
    let mut prev_slash = false;
    for ch in trimmed.chars() {
        if ch == '/' {
            if !prev_slash {
                out.push('/');
                prev_slash = true;
            }
        } else {
            out.push(ch);
            prev_slash = false;
        }
    }
    while out.len() > 1 && out.ends_with('/') {
        out.pop();
    }
    out
}

fn normalize_windows_unc_body(body: &str) -> String {
    let parts: Vec<&str> = body
        .split(['\\', '/'])
        .filter(|seg| !seg.is_empty())
        .collect();
    if parts.is_empty() {
        return r"\\".to_owned();
    }
    format!(r"\\{}", parts.join(r"\"))
}

fn normalize_windows_drive_path(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let drive = (bytes[0] as char).to_ascii_uppercase();
    let tail = &raw[2..];
    let parts: Vec<&str> = tail
        .split(['\\', '/'])
        .filter(|seg| !seg.is_empty())
        .collect();
    if parts.is_empty() {
        format!(r"{drive}:\")
    } else {
        format!(r"{drive}:\{}", parts.join(r"\"))
    }
}

fn expand_tilde(raw: &str, home_dir: Option<&Path>) -> PathBuf {
    if raw == "~"
        && let Some(home) = home_dir
    {
        return home.to_path_buf();
    }
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix(r"~\"))
        && let Some(home) = home_dir
    {
        return home.join(rest);
    }
    PathBuf::from(raw)
}

fn canonicalize_with_existing_ancestor(path: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return dunce::simplified(&canon).to_path_buf();
    }
    // Walk upwards until an existing ancestor is found so symlinks like `/var` -> `/private/var`
    // are still normalized even when the target leaf directory does not yet exist.
    let mut missing_tail: Vec<std::ffi::OsString> = Vec::new();
    let mut cursor = path;
    while let Some(parent) = cursor.parent() {
        if let Some(name) = cursor.file_name() {
            missing_tail.push(name.to_os_string());
        }
        if let Ok(canon_parent) = std::fs::canonicalize(parent) {
            let mut result = dunce::simplified(&canon_parent).to_path_buf();
            for seg in missing_tail.into_iter().rev() {
                result.push(seg);
            }
            return result;
        }
        if parent == cursor {
            break;
        }
        cursor = parent;
    }
    dunce::simplified(path).to_path_buf()
}

/// Normalizes a Host repository path across macOS symlinks and Windows `\\?\` UNC / drive casing (`D2-08`).
pub fn normalize_repo_path(
    raw: &str,
    home_dir: Option<&Path>,
    host_id: Option<&str>,
) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c == '\0' || c.is_control()) {
        return Err(invalid_config_err(
            host_id,
            "项目路径不能为空且不可包含控制字符",
        ));
    }

    // On Unix hosts, preserve pure cross-platform normalization for Windows-formatted paths
    // (such as `\\?\c:\Users\...` or `\\?\UNC\...`) without prepending Unix cwd.
    #[cfg(not(windows))]
    if is_windows_style_path(trimmed) {
        return Ok(simplify_verbatim_and_drive_path(trimmed));
    }

    let expanded = expand_tilde(trimmed, home_dir);
    let canonical = canonicalize_with_existing_ancestor(&expanded);
    Ok(simplify_verbatim_and_drive_path(
        &canonical.to_string_lossy(),
    ))
}

/// Validates a remote Git URL against scheme allowlist & option-injection attacks (`S-08` §三/§五/§6.2).
pub fn validate_clone_repo_url(
    raw: &str,
    allow_local_for_testing: bool,
    host_id: Option<&str>,
) -> Result<String, AppError> {
    let trimmed = raw.trim();
    let reject = || {
        AppError::from_code(
            ErrorCode::ProjectCloneInvalidUrl,
            host_id.map(str::to_owned),
            None,
        )
    };

    if trimmed.is_empty()
        || trimmed.len() > MAX_URL_LEN
        || trimmed.starts_with('-')
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(reject());
    }

    if allow_local_for_testing {
        if let Some(rest) = trimmed.strip_prefix("file://") {
            if !rest.is_empty() && !rest.starts_with('-') {
                return Ok(trimmed.to_owned());
            }
            return Err(reject());
        }
        if Path::new(trimmed).exists() {
            return Ok(trimmed.to_owned());
        }
    }

    if let Some(rest) = trimmed.strip_prefix("https://") {
        let Some((authority, path)) = rest.split_once('/') else {
            return Err(reject());
        };
        let host = authority
            .split('@')
            .next_back()
            .unwrap_or("")
            .split(':')
            .next()
            .unwrap_or("");
        if host.is_empty() || host.starts_with('-') || path.is_empty() || path.starts_with('-') {
            return Err(reject());
        }
        return Ok(trimmed.to_owned());
    }

    if let Some(rest) = trimmed.strip_prefix("ssh://") {
        let Some((authority, path)) = rest.split_once('/') else {
            return Err(reject());
        };
        let host = authority
            .split('@')
            .next_back()
            .unwrap_or("")
            .split(':')
            .next()
            .unwrap_or("");
        if host.is_empty() || host.starts_with('-') || path.is_empty() || path.starts_with('-') {
            return Err(reject());
        }
        return Ok(trimmed.to_owned());
    }

    if let Some(rest) = trimmed.strip_prefix("git@") {
        let Some((host, path)) = rest.split_once(':') else {
            return Err(reject());
        };
        if host.is_empty()
            || host.starts_with('-')
            || !host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
            || path.is_empty()
            || path.starts_with('-')
            || path.starts_with('/')
        {
            return Err(reject());
        }
        return Ok(trimmed.to_owned());
    }

    Err(reject())
}

/// Derives and validates a single path-traversal-free directory name inside `managed_clone_root`.
pub fn derive_target_dir_name(
    repo_url: &str,
    explicit: Option<&str>,
    host_id: Option<&str>,
) -> Result<String, AppError> {
    let candidate = if let Some(raw) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        raw.to_owned()
    } else {
        let without_query = repo_url.split(['?', '#']).next().unwrap_or(repo_url);
        let trimmed = without_query.trim_end_matches(['/', '\\']);
        let last_seg = trimmed
            .rsplit(['/', '\\', ':'])
            .next()
            .unwrap_or("repository");
        let stripped = last_seg.strip_suffix(".git").unwrap_or(last_seg);
        stripped.trim().to_owned()
    };

    if candidate.is_empty()
        || candidate.len() > 128
        || candidate == "."
        || candidate == ".."
        || candidate.starts_with('-')
        || candidate.contains(['/', '\\', ':', '\0'])
        || candidate.chars().any(char::is_control)
    {
        return Err(invalid_config_err(
            host_id,
            "目标目录名仅允许单层目录名，不可包含路径分隔符或特殊字符",
        ));
    }

    let mut comps = Path::new(&candidate).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => Ok(candidate),
        _ => Err(invalid_config_err(
            host_id,
            "目标目录名仅允许单层合法文件夹名",
        )),
    }
}

/// Extracts `owner/repo` when a Git remote URL targets `github.com`.
pub fn extract_github_repo_slug(raw_url: &str) -> Option<String> {
    let trimmed = raw_url.trim().trim_end_matches('/');
    let after_host = if let Some(rest) = trimmed.strip_prefix("git@github.com:") {
        rest
    } else if let Some(idx) = trimmed.find("github.com/") {
        &trimmed[idx + "github.com/".len()..]
    } else {
        return None;
    };
    let without_query = after_host.split(['?', '#']).next().unwrap_or("");
    let clean = without_query.strip_suffix(".git").unwrap_or(without_query);
    let mut parts = clean.split('/').filter(|s| !s.is_empty());
    let owner = parts.next()?;
    let repo = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    Some(format!("{owner}/{repo}"))
}

/// Layer-0 constitutional destructive/shutdown command guard (`FD-3` §3.1, `S-08` §三 row 6).
pub fn check_layer0_dangerous_command(raw: &str, host_id: Option<&str>) -> Result<(), AppError> {
    let lower = raw.to_ascii_lowercase();
    let normalized_ws: String = lower.split_whitespace().collect::<Vec<_>>().join(" ");
    let dequoted: String = lower
        .chars()
        .filter(|c| !matches!(c, '"' | '\'' | '`'))
        .collect();
    let dequoted_ws: String = dequoted.split_whitespace().collect::<Vec<_>>().join(" ");

    let blocked_direct_substrings = [
        "diskutil erasedisk",
        "diskutil partitiondisk",
        "stop-computer",
        "restart-computer",
        "reg delete hklm",
        "reg.exe delete hklm",
        "del /f /s /q c:\\",
        "rd /s /q c:\\",
        "rmdir /s /q c:\\",
        "format c:",
        "cipher /w",
        "bcdedit",
        ":(){",
        "rm --no-preserve-root",
    ];
    if blocked_direct_substrings
        .iter()
        .any(|pat| normalized_ws.contains(pat) || dequoted_ws.contains(pat))
    {
        return Err(AppError::from_code(
            ErrorCode::CommandBlockedByHostGuard,
            host_id.map(str::to_owned),
            None,
        ));
    }

    // Split into shell sub-command segments on `;`, `&`, `|`, `\n`, `(`, `)` and strip quotes
    // inside each token so `sh -c "rm -rf /"`, `bash -lc 'shutdown -h now'`, `rm -rf "/"`,
    // and `pnpm build;shutdown -h now` are all blocked without false-positives across segments.
    for segment in lower.split([';', '&', '|', '\n', '(', ')']) {
        let tokens: Vec<String> = segment
            .split_whitespace()
            .map(|tok| {
                tok.chars()
                    .filter(|c| !matches!(c, '"' | '\'' | '`'))
                    .collect::<String>()
            })
            .filter(|tok| !tok.is_empty())
            .collect();

        for (idx, tok) in tokens.iter().enumerate() {
            let base = tok.rsplit(['/', '\\']).next().unwrap_or(tok.as_str());
            if matches!(
                base,
                "shutdown"
                    | "shutdown.exe"
                    | "reboot"
                    | "poweroff"
                    | "halt"
                    | "fdisk"
                    | "parted"
                    | "diskpart"
                    | "mke2fs"
                    | "logoff"
            ) || base.starts_with("mkfs")
            {
                return Err(AppError::from_code(
                    ErrorCode::CommandBlockedByHostGuard,
                    host_id.map(str::to_owned),
                    None,
                ));
            }

            if matches!(base, "init" | "telinit")
                && tokens
                    .get(idx + 1)
                    .is_some_and(|next| matches!(next.as_str(), "0" | "6"))
            {
                return Err(AppError::from_code(
                    ErrorCode::CommandBlockedByHostGuard,
                    host_id.map(str::to_owned),
                    None,
                ));
            }

            if matches!(tok.as_str(), "-encodedcommand" | "-enc" | "-ec") {
                return Err(AppError::from_code(
                    ErrorCode::CommandBlockedByHostGuard,
                    host_id.map(str::to_owned),
                    None,
                ));
            }

            if base == "dd" && tokens[idx + 1..].iter().any(|t| t.starts_with("if=")) {
                return Err(AppError::from_code(
                    ErrorCode::CommandBlockedByHostGuard,
                    host_id.map(str::to_owned),
                    None,
                ));
            }

            if base == "rm" {
                let mut has_recursive = false;
                let mut targets_root_or_home = false;
                for arg in &tokens[idx + 1..] {
                    if arg.starts_with('-') {
                        if arg.contains('r') || arg.contains('R') || arg == "--recursive" {
                            has_recursive = true;
                        }
                        if arg == "--no-preserve-root" {
                            targets_root_or_home = true;
                        }
                    } else if matches!(
                        arg.as_str(),
                        "/" | "/*" | "~" | "~/" | "$home" | "${home}" | "c:\\" | "c:/"
                    ) {
                        targets_root_or_home = true;
                    }
                }
                if has_recursive && targets_root_or_home {
                    return Err(AppError::from_code(
                        ErrorCode::CommandBlockedByHostGuard,
                        host_id.map(str::to_owned),
                        None,
                    ));
                }
            }
        }
    }

    Ok(())
}

/// Validates a single project `safe_commands` whitelist prefix (`S-08` §三 row 6 & `FD-3` §3.1).
pub fn validate_safe_command_entry(raw: &str, host_id: Option<&str>) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 256
        || trimmed.chars().any(|c| c == '\0' || c.is_control())
    {
        return Err(invalid_config_err(
            host_id,
            "安全命令白名单项不能为空且不可包含控制字符",
        ));
    }

    check_layer0_dangerous_command(trimmed, host_id)?;

    let forbidden_meta = ["&&", "||", ";", "|", "$(", "`", "<(", ">(", ">", "<"];
    if forbidden_meta.iter().any(|op| trimmed.contains(op)) {
        return Err(invalid_config_err(
            host_id,
            "安全命令白名单仅允许单条原子命令前缀，不可包含管道、重定向或命令替换语法",
        ));
    }

    let first_tok = trimmed
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(first_tok.as_str(), "eval" | "exec") {
        return Err(invalid_config_err(
            host_id,
            "安全命令白名单禁止登记 eval / exec 动态求值包装",
        ));
    }

    Ok(trimmed.to_owned())
}

/// Validates optional `deploy_command` against control chars and Layer-0 guard.
pub fn validate_deploy_command(raw: &str, host_id: Option<&str>) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.len() > 512 || trimmed.chars().any(|c| c == '\0' || c.is_control()) {
        return Err(invalid_config_err(
            host_id,
            "部署命令长度超限或包含非法控制字符",
        ));
    }
    check_layer0_dangerous_command(trimmed, host_id)?;
    Ok(trimmed.to_owned())
}

fn validate_branch_name(raw: &str, host_id: Option<&str>) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 128
        || trimmed.starts_with('-')
        || trimmed.contains("..")
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(invalid_config_err(
            host_id,
            "默认分支名称格式无效，不可包含空格或 ..",
        ));
    }
    Ok(trimmed.to_owned())
}

fn parse_git_progress_line(line: &str) -> Option<(String, Option<u8>)> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let phase = if trimmed.contains("Counting objects") {
        "正在清点对象"
    } else if trimmed.contains("Compressing objects") {
        "正在压缩对象"
    } else if trimmed.contains("Receiving objects") {
        "接收对象"
    } else if trimmed.contains("Resolving deltas") {
        "解析增量"
    } else if trimmed.contains("Updating files") {
        "检出文件"
    } else if trimmed.contains("Cloning into") {
        "正在初始化克隆"
    } else {
        return None;
    };

    let percent = extract_percent(trimmed);
    Some((phase.to_owned(), percent))
}

fn extract_percent(line: &str) -> Option<u8> {
    let pct_idx = line.find('%')?;
    let prefix = line[..pct_idx].trim_end();
    let digits: String = prefix
        .chars()
        .rev()
        .take_while(char::is_ascii_digit)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    if digits.is_empty() {
        return None;
    }
    digits.parse::<u8>().ok().map(|v| v.min(99))
}

fn classify_git_clone_error(stderr: &str, host_id: &str) -> AppError {
    let lower = stderr.to_ascii_lowercase();
    let is_auth = [
        "permission denied",
        "authentication failed",
        "could not read username",
        "could not read password",
        "terminal prompts disabled",
        "host key verification failed",
        "http basic: access denied",
        "returned error: 401",
        "returned error: 403",
        "invalid username or password",
        "could not read from remote repository",
        "publickey",
    ]
    .iter()
    .any(|kw| lower.contains(kw));

    if is_auth {
        AppError::from_code(ErrorCode::GitAuthFailed, Some(host_id.to_owned()), None)
    } else {
        AppError::from_code(
            ErrorCode::ProjectCloneFailed,
            Some(host_id.to_owned()),
            None,
        )
    }
}

fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Host-side coordinator for `S-08` Project registration, remote streaming clone/cancel & settings.
pub struct ProjectManager<S: HostStore> {
    host_id: String,
    store: Arc<S>,
    config: ProjectManagerConfig,
    redactor: Arc<SecretRedactor>,
    register_lock: Arc<Mutex<()>>,
    active_clones: Arc<Mutex<HashMap<String, ActiveCloneHandle>>>,
    broadcast_tx: broadcast::Sender<EventEnvelope>,
}

impl<S: HostStore> ProjectManager<S> {
    pub fn new(host_id: impl Into<String>, store: Arc<S>, config: ProjectManagerConfig) -> Self {
        let (broadcast_tx, _) = broadcast::channel(256);
        Self {
            host_id: host_id.into(),
            store,
            config,
            redactor: Arc::new(SecretRedactor::new()),
            register_lock: Arc::new(Mutex::new(())),
            active_clones: Arc::new(Mutex::new(HashMap::new())),
            broadcast_tx,
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<EventEnvelope> {
        self.broadcast_tx.subscribe()
    }

    pub async fn list_projects(&self) -> Result<Vec<ProjectSummary>, AppError> {
        self.store
            .list_projects()
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))
    }

    /// Read-only `200 ms` path normalization & Git repository preflight (`S-08` §三 row 2 & §五).
    pub async fn preflight_project_path(
        &self,
        raw_path: &str,
    ) -> Result<ProjectPathPreflight, AppError> {
        let normalized = normalize_repo_path(
            raw_path,
            self.config.home_dir.as_deref(),
            Some(&self.host_id),
        )?;

        let path_ref = Path::new(&normalized);
        let exists = tokio::fs::metadata(path_ref)
            .await
            .is_ok_and(|m| m.is_dir());

        // Check `.git` directly inside `normalized` so a non-git subfolder inside a parent repo
        // is never misidentified as already initialized (`S-08` §一 & §三).
        let is_git_repo = if exists {
            tokio::fs::metadata(path_ref.join(".git")).await.is_ok()
        } else {
            false
        };

        let detected_branch = if is_git_repo {
            self.detect_git_branch(path_ref).await
        } else {
            None
        };

        let existing_project_id = self
            .store
            .find_project_by_repo_path(&normalized)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
            .map(|p| p.project_id);

        let suggested_name = path_ref
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .map(|s| self.redactor.redact(s));

        Ok(ProjectPathPreflight {
            normalized_path: self.redactor.redact(&normalized),
            exists,
            is_git_repo,
            detected_branch: detected_branch.map(|b| self.redactor.redact(&b)),
            existing_project_id,
            suggested_name,
        })
    }

    pub async fn handle_command(
        &self,
        env: ClientCommandEnvelope,
        now_ms: i64,
    ) -> Result<ProjectCommandOutcome, AppError> {
        match env.command {
            ClientCommand::RegisterProject {
                repo_path,
                name,
                default_branch,
                init_if_missing,
            } => {
                self.handle_register_project(
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    repo_path,
                    name,
                    default_branch,
                    init_if_missing,
                    now_ms,
                )
                .await
            }
            ClientCommand::CloneProject {
                repo_url,
                target_dir_name,
            } => {
                self.handle_clone_project(
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    repo_url,
                    target_dir_name,
                    now_ms,
                )
                .await
            }
            ClientCommand::CancelCloneProject { clone_job_id } => {
                self.handle_cancel_clone_project(clone_job_id).await
            }
            ClientCommand::UpdateProjectSettings {
                project_id,
                default_branch,
                safe_commands,
                deploy_command,
                max_concurrent,
            } => {
                self.handle_update_project_settings(
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    project_id,
                    default_branch,
                    safe_commands,
                    deploy_command,
                    max_concurrent,
                    now_ms,
                )
                .await
            }
            _ => Err(AppError::from_code(
                ErrorCode::InternalError,
                Some(self.host_id.clone()),
                None,
            )),
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn handle_register_project(
        &self,
        client_cmd_id: Uuid,
        client_pubkey_hex: &str,
        repo_path: String,
        name: Option<String>,
        default_branch: Option<String>,
        init_if_missing: bool,
        now_ms: i64,
    ) -> Result<ProjectCommandOutcome, AppError> {
        if let Some(result_seq) = self
            .store
            .find_dedup_seq(client_cmd_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            return Ok(ProjectCommandOutcome::DuplicateIgnored { result_seq });
        }

        let _guard = self.register_lock.lock().await;
        if let Some(result_seq) = self
            .store
            .find_dedup_seq(client_cmd_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            return Ok(ProjectCommandOutcome::DuplicateIgnored { result_seq });
        }

        let normalized = normalize_repo_path(
            &repo_path,
            self.config.home_dir.as_deref(),
            Some(&self.host_id),
        )?;
        let path_ref = Path::new(&normalized);

        let is_dir = tokio::fs::metadata(path_ref)
            .await
            .is_ok_and(|m| m.is_dir());
        if !is_dir {
            return Err(invalid_config_err(
                Some(&self.host_id),
                "目标目录在宿主机上不存在或不是文件夹，请检查路径",
            ));
        }

        if self
            .store
            .find_project_by_repo_path(&normalized)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
            .is_some()
            || self
                .active_clones
                .lock()
                .await
                .values()
                .any(|h| h.normalized_target_path == normalized)
        {
            return Err(AppError::from_code(
                ErrorCode::ProjectPathAlreadyExists,
                Some(self.host_id.clone()),
                None,
            ));
        }

        let has_dot_git = tokio::fs::metadata(path_ref.join(".git")).await.is_ok();
        let explicit_branch = match default_branch {
            Some(ref b) if !b.trim().is_empty() => {
                Some(validate_branch_name(b, Some(&self.host_id))?)
            }
            _ => None,
        };

        if !has_dot_git {
            if !init_if_missing {
                return Err(AppError::from_code(
                    ErrorCode::ProjectPathNotGitRepo,
                    Some(self.host_id.clone()),
                    None,
                ));
            }
            let init_branch = explicit_branch.as_deref().unwrap_or("main");
            self.run_git_init(path_ref, init_branch).await?;
        }

        let resolved_branch = match explicit_branch {
            Some(b) => b,
            None => self
                .detect_git_branch(path_ref)
                .await
                .unwrap_or_else(|| "main".to_owned()),
        };

        let github_repo = self
            .detect_origin_url(path_ref)
            .await
            .and_then(|u| extract_github_repo_slug(&u));

        let resolved_name = name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| {
                path_ref
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| "project".to_owned());

        let project_id = format!("proj-{}", Uuid::now_v7().simple());
        let mut summary = ProjectSummary {
            project_id: project_id.clone(),
            name: resolved_name,
            repo_path: normalized,
            github_repo,
            default_branch: resolved_branch,
            safe_commands: Vec::new(),
            deploy_command: None,
            max_concurrent: 3,
            created_at_ms: now_ms,
        };
        self.redact_project_summary(&mut summary);

        let outcome = self
            .store
            .commit_idempotent(
                client_cmd_id,
                client_pubkey_hex,
                HostMutation::RegisterProject {
                    project_id: summary.project_id.clone(),
                    name: summary.name.clone(),
                    repo_path: summary.repo_path.clone(),
                    github_repo: summary.github_repo.clone(),
                    default_branch: summary.default_branch.clone(),
                    created_at_ms: summary.created_at_ms,
                    event: DomainEvent::ProjectRegistered {
                        project: summary.clone(),
                    },
                },
            )
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;

        match outcome {
            CommitOutcome::Applied { envelope } => {
                let seq = envelope.event_seq;
                let _ = self.broadcast_tx.send(*envelope);
                Ok(ProjectCommandOutcome::ProjectRegistered {
                    project: summary,
                    event_seq: seq,
                })
            }
            CommitOutcome::Duplicate { result_seq } => {
                Ok(ProjectCommandOutcome::DuplicateIgnored { result_seq })
            }
        }
    }

    async fn handle_clone_project(
        &self,
        client_cmd_id: Uuid,
        client_pubkey_hex: &str,
        repo_url: String,
        target_dir_name: Option<String>,
        now_ms: i64,
    ) -> Result<ProjectCommandOutcome, AppError> {
        if let Some(result_seq) = self
            .store
            .find_dedup_seq(client_cmd_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            return Ok(ProjectCommandOutcome::DuplicateIgnored { result_seq });
        }

        // Serialize clone slot reservation & DB dedup with `register_lock` to eliminate
        // concurrent `CloneProject` TOCTOU races targeting the same directory (`S-08` §4.2).
        let _guard = self.register_lock.lock().await;
        if let Some(result_seq) = self
            .store
            .find_dedup_seq(client_cmd_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            return Ok(ProjectCommandOutcome::DuplicateIgnored { result_seq });
        }

        let validated_url = validate_clone_repo_url(
            &repo_url,
            self.config.allow_local_bare_urls_for_testing,
            Some(&self.host_id),
        )?;
        let dir_name =
            derive_target_dir_name(&validated_url, target_dir_name.as_deref(), Some(&self.host_id))?;

        let raw_clone_root = match &self.config.managed_clone_root_override {
            Some(p) => p.to_string_lossy().into_owned(),
            None => self
                .store
                .get_managed_clone_root()
                .await
                .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?,
        };
        let clone_root_expanded = expand_tilde(&raw_clone_root, self.config.home_dir.as_deref());
        tokio::fs::create_dir_all(&clone_root_expanded)
            .await
            .map_err(|_| {
                invalid_config_err(
                    Some(&self.host_id),
                    "无法创建宿主机托管克隆根目录，请检查磁盘权限",
                )
            })?;

        let target_path = clone_root_expanded.join(&dir_name);
        let normalized_target = normalize_repo_path(
            &target_path.to_string_lossy(),
            self.config.home_dir.as_deref(),
            Some(&self.host_id),
        )?;

        if self
            .store
            .find_project_by_repo_path(&normalized_target)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
            .is_some()
        {
            return Err(AppError::from_code(
                ErrorCode::ProjectPathAlreadyExists,
                Some(self.host_id.clone()),
                None,
            ));
        }

        // Prevent concurrent clones targeting the same directory
        {
            let clones = self.active_clones.lock().await;
            if clones
                .values()
                .any(|h| h.normalized_target_path == normalized_target)
            {
                return Err(AppError::from_code(
                    ErrorCode::ProjectPathAlreadyExists,
                    Some(self.host_id.clone()),
                    None,
                ));
            }
        }

        if tokio::fs::metadata(&target_path).await.is_ok() {
            let mut entries = tokio::fs::read_dir(&target_path).await.map_err(|_| {
                invalid_config_err(Some(&self.host_id), "托管克隆目标目录不可读")
            })?;
            if entries.next_entry().await.ok().flatten().is_some() {
                return Err(invalid_config_err(
                    Some(&self.host_id),
                    "托管克隆目标目录已存在非空文件，请更换目标目录名或使用本地目录注册",
                ));
            }
        }

        let clone_job_id = format!("clone-{}", client_cmd_id.simple());
        let safe_repo_url = self.redactor.redact(&validated_url);

        let initial_event = DomainEvent::ProjectCloneProgress {
            clone_job_id: clone_job_id.clone(),
            repo_url: safe_repo_url.clone(),
            phase: "正在准备克隆目录".to_owned(),
            percent: Some(0),
            finished_project_id: None,
            error: None,
        };

        let outcome = self
            .store
            .commit_idempotent(
                client_cmd_id,
                client_pubkey_hex,
                HostMutation::AppendEvent {
                    project_id: None,
                    task_id: None,
                    session_id: None,
                    ts_ms: now_ms,
                    event: initial_event,
                },
            )
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;

        let start_seq = match outcome {
            CommitOutcome::Applied { envelope } => {
                let seq = envelope.event_seq;
                let _ = self.broadcast_tx.send(*envelope);
                seq
            }
            CommitOutcome::Duplicate { result_seq } => {
                return Ok(ProjectCommandOutcome::DuplicateIgnored { result_seq });
            }
        };

        let (cancel_tx, cancel_rx) = watch::channel(false);
        let (done_tx, done_rx) = watch::channel(None);
        {
            let mut clones = self.active_clones.lock().await;
            clones.insert(
                clone_job_id.clone(),
                ActiveCloneHandle {
                    normalized_target_path: normalized_target.clone(),
                    cancel_tx,
                    done_rx,
                },
            );
        }
        drop(_guard);

        // Spawn background streaming `git clone --progress` task independent of client disconnect (`S-08` §4.2)
        let host_id = self.host_id.clone();
        let store = Arc::clone(&self.store);
        let redactor = Arc::clone(&self.redactor);
        let active_clones = Arc::clone(&self.active_clones);
        let broadcast_tx = self.broadcast_tx.clone();
        let git_bin = self.config.git_bin.clone();
        let home_dir = self.config.home_dir.clone();
        let client_pubkey = client_pubkey_hex.to_owned();
        let job_id_bg = clone_job_id.clone();
        let target_path_bg = target_path.clone();

        tokio::spawn(async move {
            run_clone_job_task(CloneJobContext {
                host_id,
                store,
                redactor,
                active_clones,
                broadcast_tx,
                git_bin,
                home_dir,
                client_pubkey,
                clone_job_id: job_id_bg,
                validated_url,
                safe_repo_url,
                dir_name,
                target_path: target_path_bg,
                cancel_rx,
                done_tx,
            })
            .await;
        });

        Ok(ProjectCommandOutcome::CloneStarted {
            clone_job_id,
            target_path: self.redactor.redact(&normalized_target),
            event_seq: start_seq,
        })
    }

    async fn handle_cancel_clone_project(
        &self,
        clone_job_id: String,
    ) -> Result<ProjectCommandOutcome, AppError> {
        let maybe_wait = {
            let clones = self.active_clones.lock().await;
            if let Some(handle) = clones.get(&clone_job_id) {
                let _ = handle.cancel_tx.send(true);
                Some((
                    handle.normalized_target_path.clone(),
                    handle.done_rx.clone(),
                ))
            } else {
                None
            }
        };

        let Some((target_path, mut done_rx)) = maybe_wait else {
            return Ok(ProjectCommandOutcome::CloneCancelled {
                clone_job_id,
                cleaned_up: true,
            });
        };

        let wait_res = tokio::time::timeout(CANCEL_CLEANUP_WAIT_TIMEOUT, async move {
            loop {
                if let Some(outcome) = done_rx.borrow().clone() {
                    return Some(outcome);
                }
                if done_rx.changed().await.is_err() {
                    return done_rx.borrow().clone();
                }
            }
        })
        .await;

        match wait_res {
            Ok(Some(Ok(()))) => Ok(ProjectCommandOutcome::CloneCancelled {
                clone_job_id,
                cleaned_up: true,
            }),
            Ok(Some(Err(cleanup_err))) => Err(cleanup_err),
            _ => Err(AppError {
                code: ErrorCode::ProjectCloneFailed,
                host_id: Some(self.host_id.clone()),
                harness: None,
                summary: self.redactor.redact(&format!(
                    "取消并清理克隆目录超时，请手动检查并删除宿主机残留目录：{}",
                    target_path
                )),
                recovery: RecoveryAction {
                    kind: "ack_cleanup_error".to_owned(),
                    label: "关闭提示".to_owned(),
                },
            }),
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn handle_update_project_settings(
        &self,
        client_cmd_id: Uuid,
        client_pubkey_hex: &str,
        project_id: String,
        default_branch: Option<String>,
        safe_commands: Option<Vec<String>>,
        deploy_command: Option<Option<String>>,
        max_concurrent: Option<u32>,
        now_ms: i64,
    ) -> Result<ProjectCommandOutcome, AppError> {
        if let Some(result_seq) = self
            .store
            .find_dedup_seq(client_cmd_id)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
        {
            return Ok(ProjectCommandOutcome::DuplicateIgnored { result_seq });
        }

        let pid = project_id.trim().to_owned();
        if pid.is_empty() {
            return Err(invalid_config_err(
                Some(&self.host_id),
                "项目 ID 不能为空",
            ));
        }

        let validated_branch = match default_branch {
            Some(b) => Some(self.redactor.redact(&validate_branch_name(&b, Some(&self.host_id))?)),
            None => None,
        };

        if let Some(conc) = max_concurrent
            && !(MAX_CONCURRENT_MIN..=MAX_CONCURRENT_MAX).contains(&conc)
        {
            return Err(invalid_config_err(
                Some(&self.host_id),
                "并行任务上限须在 1 到 16 之间",
            ));
        }

        let validated_safe = match safe_commands {
            Some(list) => {
                let mut deduped = Vec::with_capacity(list.len());
                for item in list {
                    let clean = validate_safe_command_entry(&item, Some(&self.host_id))?;
                    let scrubbed = self.redactor.redact(&clean);
                    if !deduped.contains(&scrubbed) {
                        deduped.push(scrubbed);
                    }
                }
                Some(deduped)
            }
            None => None,
        };

        let validated_deploy = match deploy_command {
            None => None,
            Some(None) => Some(None),
            Some(Some(cmd)) => {
                if cmd.trim().is_empty() {
                    Some(None)
                } else {
                    let clean = validate_deploy_command(&cmd, Some(&self.host_id))?;
                    Some(Some(self.redactor.redact(&clean)))
                }
            }
        };

        let outcome = self
            .store
            .commit_idempotent(
                client_cmd_id,
                client_pubkey_hex,
                HostMutation::UpdateProjectSettings {
                    project_id: pid,
                    default_branch: validated_branch,
                    safe_commands: validated_safe,
                    deploy_command: validated_deploy,
                    max_concurrent,
                    updated_at_ms: now_ms,
                },
            )
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;

        match outcome {
            CommitOutcome::Applied { envelope } => {
                let seq = envelope.event_seq;
                let updated = match &envelope.event {
                    DomainEvent::ProjectUpdated { project } => project.clone(),
                    _ => {
                        return Err(AppError::from_code(
                            ErrorCode::InternalError,
                            Some(self.host_id.clone()),
                            None,
                        ));
                    }
                };
                let _ = self.broadcast_tx.send(*envelope);
                Ok(ProjectCommandOutcome::ProjectUpdated {
                    project: updated,
                    event_seq: seq,
                })
            }
            CommitOutcome::Duplicate { result_seq } => {
                Ok(ProjectCommandOutcome::DuplicateIgnored { result_seq })
            }
        }
    }

    fn redact_project_summary(&self, project: &mut ProjectSummary) {
        project.project_id = self.redactor.redact(&project.project_id);
        project.name = self.redactor.redact(&project.name);
        project.repo_path = self.redactor.redact(&project.repo_path);
        if let Some(gh) = &mut project.github_repo {
            *gh = self.redactor.redact(gh);
        }
        project.default_branch = self.redactor.redact(&project.default_branch);
        for cmd in &mut project.safe_commands {
            *cmd = self.redactor.redact(cmd);
        }
        if let Some(deploy) = &mut project.deploy_command {
            *deploy = self.redactor.redact(deploy);
        }
    }

    async fn run_git_init(&self, dir: &Path, initial_branch: &str) -> Result<(), AppError> {
        let mut cmd = Command::new(&self.config.git_bin);
        cmd.arg("-C")
            .arg(dir)
            .args(["init", "-b", initial_branch])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("GIT_TERMINAL_PROMPT", "0")
            .kill_on_drop(true);

        if let Ok(out) = cmd.output().await
            && out.status.success()
        {
            return Ok(());
        }

        // Fallback for older Git builds lacking `git init -b`
        let mut fallback = Command::new(&self.config.git_bin);
        fallback
            .arg("-C")
            .arg(dir)
            .arg("init")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("GIT_TERMINAL_PROMPT", "0")
            .kill_on_drop(true);

        let out = fallback.output().await.map_err(|_| {
            invalid_config_err(
                Some(&self.host_id),
                "宿主机无法执行 git init，请先在环境体检中确认 Git 已安装",
            )
        })?;
        if !out.status.success() {
            return Err(invalid_config_err(
                Some(&self.host_id),
                "在目标目录执行 git init 失败，请确认目录可写",
            ));
        }

        let _ = Command::new(&self.config.git_bin)
            .arg("-C")
            .arg(dir)
            .args([
                "symbolic-ref",
                "HEAD",
                &format!("refs/heads/{initial_branch}"),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .env("GIT_TERMINAL_PROMPT", "0")
            .status()
            .await;

        Ok(())
    }

    async fn detect_git_branch(&self, dir: &Path) -> Option<String> {
        detect_git_branch_with_bin(&self.config.git_bin, dir).await
    }

    async fn detect_origin_url(&self, dir: &Path) -> Option<String> {
        detect_origin_url_with_bin(&self.config.git_bin, dir).await
    }
}

async fn detect_git_branch_with_bin(git_bin: &Path, dir: &Path) -> Option<String> {
    let fut = async {
        let out = Command::new(git_bin)
            .arg("-C")
            .arg(dir)
            .args(["symbolic-ref", "--short", "HEAD"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .env("GIT_TERMINAL_PROMPT", "0")
            .kill_on_drop(true)
            .output()
            .await
            .ok()?;
        if out.status.success() {
            let branch = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            if !branch.is_empty() {
                return Some(branch);
            }
        }
        let rev = Command::new(git_bin)
            .arg("-C")
            .arg(dir)
            .args(["rev-parse", "--abbrev-ref", "HEAD"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .env("GIT_TERMINAL_PROMPT", "0")
            .kill_on_drop(true)
            .output()
            .await
            .ok()?;
        if rev.status.success() {
            let branch = String::from_utf8_lossy(&rev.stdout).trim().to_owned();
            if !branch.is_empty() && branch != "HEAD" {
                return Some(branch);
            }
        }
        None
    };
    tokio::time::timeout(PREFLIGHT_GIT_TIMEOUT, fut)
        .await
        .ok()
        .flatten()
}

async fn detect_origin_url_with_bin(git_bin: &Path, dir: &Path) -> Option<String> {
    let fut = async {
        let out = Command::new(git_bin)
            .arg("-C")
            .arg(dir)
            .args(["config", "--get", "remote.origin.url"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .env("GIT_TERMINAL_PROMPT", "0")
            .kill_on_drop(true)
            .output()
            .await
            .ok()?;
        if out.status.success() {
            let url = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            if !url.is_empty() {
                return Some(url);
            }
        }
        None
    };
    tokio::time::timeout(PREFLIGHT_GIT_TIMEOUT, fut)
        .await
        .ok()
        .flatten()
}

struct CloneJobContext<S: HostStore> {
    host_id: String,
    store: Arc<S>,
    redactor: Arc<SecretRedactor>,
    active_clones: Arc<Mutex<HashMap<String, ActiveCloneHandle>>>,
    broadcast_tx: broadcast::Sender<EventEnvelope>,
    git_bin: PathBuf,
    home_dir: Option<PathBuf>,
    client_pubkey: String,
    clone_job_id: String,
    validated_url: String,
    safe_repo_url: String,
    dir_name: String,
    target_path: PathBuf,
    cancel_rx: watch::Receiver<bool>,
    done_tx: watch::Sender<Option<Result<(), AppError>>>,
}

async fn emit_clone_progress<S: HostStore>(
    store: &S,
    broadcast_tx: &broadcast::Sender<EventEnvelope>,
    event: DomainEvent,
    project_id: Option<String>,
) {
    if let Ok(envelopes) = store
        .append_system_events(vec![NewHostEvent {
            project_id,
            task_id: None,
            session_id: None,
            ts_ms: now_epoch_ms(),
            causality_cmd_id: None,
            event,
        }])
        .await
    {
        for env in envelopes {
            let _ = broadcast_tx.send(env);
        }
    }
}

async fn cleanup_partial_dir(path: &Path) -> Result<(), std::io::Error> {
    match tokio::fs::metadata(path).await {
        Ok(_) => tokio::fs::remove_dir_all(path).await,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

async fn finalize_cancelled_clone<S: HostStore>(ctx: &CloneJobContext<S>) {
    match cleanup_partial_dir(&ctx.target_path).await {
        Ok(()) => {
            emit_clone_progress(
                &*ctx.store,
                &ctx.broadcast_tx,
                DomainEvent::ProjectCloneProgress {
                    clone_job_id: ctx.clone_job_id.clone(),
                    repo_url: ctx.safe_repo_url.clone(),
                    phase: "已取消并清理临时目录".to_owned(),
                    percent: None,
                    finished_project_id: None,
                    error: None,
                },
                None,
            )
            .await;
            ctx.active_clones.lock().await.remove(&ctx.clone_job_id);
            let _ = ctx.done_tx.send(Some(Ok(())));
        }
        Err(io_err) => {
            let cleanup_err = AppError {
                code: ErrorCode::ProjectCloneFailed,
                host_id: Some(ctx.host_id.clone()),
                harness: None,
                summary: ctx.redactor.redact(&format!(
                    "已中止克隆进程，但清理残留目录失败（路径：{}，原因：{}），请手动删除该目录",
                    ctx.target_path.to_string_lossy(),
                    io_err
                )),
                recovery: RecoveryAction {
                    kind: "ack_cleanup_error".to_owned(),
                    label: "关闭提示".to_owned(),
                },
            };
            emit_clone_progress(
                &*ctx.store,
                &ctx.broadcast_tx,
                DomainEvent::ProjectCloneProgress {
                    clone_job_id: ctx.clone_job_id.clone(),
                    repo_url: ctx.safe_repo_url.clone(),
                    phase: "取消清理失败".to_owned(),
                    percent: None,
                    finished_project_id: None,
                    error: Some(cleanup_err.clone()),
                },
                None,
            )
            .await;
            ctx.active_clones.lock().await.remove(&ctx.clone_job_id);
            let _ = ctx.done_tx.send(Some(Err(cleanup_err)));
        }
    }
}

async fn run_clone_job_task<S: HostStore>(mut ctx: CloneJobContext<S>) {
    let mut cmd = Command::new(&ctx.git_bin);
    cmd.args(["clone", "--progress", "--"])
        .arg(&ctx.validated_url)
        .arg(&ctx.target_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .env("LC_ALL", "C")
        .kill_on_drop(true);
    if std::env::var_os("GIT_SSH_COMMAND").is_none() {
        cmd.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
    }

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(_) => {
            let _ = cleanup_partial_dir(&ctx.target_path).await;
            emit_clone_progress(
                &*ctx.store,
                &ctx.broadcast_tx,
                DomainEvent::ProjectCloneProgress {
                    clone_job_id: ctx.clone_job_id.clone(),
                    repo_url: ctx.safe_repo_url.clone(),
                    phase: "克隆失败".to_owned(),
                    percent: None,
                    finished_project_id: None,
                    error: Some(AppError::from_code(
                        ErrorCode::ProjectCloneFailed,
                        Some(ctx.host_id.clone()),
                        None,
                    )),
                },
                None,
            )
            .await;
            ctx.active_clones.lock().await.remove(&ctx.clone_job_id);
            let _ = ctx.done_tx.send(Some(Ok(())));
            return;
        }
    };

    let mut stderr = child.stderr.take();
    let mut stderr_accum = String::new();
    let mut line_buf = String::new();
    let mut read_buf = [0u8; 1024];
    let mut last_phase = String::new();
    let mut last_pct: Option<u8> = Some(0);
    let mut cancelled = *ctx.cancel_rx.borrow();

    while !cancelled {
        let Some(ref mut err_pipe) = stderr else {
            break;
        };
        tokio::select! {
            changed = ctx.cancel_rx.changed() => {
                if changed.is_ok() && *ctx.cancel_rx.borrow() {
                    cancelled = true;
                }
            }
            read_res = err_pipe.read(&mut read_buf) => {
                match read_res {
                    Ok(0) => break,
                    Ok(n) => {
                        let chunk = String::from_utf8_lossy(&read_buf[..n]);
                        if stderr_accum.len() < 16_384 {
                            stderr_accum.push_str(&chunk);
                        }
                        line_buf.push_str(&chunk);
                        while let Some(pos) = line_buf.find(['\r', '\n']) {
                            let line = line_buf[..pos].to_owned();
                            line_buf.drain(..=pos);
                            if let Some((phase, pct)) = parse_git_progress_line(&line) {
                                let should_emit = phase != last_phase
                                    || match (last_pct, pct) {
                                        (Some(prev), Some(curr)) => curr >= prev.saturating_add(5),
                                        (None, Some(_)) => true,
                                        _ => false,
                                    };
                                if should_emit {
                                    last_phase = phase.clone();
                                    if pct.is_some() {
                                        last_pct = pct;
                                    }
                                    emit_clone_progress(
                                        &*ctx.store,
                                        &ctx.broadcast_tx,
                                        DomainEvent::ProjectCloneProgress {
                                            clone_job_id: ctx.clone_job_id.clone(),
                                            repo_url: ctx.safe_repo_url.clone(),
                                            phase,
                                            percent: last_pct,
                                            finished_project_id: None,
                                            error: None,
                                        },
                                        None,
                                    )
                                    .await;
                                }
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
        }
    }

    if cancelled {
        let _ = child.kill().await;
        let _ = child.wait().await;
        finalize_cancelled_clone(&ctx).await;
        return;
    }

    let exit_status = tokio::select! {
        changed = ctx.cancel_rx.changed() => {
            if changed.is_ok() && *ctx.cancel_rx.borrow() {
                let _ = child.kill().await;
                let _ = child.wait().await;
                finalize_cancelled_clone(&ctx).await;
                return;
            }
            child.wait().await
        }
        status = child.wait() => status,
    };

    let succeeded = exit_status.is_ok_and(|s| s.success());
    if !succeeded {
        let _ = cleanup_partial_dir(&ctx.target_path).await;
        let scrubbed_err = ctx.redactor.redact(&stderr_accum);
        let app_err = classify_git_clone_error(&scrubbed_err, &ctx.host_id);
        emit_clone_progress(
            &*ctx.store,
            &ctx.broadcast_tx,
            DomainEvent::ProjectCloneProgress {
                clone_job_id: ctx.clone_job_id.clone(),
                repo_url: ctx.safe_repo_url.clone(),
                phase: "克隆失败".to_owned(),
                percent: None,
                finished_project_id: None,
                error: Some(app_err),
            },
            None,
        )
        .await;
        ctx.active_clones.lock().await.remove(&ctx.clone_job_id);
        let _ = ctx.done_tx.send(Some(Ok(())));
        return;
    }

    let normalized_path = normalize_repo_path(
        &ctx.target_path.to_string_lossy(),
        ctx.home_dir.as_deref(),
        Some(&ctx.host_id),
    )
    .unwrap_or_else(|_| ctx.target_path.to_string_lossy().into_owned());

    let default_branch = detect_git_branch_with_bin(&ctx.git_bin, Path::new(&normalized_path))
        .await
        .unwrap_or_else(|| "main".to_owned());
    let github_repo = extract_github_repo_slug(&ctx.safe_repo_url);
    let project_id = format!("proj-{}", Uuid::now_v7().simple());
    let ts_ms = now_epoch_ms();

    let summary = ProjectSummary {
        project_id: project_id.clone(),
        name: ctx.redactor.redact(&ctx.dir_name),
        repo_path: ctx.redactor.redact(&normalized_path),
        github_repo: github_repo.map(|g| ctx.redactor.redact(&g)),
        default_branch: ctx.redactor.redact(&default_branch),
        safe_commands: Vec::new(),
        deploy_command: None,
        max_concurrent: 3,
        created_at_ms: ts_ms,
    };

    match ctx
        .store
        .commit_idempotent(
            Uuid::now_v7(),
            &ctx.client_pubkey,
            HostMutation::RegisterProject {
                project_id: summary.project_id.clone(),
                name: summary.name.clone(),
                repo_path: summary.repo_path.clone(),
                github_repo: summary.github_repo.clone(),
                default_branch: summary.default_branch.clone(),
                created_at_ms: summary.created_at_ms,
                event: DomainEvent::ProjectRegistered {
                    project: summary.clone(),
                },
            },
        )
        .await
    {
        Ok(CommitOutcome::Applied { envelope }) => {
            let _ = ctx.broadcast_tx.send(*envelope);
            emit_clone_progress(
                &*ctx.store,
                &ctx.broadcast_tx,
                DomainEvent::ProjectCloneProgress {
                    clone_job_id: ctx.clone_job_id.clone(),
                    repo_url: ctx.safe_repo_url.clone(),
                    phase: "克隆完成".to_owned(),
                    percent: Some(100),
                    finished_project_id: Some(project_id.clone()),
                    error: None,
                },
                Some(project_id),
            )
            .await;
        }
        Ok(CommitOutcome::Duplicate { .. }) => {}
        Err(db_err) => {
            let app_err = db_err.to_app_error(Some(ctx.host_id.clone()));
            emit_clone_progress(
                &*ctx.store,
                &ctx.broadcast_tx,
                DomainEvent::ProjectCloneProgress {
                    clone_job_id: ctx.clone_job_id.clone(),
                    repo_url: ctx.safe_repo_url.clone(),
                    phase: "克隆完成但项目登记冲突".to_owned(),
                    percent: Some(100),
                    finished_project_id: None,
                    error: Some(app_err),
                },
                None,
            )
            .await;
        }
    }

    ctx.active_clones.lock().await.remove(&ctx.clone_job_id);
    let _ = ctx.done_tx.send(Some(Ok(())));
}
