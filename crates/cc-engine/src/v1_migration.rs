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

use crate::project_manager::{
    extract_github_repo_slug, normalize_repo_path, validate_safe_command_entry,
};
use cc_adapters::SafeCommandAstEvaluator;
use cc_crypto::SecretRedactor;
use cc_db::{HostStore, ImportV1ProjectsOutcome, V1ProjectImportCommitEntry};
use cc_protocol::{
    AppError, ErrorCode, EventEnvelope, ProjectSummary, RiskLevel, V1ImportCandidateStatus,
    V1ProjectImportCandidate, V1ProjectImportPreview, builtin_project_fallback_chain,
};
use serde::Deserialize;
use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use uuid::Uuid;

/// Hard upper bound (`4 MiB`) on legacy v1 JSON manifest size to prevent unbounded memory growth.
pub const MAX_V1_MANIFEST_BYTES: usize = 4 * 1024 * 1024;

/// Default suggested read-only path for legacy v1 project manifests.
pub const DEFAULT_V1_MANIFEST_PATH: &str = "~/.cc-agent/projects.json";

/// Runtime configuration for `v1_migration` helpers.
#[derive(Debug, Clone)]
pub struct V1MigrationConfig {
    pub home_dir: Option<PathBuf>,
}

impl Default for V1MigrationConfig {
    fn default() -> Self {
        Self {
            home_dir: std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .map(PathBuf::from),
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
enum RawV1Manifest {
    List(Vec<RawV1ProjectEntry>),
    Wrapper(RawV1ManifestWrapper),
}

#[derive(Debug, Deserialize)]
struct RawV1ManifestWrapper {
    projects: Vec<RawV1ProjectEntry>,
}

/// Typed subset of legacy v1 project fields; serde silently ignores all unknown keys
/// (such as legacy API keys, cookies, or database URLs) without storing them in memory (`CS-10`).
#[derive(Debug, Deserialize)]
struct RawV1ProjectEntry {
    #[serde(default)]
    name: Option<String>,
    #[serde(
        default,
        alias = "repoPath",
        alias = "repo_path",
        alias = "path",
        alias = "dir",
        alias = "directory"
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

/// Opens a legacy v1 project manifest strictly `O_RDONLY`, validates every entry against `HostStore`
/// and local Git metadata, strips all high-risk or secret-bearing `safe_commands`, and verifies
/// pre/post file invariance (`read_only_verified`).
pub async fn preview_v1_project_import<S: HostStore>(
    host_id: &str,
    store: &S,
    config: &V1MigrationConfig,
    manifest_path: &str,
) -> Result<V1ProjectImportPreview, AppError> {
    let resolved_path = resolve_manifest_path(manifest_path, config.home_dir.as_deref())
        .ok_or_else(|| manifest_not_found_err(host_id))?;

    let snapshot = read_manifest_readonly(&resolved_path, host_id)?;
    let parsed: RawV1Manifest = serde_json::from_slice(&snapshot.bytes)
        .map_err(|_| manifest_invalid_err(host_id))?;
    let raw_entries = match parsed {
        RawV1Manifest::List(list) => list,
        RawV1Manifest::Wrapper(wrapper) => wrapper.projects,
    };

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
            Ok(p) => p,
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

    let read_only_verified = verify_readonly_unchanged(&resolved_path, &snapshot);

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
    let resolved_path = resolve_manifest_path(manifest_path, config.home_dir.as_deref())
        .ok_or_else(|| manifest_not_found_err(host_id))?;
    let snapshot = read_manifest_readonly(&resolved_path, host_id)?;
    let parsed: RawV1Manifest = serde_json::from_slice(&snapshot.bytes)
        .map_err(|_| manifest_invalid_err(host_id))?;
    let raw_entries = match parsed {
        RawV1Manifest::List(list) => list,
        RawV1Manifest::Wrapper(wrapper) => wrapper.projects,
    };

    let redactor = SecretRedactor::new();
    let mut github_by_repo = std::collections::HashMap::<String, Option<String>>::new();
    for entry in &raw_entries {
        if let Some(raw_repo) = entry.repo_path.as_deref()
            && let Ok(norm) = normalize_repo_path(raw_repo, config.home_dir.as_deref(), Some(host_id))
        {
            github_by_repo
                .entry(norm)
                .or_insert_with(|| sanitize_optional_github_repo(entry.github_repo.as_deref(), &redactor));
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
