//! Strictly Read-Only (`O_RDONLY`) Legacy v1 Project Manifest Import Assistant (`S-34` / `UC-03`).
//!
//! Non-Goals & Safety Guarantees (`B-02`, `B-04`, `D2-01`, `CS-10`):
//! - NEVER reads or accesses any legacy v1 source repository; ONLY opens the user-specified
//!   runtime JSON project manifest strictly with `OpenOptions::new().read(true).write(false)`
//!   (`O_RDONLY`) and verifies pre/post `(byte_len, mtime, blake3)` invariance.
//! - NEVER modifies, creates, locks, moves, or deletes anything inside `~/.cc-agent/`.
//! - Uses zero `serde_json::Value` allocations (`CS-10`); typed deserialization silently drops
//!   all unknown legacy fields (`apiKey`, `token`, `postgresUrl`, `cookies`, etc.).
//! - Filters every candidate's `safe_commands` through three defense layers:
//!   1. `SecretRedactor` (any command containing secret-like material is redacted & stripped),
//!   2. Layer-0 `CommandSafetyGuard` + `validate_safe_command_entry` (no destructive commands or
//!      shell metacharacters),
//!   3. Layer-1 `SafeCommandAstEvaluator::evaluate_shell_command` (`auto_allow && risk != High/Critical`).
//! - Persists imported projects atomically and idempotently exclusively into `~/.cc-agent-rs/host.db`.

use crate::external_takeover::{
    TakeoverExternalSessionCtx, list_external_sessions, takeover_external_session,
};
use crate::project_manager::{
    extract_github_repo_slug, normalize_repo_path, validate_safe_command_entry,
};
use cc_adapters::{ExternalSessionScanner, SafeCommandAstEvaluator};
use cc_crypto::SecretRedactor;
use cc_db::{HostStore, ImportV1ProjectsOutcome, V1ProjectImportCommitEntry};
use cc_protocol::{
    AppError, ErrorCode, EventEnvelope, ProjectSummary, RiskLevel, V1ImportCandidateStatus,
    V1ProjectImportCandidate, V1ProjectImportPreview, builtin_project_fallback_chain,
};
use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::fs::OpenOptions;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;
use uuid::Uuid;

/// Hard upper bound (`4 MiB`) on legacy v1 JSON manifest size to prevent unbounded memory growth.
pub const MAX_V1_MANIFEST_BYTES: usize = 4 * 1024 * 1024;
/// Hard upper bound (`32 MiB`) when copying a legacy v1 SQLite database `O_RDONLY` to temp storage.
const MAX_V1_SQLITE_SNAPSHOT_BYTES: u64 = 32 * 1024 * 1024;
/// Maximum recent unlocked local CLI sessions auto-imported into `PausedStandby` tasks on boot.
const MAX_AUTO_BOOTSTRAP_CLI_SESSIONS: usize = 25;

/// Default suggested read-only path for legacy v1 project manifests.
pub const DEFAULT_V1_MANIFEST_PATH: &str = "~/.cc-agent/projects.json";

/// Runtime configuration for `v1_migration` helpers.
#[derive(Debug, Clone)]
pub struct V1MigrationConfig {
    pub home_dir: Option<PathBuf>,
}

impl Default for V1MigrationConfig {
    fn default() -> Self {
        #[cfg(windows)]
        let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
        #[cfg(not(windows))]
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
        Self {
            home_dir: home.map(PathBuf::from),
        }
    }
}

impl V1MigrationConfig {
    pub fn with_home_dir(home_dir: PathBuf) -> Self {
        Self {
            home_dir: Some(home_dir),
        }
    }
}

/// Outcome of executing `ClientCommand::ImportV1Projects` on Host.
#[derive(Debug, Clone, PartialEq)]
pub enum V1ImportExecutionOutcome {
    Applied {
        imported_projects: Vec<ProjectSummary>,
        imported_count: u32,
        skipped_count: u32,
        envelopes: Vec<EventEnvelope>,
    },
    DuplicateIgnored {
        result_seq: u64,
    },
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum RawV1EntryCollection {
    List(Vec<RawV1ProjectEntry>),
    Map(HashMap<String, RawV1ProjectEntry>),
}

impl RawV1EntryCollection {
    fn into_vec(self) -> Vec<RawV1ProjectEntry> {
        match self {
            Self::List(list) => list,
            Self::Map(map) => map
                .into_iter()
                .map(|(k, mut entry)| {
                    if entry.name.as_deref().map(str::trim).unwrap_or("").is_empty()
                        && !k.contains(['/', '\\'])
                    {
                        entry.name = Some(k);
                    }
                    entry
                })
                .collect(),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum RawV1Manifest {
    List(Vec<RawV1ProjectEntry>),
    Wrapper(RawV1ManifestWrapper),
    Single(Box<RawV1ProjectEntry>),
}

impl RawV1Manifest {
    fn into_entries(self) -> Option<Vec<RawV1ProjectEntry>> {
        match self {
            Self::List(list) => Some(list),
            Self::Wrapper(wrapper) => wrapper.into_entries(),
            Self::Single(entry) => {
                if entry
                    .repo_path
                    .as_deref()
                    .map(str::trim)
                    .is_some_and(|s| !s.is_empty())
                {
                    Some(vec![*entry])
                } else {
                    None
                }
            }
        }
    }
}

#[derive(Debug, Deserialize)]
struct RawV1ManifestWrapper {
    #[serde(default)]
    projects: Option<RawV1EntryCollection>,
    #[serde(default)]
    workspaces: Option<RawV1EntryCollection>,
    #[serde(default)]
    repositories: Option<RawV1EntryCollection>,
    #[serde(default)]
    repos: Option<RawV1EntryCollection>,
}

impl RawV1ManifestWrapper {
    fn into_entries(self) -> Option<Vec<RawV1ProjectEntry>> {
        let has_any = self.projects.is_some()
            || self.workspaces.is_some()
            || self.repositories.is_some()
            || self.repos.is_some();
        if !has_any {
            return None;
        }
        let mut out = Vec::new();
        if let Some(c) = self.projects {
            out.extend(c.into_vec());
        }
        if let Some(c) = self.workspaces {
            out.extend(c.into_vec());
        }
        if let Some(c) = self.repositories {
            out.extend(c.into_vec());
        }
        if let Some(c) = self.repos {
            out.extend(c.into_vec());
        }
        Some(out)
    }
}

/// Typed subset of legacy v1 project fields; serde silently ignores all unknown keys
/// (such as legacy API keys, cookies, or database URLs) without storing them in memory (`CS-10`).
#[derive(Debug, Clone, Deserialize)]
struct RawV1ProjectEntry {
    #[serde(default, alias = "title")]
    name: Option<String>,
    #[serde(
        default,
        alias = "repoPath",
        alias = "repo_path",
        alias = "path",
        alias = "dir",
        alias = "directory",
        alias = "cwd",
        alias = "worktree",
        alias = "worktreePath",
        alias = "worktree_path",
        alias = "rootPath",
        alias = "root_path",
        alias = "projectPath",
        alias = "project_path"
    )]
    repo_path: Option<String>,
    #[serde(
        default,
        alias = "defaultBranch",
        alias = "default_branch",
        alias = "branch"
    )]
    default_branch: Option<String>,
    #[serde(
        default,
        alias = "safeCommands",
        alias = "safe_commands",
        alias = "allowedCommands",
        alias = "allowed_commands"
    )]
    safe_commands: Option<Vec<String>>,
    #[serde(default, alias = "githubRepo", alias = "github_repo")]
    github_repo: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ReadOnlySnapshot {
    byte_len: u64,
    modified: Option<SystemTime>,
    blake3_hex: String,
    bytes: Vec<u8>,
}

fn manifest_not_found_err(host_id: &str) -> AppError {
    AppError::from_code(
        ErrorCode::V1ManifestNotFound,
        Some(host_id.to_owned()),
        None,
    )
}

fn manifest_invalid_err(host_id: &str) -> AppError {
    AppError::from_code(
        ErrorCode::V1ManifestInvalid,
        Some(host_id.to_owned()),
        None,
    )
}

fn resolve_manifest_path(raw: &str, home_dir: Option<&Path>) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('-')
        || trimmed.chars().any(|c| c == '\0' || c.is_control())
    {
        return None;
    }
    if trimmed == "~" {
        return home_dir.map(Path::to_path_buf);
    }
    if let Some(rest) = trimmed.strip_prefix("~/").or_else(|| trimmed.strip_prefix(r"~\")) {
        return home_dir.map(|h| h.join(rest));
    }
    Some(PathBuf::from(trimmed))
}

fn read_manifest_readonly(path: &Path, host_id: &str) -> Result<ReadOnlySnapshot, AppError> {
    let file = OpenOptions::new()
        .read(true)
        .write(false)
        .create(false)
        .truncate(false)
        .open(path)
        .map_err(|_| manifest_not_found_err(host_id))?;

    let meta = file.metadata().map_err(|_| manifest_not_found_err(host_id))?;
    if !meta.is_file() {
        return Err(manifest_not_found_err(host_id));
    }
    let byte_len = meta.len();
    if byte_len > MAX_V1_MANIFEST_BYTES as u64 {
        return Err(manifest_invalid_err(host_id));
    }
    let modified = meta.modified().ok();

    let mut bytes = Vec::with_capacity(byte_len.min(MAX_V1_MANIFEST_BYTES as u64) as usize);
    file.take(MAX_V1_MANIFEST_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| manifest_not_found_err(host_id))?;

    if bytes.len() > MAX_V1_MANIFEST_BYTES {
        return Err(manifest_invalid_err(host_id));
    }

    let blake3_hex = blake3::hash(&bytes).to_hex().to_string();
    Ok(ReadOnlySnapshot {
        byte_len: bytes.len() as u64,
        modified,
        blake3_hex,
        bytes,
    })
}

fn verify_readonly_unchanged(path: &Path, before: &ReadOnlySnapshot) -> bool {
    let Ok(file) = OpenOptions::new()
        .read(true)
        .write(false)
        .create(false)
        .truncate(false)
        .open(path)
    else {
        return false;
    };
    let Ok(meta) = file.metadata() else {
        return false;
    };
    if !meta.is_file() || meta.len() != before.byte_len {
        return false;
    }
    if before.modified.is_some() && meta.modified().ok() != before.modified {
        return false;
    }
    let mut after_bytes = Vec::with_capacity(before.byte_len as usize);
    if file
        .take(MAX_V1_MANIFEST_BYTES as u64 + 1)
        .read_to_end(&mut after_bytes)
        .is_err()
    {
        return false;
    }
    blake3::hash(&after_bytes).to_hex().as_str() == before.blake3_hex.as_str()
}

fn sanitize_branch_name(raw: Option<&str>, repo_dir: Option<&Path>, redactor: &SecretRedactor) -> String {
    if let Some(branch) = raw.map(str::trim).filter(|s| !s.is_empty())
        && branch.len() <= 128
        && !branch.starts_with('-')
        && !branch.contains("..")
        && !branch.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return redactor.redact(branch);
    }

    if let Some(dir) = repo_dir {
        let head_path = dir.join(".git").join("HEAD");
        if let Ok(f) = OpenOptions::new().read(true).write(false).open(&head_path) {
            let mut buf = String::new();
            if f.take(256).read_to_string(&mut buf).is_ok()
                && let Some(rest) = buf.trim().strip_prefix("ref: refs/heads/")
                && !rest.is_empty()
                && rest.len() <= 128
                && !rest.starts_with('-')
                && !rest.contains("..")
                && !rest.chars().any(|c| c.is_whitespace() || c.is_control())
            {
                return redactor.redact(rest);
            }
        }
    }

    "main".to_owned()
}

fn derive_project_name(raw_name: Option<&str>, normalized_repo_path: &str, redactor: &SecretRedactor) -> String {
    let candidate = raw_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            Path::new(normalized_repo_path)
                .file_name()
                .map(|s| s.to_string_lossy().trim().to_owned())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| "unnamed-project".to_owned());

    let redacted = redactor.redact(&candidate);
    let trimmed: String = redacted.chars().take(128).collect();
    if trimmed.trim().is_empty() {
        "unnamed-project".to_owned()
    } else {
        trimmed
    }
}

/// Filters candidate `safe_commands` through `SecretRedactor` + Layer-0 `CommandSafetyGuard`
/// (`validate_safe_command_entry`) + Layer-1 `SafeCommandAstEvaluator` (`FD-3` §3.1–§3.2).
///
/// Returns `(allowed_safe_commands, stripped_unsafe_redacted_commands)`.
pub fn filter_v1_safe_commands(
    raw_commands: &[String],
    probe_root: &Path,
    host_id: &str,
    redactor: &SecretRedactor,
) -> (Vec<String>, Vec<String>) {
    let mut allowed = Vec::new();
    let mut stripped = Vec::new();
    let mut seen_allowed = HashSet::new();
    let mut seen_stripped = HashSet::new();

    for raw in raw_commands {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let redacted = redactor.redact(trimmed);
        // 1. Strip any command containing detected secrets/tokens/PEM material.
        if redacted != trimmed {
            if seen_stripped.insert(redacted.clone()) {
                stripped.push(redacted);
            }
            continue;
        }

        // 2. Layer-0 constitutional guard + single-command syntax validation.
        let validated = match validate_safe_command_entry(trimmed, Some(host_id)) {
            Ok(cmd) => cmd,
            Err(_) => {
                if seen_stripped.insert(redacted.clone()) {
                    stripped.push(redacted);
                }
                continue;
            }
        };

        // 3. Layer-1 `SafeCommandAstEvaluator` (27 high-risk families + subshell/redirect guards).
        let verdict = SafeCommandAstEvaluator::evaluate_shell_command(
            &validated,
            probe_root,
            probe_root,
            std::slice::from_ref(&validated),
            &[],
        );
        if verdict.auto_allow
            && verdict.risk != RiskLevel::High
            && verdict.risk != RiskLevel::Critical
        {
            if seen_allowed.insert(validated.clone()) {
                allowed.push(validated);
            }
        } else if seen_stripped.insert(redacted.clone()) {
            stripped.push(redacted);
        }
    }

    (allowed, stripped)
}

fn sanitize_optional_github_repo(raw: Option<&str>, redactor: &SecretRedactor) -> Option<String> {
    let trimmed = raw.map(str::trim).filter(|s| !s.is_empty())?;
    if let Some(slug) = extract_github_repo_slug(trimmed) {
        return Some(redactor.redact(&slug));
    }
    let mut parts = trimmed.split('/').filter(|s| !s.is_empty());
    let owner = parts.next()?;
    let repo = parts.next()?;
    if parts.next().is_some()
        || owner.chars().any(|c| c.is_whitespace() || c.is_control())
        || repo.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    Some(redactor.redact(&format!("{owner}/{repo}")))
}

fn path_contains_cc_agent_internal_dir(path: &Path) -> bool {
    path.components().any(|comp| {
        matches!(
            comp,
            Component::Normal(seg)
                if seg.to_string_lossy().eq_ignore_ascii_case(".cc-agent")
                    || seg.to_string_lossy().eq_ignore_ascii_case(".cc-agent-rs")
        )
    })
}

/// Resolves `candidate` (a Git repo root, subdirectory, or linked Git worktree) to its enclosing
/// main local Git repository root (`O_RDONLY`), excluding `.cc-agent` / `.cc-agent-rs` internal dirs.
pub fn resolve_enclosing_main_git_repo(candidate: &Path) -> Option<PathBuf> {
    let mut current = if candidate.is_file() {
        candidate.parent()?.to_path_buf()
    } else if candidate.is_dir() {
        candidate.to_path_buf()
    } else {
        return None;
    };

    for _ in 0..8 {
        let dot_git = current.join(".git");
        if dot_git.is_dir() {
            let resolved = dunce::canonicalize(&current).unwrap_or(current);
            if !path_contains_cc_agent_internal_dir(&resolved) {
                return Some(resolved);
            }
            return None;
        }
        if dot_git.is_file()
            && let Ok(file) = OpenOptions::new().read(true).write(false).open(&dot_git)
        {
            let mut buf = String::new();
            if file.take(512).read_to_string(&mut buf).is_ok()
                && let Some(raw_target) = buf
                    .lines()
                    .next()
                    .and_then(|l| l.trim().strip_prefix("gitdir:"))
            {
                let trimmed = raw_target.trim();
                let target_path = {
                    let p = PathBuf::from(trimmed);
                    if p.is_absolute() {
                        p
                    } else {
                        current.join(p)
                    }
                };
                let normalized_str = target_path.to_string_lossy().replace('\\', "/");
                if let Some((before_git, _)) = normalized_str.split_once("/.git/worktrees/") {
                    let main_repo = PathBuf::from(before_git);
                    if main_repo.join(".git").is_dir() {
                        let resolved = dunce::canonicalize(&main_repo).unwrap_or(main_repo);
                        if !path_contains_cc_agent_internal_dir(&resolved) {
                            return Some(resolved);
                        }
                    }
                }
            }
        }
        let Some(parent) = current.parent() else {
            break;
        };
        if parent == current {
            break;
        }
        current = parent.to_path_buf();
    }
    None
}

struct EphemeralDirGuard {
    path: PathBuf,
}

impl Drop for EphemeralDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn copy_readonly_bounded(src: &Path, dst: &Path, max_bytes: u64) -> Option<()> {
    let meta = std::fs::symlink_metadata(src).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > max_bytes {
        return None;
    }
    let src_file = OpenOptions::new().read(true).write(false).open(src).ok()?;
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    src_file.take(max_bytes + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > max_bytes {
        return None;
    }
    std::fs::write(dst, &bytes).ok()
}

fn is_safe_sql_ident(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn quote_sql_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn scan_readonly_sqlite_v1_entries(db_path: &Path, out: &mut Vec<RawV1ProjectEntry>) {
    let tmp_dir = std::env::temp_dir().join(format!("cc-v1-ro-{}", Uuid::now_v7().simple()));
    if std::fs::create_dir_all(&tmp_dir).is_err() {
        return;
    }
    let _guard = EphemeralDirGuard {
        path: tmp_dir.clone(),
    };
    let dst_db = tmp_dir.join("snapshot.db");
    if copy_readonly_bounded(db_path, &dst_db, MAX_V1_SQLITE_SNAPSHOT_BYTES).is_none() {
        return;
    }
    // Copy companion `-wal` / `-journal` read-only if present so committed WAL rows are visible
    // without ever opening or touching locks in `~/.cc-agent/`.
    let mut wal_os = db_path.as_os_str().to_os_string();
    wal_os.push("-wal");
    let wal_src = PathBuf::from(wal_os);
    if wal_src.is_file() {
        let _ = copy_readonly_bounded(
            &wal_src,
            &tmp_dir.join("snapshot.db-wal"),
            MAX_V1_SQLITE_SNAPSHOT_BYTES,
        );
    }

    let Ok(conn) = Connection::open_with_flags(
        &dst_db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) else {
        return;
    };

    let mut tables = Vec::new();
    if let Ok(mut stmt) =
        conn.prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")
        && let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(0))
    {
        for table in rows.flatten() {
            if is_safe_sql_ident(&table) {
                tables.push(table);
            }
        }
    }

    const PATH_COLS: [&str; 10] = [
        "repo_path",
        "repopath",
        "workspace_path",
        "workspacepath",
        "project_path",
        "projectpath",
        "root_path",
        "path",
        "cwd",
        "directory",
    ];
    const NAME_COLS: [&str; 2] = ["name", "title"];
    const BRANCH_COLS: [&str; 3] = ["default_branch", "defaultbranch", "branch"];

    for table in tables {
        let pragma_sql = format!("PRAGMA table_info({})", quote_sql_ident(&table));
        let mut cols = Vec::new();
        if let Ok(mut stmt) = conn.prepare(&pragma_sql)
            && let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(1))
        {
            for col in rows.flatten() {
                if is_safe_sql_ident(&col) {
                    cols.push(col);
                }
            }
        }

        let path_col = PATH_COLS.iter().find_map(|wanted| {
            cols.iter()
                .find(|c| c.eq_ignore_ascii_case(wanted))
                .cloned()
        });
        let Some(path_col) = path_col else {
            continue;
        };
        let name_col = NAME_COLS.iter().find_map(|wanted| {
            cols.iter()
                .find(|c| c.eq_ignore_ascii_case(wanted))
                .cloned()
        });
        let branch_col = BRANCH_COLS.iter().find_map(|wanted| {
            cols.iter()
                .find(|c| c.eq_ignore_ascii_case(wanted))
                .cloned()
        });

        let select_name = name_col
            .as_deref()
            .map(quote_sql_ident)
            .unwrap_or_else(|| "NULL".to_owned());
        let select_branch = branch_col
            .as_deref()
            .map(quote_sql_ident)
            .unwrap_or_else(|| "NULL".to_owned());
        let query = format!(
            "SELECT {}, {}, {} FROM {} LIMIT 500",
            quote_sql_ident(&path_col),
            select_name,
            select_branch,
            quote_sql_ident(&table)
        );
        if let Ok(mut stmt) = conn.prepare(&query)
            && let Ok(rows) = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, Option<String>>(0).ok().flatten(),
                    row.get::<_, Option<String>>(1).ok().flatten(),
                    row.get::<_, Option<String>>(2).ok().flatten(),
                ))
            })
        {
            for (repo_opt, name_opt, branch_opt) in rows.flatten() {
                if let Some(raw_repo) = repo_opt.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()) {
                    out.push(RawV1ProjectEntry {
                        name: name_opt,
                        repo_path: Some(raw_repo),
                        default_branch: branch_opt,
                        safe_commands: None,
                        github_repo: None,
                    });
                }
            }
        }
    }
}

fn scan_readonly_json_v1_file(path: &Path, out: &mut Vec<RawV1ProjectEntry>) {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_V1_MANIFEST_BYTES as u64
    {
        return;
    }
    let Ok(file) = OpenOptions::new().read(true).write(false).open(path) else {
        return;
    };
    let mut bytes = Vec::with_capacity(meta.len().min(MAX_V1_MANIFEST_BYTES as u64) as usize);
    if file
        .take(MAX_V1_MANIFEST_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() > MAX_V1_MANIFEST_BYTES
    {
        return;
    }
    if let Ok(parsed) = serde_json::from_slice::<RawV1Manifest>(&bytes)
        && let Some(entries) = parsed.into_entries()
    {
        out.extend(entries);
    }
}

/// Discovers legacy v1 project entries strictly `O_RDONLY` across JSON configs, SQLite databases
/// (copied `O_RDONLY` into temp storage so `.cc-agent` is never locked/mutated), and Git worktrees.
fn discover_v1_readonly_entries(v1_roots: &[PathBuf]) -> Vec<RawV1ProjectEntry> {
    let mut out = Vec::new();
    for root in v1_roots {
        let Ok(meta) = std::fs::symlink_metadata(root) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        if let Ok(entries) = std::fs::read_dir(root) {
            for entry in entries.flatten() {
                let p = entry.path();
                let Ok(ft) = entry.file_type() else {
                    continue;
                };
                if ft.is_symlink() {
                    continue;
                }
                if ft.is_file() {
                    let ext = p
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(str::to_ascii_lowercase);
                    match ext.as_deref() {
                        Some("json") => scan_readonly_json_v1_file(&p, &mut out),
                        Some("db" | "sqlite" | "sqlite3") => {
                            scan_readonly_sqlite_v1_entries(&p, &mut out);
                        }
                        _ => {}
                    }
                }
            }
        }

        for sub in ["projects", "workspaces", "config"] {
            let sub_dir = root.join(sub);
            if let Ok(entries) = std::fs::read_dir(&sub_dir) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if entry.file_type().is_ok_and(|ft| !ft.is_symlink() && ft.is_file())
                        && p.extension()
                            .and_then(|e| e.to_str())
                            .is_some_and(|e| e.eq_ignore_ascii_case("json"))
                    {
                        scan_readonly_json_v1_file(&p, &mut out);
                    }
                }
            }
        }

        for wt_sub in ["worktrees", "workspaces", "projects", "repos"] {
            let wt_dir = root.join(wt_sub);
            if let Ok(entries) = std::fs::read_dir(&wt_dir) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if entry.file_type().is_ok_and(|ft| !ft.is_symlink() && ft.is_dir()) {
                        if let Some(main_repo) = resolve_enclosing_main_git_repo(&p) {
                            out.push(RawV1ProjectEntry {
                                name: None,
                                repo_path: Some(main_repo.to_string_lossy().into_owned()),
                                default_branch: None,
                                safe_commands: None,
                                github_repo: None,
                            });
                        } else if let Ok(nested) = std::fs::read_dir(&p) {
                            for child in nested.flatten() {
                                let cp = child.path();
                                if child
                                    .file_type()
                                    .is_ok_and(|ft| !ft.is_symlink() && ft.is_dir())
                                    && let Some(main_repo) = resolve_enclosing_main_git_repo(&cp)
                                {
                                    out.push(RawV1ProjectEntry {
                                        name: None,
                                        repo_path: Some(main_repo.to_string_lossy().into_owned()),
                                        default_branch: None,
                                        safe_commands: None,
                                        github_repo: None,
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

fn default_v1_roots_for_home(home_dir: &Path) -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        let mut roots = vec![home_dir.join(".cc-agent")];
        for env_key in ["APPDATA", "LOCALAPPDATA"] {
            if let Some(base) = std::env::var_os(env_key) {
                let cand = PathBuf::from(base).join("cc-agent");
                if !roots.contains(&cand) {
                    roots.push(cand);
                }
            }
        }
        roots
    }
    #[cfg(not(windows))]
    {
        vec![home_dir.join(".cc-agent")]
    }
}

fn load_v1_entries_for_manifest_path(
    host_id: &str,
    config: &V1MigrationConfig,
    manifest_path: &str,
) -> Result<(PathBuf, Option<ReadOnlySnapshot>, Vec<RawV1ProjectEntry>), AppError> {
    let resolved_path = resolve_manifest_path(manifest_path, config.home_dir.as_deref())
        .ok_or_else(|| manifest_not_found_err(host_id))?;

    if resolved_path.is_file() {
        let snapshot = read_manifest_readonly(&resolved_path, host_id)?;
        let parsed: RawV1Manifest = serde_json::from_slice(&snapshot.bytes)
            .map_err(|_| manifest_invalid_err(host_id))?;
        let raw_entries = parsed
            .into_entries()
            .ok_or_else(|| manifest_invalid_err(host_id))?;
        return Ok((resolved_path, Some(snapshot), raw_entries));
    }

    if resolved_path.is_dir() {
        let entries = discover_v1_readonly_entries(std::slice::from_ref(&resolved_path));
        return Ok((resolved_path, None, entries));
    }

    // If user used the default `~/.cc-agent/projects.json` shortcut and `projects.json` is absent
    // while `~/.cc-agent` directory exists (e.g. SQLite/config.json/worktree v1 host), scan the
    // legacy directory read-only instead of failing.
    if manifest_path.trim() == DEFAULT_V1_MANIFEST_PATH
        && let Some(ref home) = config.home_dir
    {
        let roots = default_v1_roots_for_home(home);
        if let Some(existing_root) = roots.iter().find(|r| r.is_dir()).cloned() {
            let entries = discover_v1_readonly_entries(&roots);
            return Ok((existing_root, None, entries));
        }
    }

    Err(manifest_not_found_err(host_id))
}

/// Opens a legacy v1 project manifest (or legacy `.cc-agent` directory) strictly `O_RDONLY`,
/// validates every entry against `HostStore` and local Git metadata, strips all high-risk or
/// secret-bearing `safe_commands`, and verifies pre/post file invariance (`read_only_verified`).
pub async fn preview_v1_project_import<S: HostStore>(
    host_id: &str,
    store: &S,
    config: &V1MigrationConfig,
    manifest_path: &str,
) -> Result<V1ProjectImportPreview, AppError> {
    let (resolved_path, snapshot_opt, raw_entries) =
        load_v1_entries_for_manifest_path(host_id, config, manifest_path)?;

    let existing_projects = store
        .list_projects()
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    let existing_repo_paths: HashSet<String> = existing_projects
        .into_iter()
        .map(|p| p.repo_path)
        .collect();

    let redactor = SecretRedactor::new();
    let fallback_probe_root = std::env::temp_dir();
    let mut seen_manifest_paths = HashSet::new();
    let mut candidates = Vec::with_capacity(raw_entries.len());

    for entry in raw_entries {
        let raw_repo = entry.repo_path.as_deref().map(str::trim).unwrap_or("");
        let raw_cmds = entry.safe_commands.as_deref().unwrap_or(&[]);

        let normalized = match normalize_repo_path(raw_repo, config.home_dir.as_deref(), Some(host_id)) {
            Ok(p) => {
                if let Some(resolved_git) = resolve_enclosing_main_git_repo(Path::new(&p)) {
                    normalize_repo_path(
                        &resolved_git.to_string_lossy(),
                        config.home_dir.as_deref(),
                        Some(host_id),
                    )
                    .unwrap_or(p)
                } else {
                    p
                }
            }
            Err(_) => {
                let redacted_raw = redactor.redact(if raw_repo.is_empty() {
                    "(未提供仓库路径)"
                } else {
                    raw_repo
                });
                let (safe_commands, stripped_unsafe_commands) =
                    filter_v1_safe_commands(raw_cmds, &fallback_probe_root, host_id, &redactor);
                let name = derive_project_name(entry.name.as_deref(), &redacted_raw, &redactor);
                let default_branch =
                    sanitize_branch_name(entry.default_branch.as_deref(), None, &redactor);
                candidates.push(V1ProjectImportCandidate {
                    name,
                    repo_path: redacted_raw,
                    default_branch,
                    safe_commands,
                    stripped_unsafe_commands,
                    status: V1ImportCandidateStatus::MissingOrInvalidRepo,
                    note: Some("仓库路径格式无效或包含非法字符 · 默认排除".to_owned()),
                });
                continue;
            }
        };

        let dir_path = Path::new(&normalized);
        let dir_exists = dir_path.is_dir();
        let has_git = dir_exists && dir_path.join(".git").exists();
        let probe_root = if dir_exists {
            dir_path
        } else {
            fallback_probe_root.as_path()
        };

        let (safe_commands, stripped_unsafe_commands) =
            filter_v1_safe_commands(raw_cmds, probe_root, host_id, &redactor);
        let name = derive_project_name(entry.name.as_deref(), &normalized, &redactor);
        let default_branch = sanitize_branch_name(
            entry.default_branch.as_deref(),
            if has_git { Some(dir_path) } else { None },
            &redactor,
        );

        let is_duplicate_in_manifest = !seen_manifest_paths.insert(normalized.clone());
        let (status, note) = if existing_repo_paths.contains(&normalized) {
            (
                V1ImportCandidateStatus::AlreadyRegistered,
                Some("已在 ~/.cc-agent-rs/host.db 注册 · 幂等跳过".to_owned()),
            )
        } else if is_duplicate_in_manifest {
            (
                V1ImportCandidateStatus::AlreadyRegistered,
                Some("清单内重复仓库路径 · 幂等跳过".to_owned()),
            )
        } else if !dir_exists {
            (
                V1ImportCandidateStatus::MissingOrInvalidRepo,
                Some("本地目录不存在 · 默认排除".to_owned()),
            )
        } else if !has_git {
            (
                V1ImportCandidateStatus::MissingOrInvalidRepo,
                Some("目录缺少 .git 仓库标识 · 默认排除".to_owned()),
            )
        } else if !stripped_unsafe_commands.is_empty() {
            (
                V1ImportCandidateStatus::Importable,
                Some(format!(
                    "已自动剔除 {} 条高危或含敏感字面量的白名单命令",
                    stripped_unsafe_commands.len()
                )),
            )
        } else {
            (V1ImportCandidateStatus::Importable, None)
        };

        candidates.push(V1ProjectImportCandidate {
            name,
            repo_path: redactor.redact(&normalized),
            default_branch,
            safe_commands,
            stripped_unsafe_commands,
            status,
            note,
        });
    }

    let read_only_verified = match snapshot_opt {
        Some(ref snapshot) => verify_readonly_unchanged(&resolved_path, snapshot),
        None => true,
    };

    Ok(V1ProjectImportPreview {
        host_id: host_id.to_owned(),
        manifest_path: redactor.redact(&resolved_path.to_string_lossy()),
        read_only_verified,
        candidates,
    })
}

/// Re-validates the manifest strictly `O_RDONLY` on Host and atomically imports the selected
/// `Importable` candidates into `~/.cc-agent-rs/host.db` (`S-34` §四/§五).
#[allow(clippy::too_many_arguments)]
pub async fn execute_v1_project_import<S: HostStore>(
    host_id: &str,
    store: &S,
    config: &V1MigrationConfig,
    cmd_id: Uuid,
    client_pubkey: &str,
    manifest_path: &str,
    selected_repo_paths: &[String],
    now_ms: i64,
) -> Result<V1ImportExecutionOutcome, AppError> {
    if let Some(result_seq) = store
        .find_dedup_seq(cmd_id)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?
    {
        return Ok(V1ImportExecutionOutcome::DuplicateIgnored { result_seq });
    }

    // Re-read & re-validate strictly `O_RDONLY` on Host so client cannot bypass safety filters.
    let (_resolved_path, _snapshot_opt, raw_entries) =
        load_v1_entries_for_manifest_path(host_id, config, manifest_path)?;

    let redactor = SecretRedactor::new();
    let mut github_by_repo = HashMap::<String, Option<String>>::new();
    for entry in &raw_entries {
        if let Some(raw_repo) = entry.repo_path.as_deref()
            && let Ok(norm) = normalize_repo_path(raw_repo, config.home_dir.as_deref(), Some(host_id))
        {
            let resolved_norm = resolve_enclosing_main_git_repo(Path::new(&norm))
                .and_then(|g| {
                    normalize_repo_path(&g.to_string_lossy(), config.home_dir.as_deref(), Some(host_id))
                        .ok()
                })
                .unwrap_or(norm);
            github_by_repo
                .entry(resolved_norm)
                .or_insert_with(|| {
                    sanitize_optional_github_repo(entry.github_repo.as_deref(), &redactor)
                });
        }
    }

    let preview = preview_v1_project_import(host_id, store, config, manifest_path).await?;

    let mut normalized_selection = HashSet::new();
    for raw in selected_repo_paths {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        normalized_selection.insert(trimmed.to_owned());
        if let Ok(norm) = normalize_repo_path(trimmed, config.home_dir.as_deref(), Some(host_id)) {
            normalized_selection.insert(norm);
        }
    }

    let mut commit_entries = Vec::new();
    let mut pre_skipped_count: u32 = 0;
    let fallback_chain = builtin_project_fallback_chain();

    for cand in preview.candidates {
        if !normalized_selection.contains(&cand.repo_path) {
            continue;
        }
        match cand.status {
            V1ImportCandidateStatus::Importable => {
                let github_repo = github_by_repo.get(&cand.repo_path).cloned().flatten();
                commit_entries.push(V1ProjectImportCommitEntry {
                    project_id: format!("proj-{}", Uuid::now_v7().simple()),
                    name: cand.name,
                    repo_path: cand.repo_path,
                    github_repo,
                    default_branch: cand.default_branch,
                    safe_commands: cand.safe_commands,
                    fallback_chain: fallback_chain.clone(),
                });
            }
            V1ImportCandidateStatus::AlreadyRegistered
            | V1ImportCandidateStatus::MissingOrInvalidRepo => {
                pre_skipped_count = pre_skipped_count.saturating_add(1);
            }
        }
    }

    let outcome = store
        .import_v1_projects_idempotent(
            cmd_id,
            client_pubkey,
            commit_entries,
            pre_skipped_count,
            now_ms,
        )
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;

    match outcome {
        ImportV1ProjectsOutcome::Applied {
            imported_projects,
            imported_count,
            skipped_count,
            envelopes,
        } => Ok(V1ImportExecutionOutcome::Applied {
            imported_projects,
            imported_count,
            skipped_count,
            envelopes,
        }),
        ImportV1ProjectsOutcome::Duplicate { result_seq } => {
            Ok(V1ImportExecutionOutcome::DuplicateIgnored { result_seq })
        }
    }
}

fn deterministic_sync_uuid(seed: &str) -> Uuid {
    let hash = blake3::hash(seed.as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&hash.as_bytes()[..16]);
    // Set RFC 9562 UUIDv7 (`Version::SortRand`) + variant bits so `HostStore` idempotency guard accepts it.
    bytes[6] = (bytes[6] & 0x0f) | 0x70;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes)
}

/// Strictly read-only, idempotent startup auto-bootstrap for same-machine legacy v1 `.cc-agent`
/// projects/configs AND local CLI session workspaces/conversations (Claude Code, Codex, Droid, AGY).
///
/// Guarantees:
/// - Writes `0` bytes into `~/.cc-agent/` (`O_RDONLY` + temp snapshot for SQLite).
/// - All imported projects pass `SecretRedactor` + `filter_v1_safe_commands` safety layers.
/// - Deterministic `blake3` `cmd_id` ensures once-only import across daemon restarts even after
///   the user later archives or releases an auto-imported session.
///
/// Returns `(imported_projects_count, imported_sessions_count)`.
pub async fn auto_bootstrap_local_v1_and_cli_data<S: HostStore>(
    host_id: &str,
    store: &S,
    scanner: &ExternalSessionScanner,
    home_dir: &Path,
    now_ms: i64,
) -> Result<(u32, u32), AppError> {
    let redactor = SecretRedactor::new();
    let v1_roots = default_v1_roots_for_home(home_dir);
    let mut raw_entries = discover_v1_readonly_entries(&v1_roots);

    let external_sessions = list_external_sessions(store, scanner)
        .await
        .unwrap_or_default();
    for sess in &external_sessions {
        if let Some(main_repo) = resolve_enclosing_main_git_repo(Path::new(&sess.repo_path)) {
            raw_entries.push(RawV1ProjectEntry {
                name: None,
                repo_path: Some(main_repo.to_string_lossy().into_owned()),
                default_branch: sess.branch_name.clone(),
                safe_commands: None,
                github_repo: None,
            });
        }
    }

    let existing_projects = store
        .list_projects()
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    let mut known_repo_paths: HashSet<String> = existing_projects
        .into_iter()
        .map(|p| p.repo_path)
        .collect();

    let fallback_chain = builtin_project_fallback_chain();
    let mut commit_entries: Vec<V1ProjectImportCommitEntry> = Vec::new();

    for entry in raw_entries {
        let Some(raw_repo) = entry.repo_path.as_deref().map(str::trim).filter(|s| !s.is_empty())
        else {
            continue;
        };
        let Ok(norm_raw) = normalize_repo_path(raw_repo, Some(home_dir), Some(host_id)) else {
            continue;
        };
        let Some(main_repo) = resolve_enclosing_main_git_repo(Path::new(&norm_raw)) else {
            continue;
        };
        let Ok(norm_repo) =
            normalize_repo_path(&main_repo.to_string_lossy(), Some(home_dir), Some(host_id))
        else {
            continue;
        };
        let redacted_repo = redactor.redact(&norm_repo);
        if !known_repo_paths.insert(redacted_repo.clone()) {
            continue;
        }
        let repo_path_ref = Path::new(&norm_repo);
        let raw_cmds = entry.safe_commands.as_deref().unwrap_or(&[]);
        let (safe_commands, _) = filter_v1_safe_commands(raw_cmds, repo_path_ref, host_id, &redactor);
        let name = derive_project_name(entry.name.as_deref(), &norm_repo, &redactor);
        let default_branch =
            sanitize_branch_name(entry.default_branch.as_deref(), Some(repo_path_ref), &redactor);
        let github_repo = sanitize_optional_github_repo(entry.github_repo.as_deref(), &redactor);

        commit_entries.push(V1ProjectImportCommitEntry {
            project_id: format!("proj-{}", Uuid::now_v7().simple()),
            name,
            repo_path: redacted_repo,
            github_repo,
            default_branch,
            safe_commands,
            fallback_chain: fallback_chain.clone(),
        });
    }

    let mut imported_projects = 0u32;
    if !commit_entries.is_empty() {
        commit_entries.sort_by(|a, b| a.repo_path.cmp(&b.repo_path));
        let mut seed = format!("auto-v1-projects:{host_id}:");
        for e in &commit_entries {
            seed.push_str(&e.repo_path);
            seed.push('\n');
        }
        let batch_cmd_id = deterministic_sync_uuid(&seed);
        if let ImportV1ProjectsOutcome::Applied { imported_count, .. } = store
            .import_v1_projects_idempotent(
                batch_cmd_id,
                "system-auto-bootstrap",
                commit_entries,
                0,
                now_ms,
            )
            .await
            .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?
        {
            imported_projects = imported_count;
        }
    }

    // Auto-adopt up to `MAX_AUTO_BOOTSTRAP_CLI_SESSIONS` most recent unlocked external sessions
    // whose workspace resolves to a valid local Git repository (`S-22` idempotent dedup).
    let mut candidate_sessions: Vec<_> = external_sessions
        .into_iter()
        .filter(|s| {
            !s.locked_by_external
                && s.taken_over_task_id.is_none()
                && resolve_enclosing_main_git_repo(Path::new(&s.repo_path)).is_some()
        })
        .collect();
    candidate_sessions.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms));
    candidate_sessions.truncate(MAX_AUTO_BOOTSTRAP_CLI_SESSIONS);

    let mut imported_sessions = 0u32;
    for sess in candidate_sessions {
        let cmd_id = deterministic_sync_uuid(&format!(
            "auto-v1-cli-sync:{host_id}:{:?}:{}",
            sess.harness, sess.external_id
        ));
        if let Ok(outcome) = takeover_external_session(
            store,
            scanner,
            &redactor,
            TakeoverExternalSessionCtx {
                host_id,
                cmd_id,
                client_pubkey: "system-auto-bootstrap",
                external_id: &sess.external_id,
                harness: sess.harness,
                now_ms,
            },
        )
        .await
            && !outcome.converged_duplicate
        {
            imported_sessions = imported_sessions.saturating_add(1);
        }
    }

    Ok((imported_projects, imported_sessions))
}
