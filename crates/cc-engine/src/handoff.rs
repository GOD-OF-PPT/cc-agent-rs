//! Lossless cross-harness `/handoff` preparation, dirty-worktree `BLAKE3` preflight/verification,
//! cumulative multi-hop `Lineage Bridge`, and restricted `.agents/task/` artifact reading (`S-21`).
//!
//! Strictly upholds `domain-spec.md` §3.3 & `S-21` Non-Goals:
//! - Authoritative `/handoff` output is preserved **100% Verbatim** (only scrubbed by
//!   `SecretRedactor` to enforce `domain-spec.md` §7.2; never summarized or rewritten).
//! - Worktree dirty source files are hashed with `BLAKE3` before and after artifact writes
//!   (excluding `.git/` and `.agents/task/`) to prove zero byte corruption.
//! - Multi-hop `Lineage Bridge` merges prior `sessions.lineage_bridge_json` with active worktree
//!   rule anchors, `.agents/skills/*`, and registered MCP server names (never reading secret env
//!   values, `B-03` / `CS-10`) so `lineage_count` is monotonically non-decreasing across hops.

use crate::file_index::truncate_utf8_at_char_boundary;
use cc_crypto::SecretRedactor;
use cc_protocol::{
    AppError, DomainEvent, ErrorCode, EventEnvelope, ExecutorTriple, HarnessKind,
    SafeSwitchbackState,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use tokio::process::Command;

/// Maximum UTF-8 byte length of `HandoffPrepared.preview_markdown` (`S-21` §五: `8 KiB`).
pub const HANDOFF_PREVIEW_MAX_BYTES: usize = 8 * 1024;

/// Sentinel recorded in the dirty-worktree `BLAKE3` map for tracked files deleted in the working tree.
pub const HANDOFF_DELETED_SENTINEL: &str = "__DELETED__";

/// Known workspace rule anchor filenames scanned for `Lineage Bridge` (`S-21` §一 Step 3).
const WORKSPACE_RULE_ANCHORS: &[&str] = &[
    "AGENTS.md",
    "CLAUDE.md",
    ".cursorrules",
    ".github/copilot-instructions.md",
    ".gemini/GEMINI.md",
];

/// Structured JSON envelope persisted inside `sessions.lineage_bridge_json` (zero schema migration).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionLineageEnvelope {
    #[serde(default)]
    pub rule_anchors: Vec<String>,
    #[serde(default)]
    pub skills: Vec<String>,
    #[serde(default)]
    pub mcp_servers: Vec<String>,
    #[serde(default)]
    pub handoff_artifact_path: Option<String>,
    #[serde(default)]
    pub handoff_consumed: bool,
    #[serde(default)]
    pub safe_switchback: Option<SafeSwitchbackState>,
}

impl SessionLineageEnvelope {
    /// Parses a persisted `sessions.lineage_bridge_json` string safely, defaulting to empty on `{}` or invalid JSON.
    pub fn from_json_str(raw: &str) -> Self {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed == "{}" {
            return Self::default();
        }
        serde_json::from_str(trimmed).unwrap_or_default()
    }

    /// Serializes this envelope to compact JSON for `sessions.lineage_bridge_json`.
    pub fn to_json_string(&self) -> Result<String, AppError> {
        serde_json::to_string(self)
            .map_err(|_| AppError::from_code(ErrorCode::HandoffArtifactFailed, None, None))
    }

    /// Total deduplicated inherited items (`rule_anchors + skills + mcp_servers`).
    pub fn lineage_count(&self) -> u32 {
        (self.rule_anchors.len() + self.skills.len() + self.mcp_servers.len()) as u32
    }
}

/// Result of writing a handoff artifact and verifying worktree dirty-file integrity.
#[derive(Debug, Clone)]
pub struct PreparedHandoffArtifact {
    pub artifact_path: String,
    pub preview_markdown: String,
    pub authoritative_verbatim: bool,
    pub dirty_files_blake3: BTreeMap<String, String>,
}

fn is_excluded_preflight_rel_path(rel: &str) -> bool {
    let norm = rel.replace('\\', "/");
    let trimmed = norm.trim_start_matches("./");
    trimmed.is_empty()
        || trimmed == ".git"
        || trimmed.starts_with(".git/")
        || trimmed == ".agents/task"
        || trimmed.starts_with(".agents/task/")
}

/// Computes `BLAKE3` hashes for all modified and untracked working-tree source files in `worktree`,
/// strictly excluding `.git/` and `.agents/task/` so writing `.agents/task/handoff-*.md` never
/// invalidates Step 4's source-file integrity check (`S-21` §一 Steps 1 & 4).
pub async fn capture_dirty_worktree_blake3(
    git_bin: &Path,
    worktree: &Path,
    host_id: Option<&str>,
    harness: Option<HarnessKind>,
) -> Result<BTreeMap<String, String>, AppError> {
    if !worktree.is_dir() {
        return Err(AppError::from_code(
            ErrorCode::HandoffArtifactFailed,
            host_id.map(str::to_owned),
            harness,
        ));
    }

    let output = Command::new(git_bin)
        .current_dir(worktree)
        .args(["status", "--porcelain", "-z", "-uall"])
        .output()
        .await;

    let mut rel_paths = BTreeSet::new();
    match output {
        Ok(out) if out.status.success() => {
            let mut entries = out.stdout.split(|b| *b == 0);
            while let Some(raw_entry) = entries.next() {
                if raw_entry.len() < 4 {
                    continue;
                }
                let x = raw_entry[0];
                let y = raw_entry[1];
                let path_bytes = &raw_entry[3..];
                if let Ok(path_str) = std::str::from_utf8(path_bytes)
                    && !is_excluded_preflight_rel_path(path_str)
                {
                    rel_paths.insert(path_str.replace('\\', "/"));
                }
                // Renames/copies emit an extra NUL-terminated source path entry.
                if matches!(x, b'R' | b'C') || matches!(y, b'R' | b'C') {
                    let _ = entries.next();
                }
            }
        }
        _ => {
            // Non-git fallback: bounded walk excluding `.git`, `.agents/task`, `target`, `node_modules`.
            collect_non_git_files(worktree, worktree, &mut rel_paths);
        }
    }

    let wt = worktree.to_path_buf();
    let hid = host_id.map(str::to_owned);
    tokio::task::spawn_blocking(move || {
        let mut map = BTreeMap::new();
        for rel in rel_paths {
            let full = wt.join(&rel);
            if !full.exists() {
                map.insert(rel, HANDOFF_DELETED_SENTINEL.to_owned());
                continue;
            }
            if full.is_dir() {
                continue;
            }
            let bytes = std::fs::read(&full).map_err(|_| {
                AppError::from_code(ErrorCode::HandoffArtifactFailed, hid.clone(), harness)
            })?;
            let hex = blake3::hash(&bytes).to_hex().to_string();
            map.insert(rel, hex);
        }
        Ok(map)
    })
    .await
    .map_err(|_| {
        AppError::from_code(
            ErrorCode::HandoffArtifactFailed,
            host_id.map(str::to_owned),
            harness,
        )
    })?
}

fn collect_non_git_files(root: &Path, dir: &Path, out: &mut BTreeSet<String>) {
    if out.len() >= 2000 {
        return;
    }
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in read_dir.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name_s = name.to_string_lossy();
        if matches!(name_s.as_ref(), ".git" | "target" | "node_modules") {
            continue;
        }
        let Ok(rel) = path.strip_prefix(root) else {
            continue;
        };
        let rel_s = rel.to_string_lossy().replace('\\', "/");
        if is_excluded_preflight_rel_path(&rel_s) {
            continue;
        }
        if path.is_dir() {
            collect_non_git_files(root, &path, out);
        } else if path.is_file() {
            out.insert(rel_s);
        }
    }
}

/// Captures `git diff --stat` safely for deterministic local fallback handoff synthesis.
pub async fn capture_git_diff_stat(git_bin: &Path, worktree: &Path) -> String {
    let Ok(out) = Command::new(git_bin)
        .current_dir(worktree)
        .args(["diff", "--stat", "HEAD"])
        .output()
        .await
    else {
        return String::new();
    };
    if out.status.success() {
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    } else {
        // Fallback when repository has no HEAD commit yet.
        let Ok(out_plain) = Command::new(git_bin)
            .current_dir(worktree)
            .args(["diff", "--stat"])
            .output()
            .await
        else {
            return String::new();
        };
        if out_plain.status.success() {
            String::from_utf8_lossy(&out_plain.stdout).trim().to_owned()
        } else {
            String::new()
        }
    }
}

/// Deterministically synthesizes a structured fallback handoff Markdown package from recent
/// `event_log` entries, `git diff --stat`, and the preflight dirty-file list (`S-21` §一 Step 2).
#[allow(clippy::too_many_arguments)]
pub fn synthesize_fallback_handoff_markdown(
    task_title: &str,
    branch_name: Option<&str>,
    from_triple: &ExecutorTriple,
    to_triple: &ExecutorTriple,
    recent_events: &[EventEnvelope],
    diff_stat: &str,
    dirty_files: &BTreeMap<String, String>,
    redactor: &SecretRedactor,
) -> String {
    let mut out = String::new();
    out.push_str("# Fallback Handoff Summary (Local Event Log + Git Diff)\n\n");
    out.push_str(&format!("- Task: {}\n", redactor.redact_cow(task_title)));
    if let Some(branch) = branch_name.filter(|b| !b.trim().is_empty()) {
        out.push_str(&format!("- Branch: `{}`\n", redactor.redact_cow(branch)));
    }
    out.push_str(&format!(
        "- Source Executor: `{:?} · {} · {:?}`\n",
        from_triple.harness,
        redactor.redact_cow(&from_triple.model_id),
        from_triple.effort
    ));
    out.push_str(&format!(
        "- Target Executor: `{:?} · {} · {:?}`\n\n",
        to_triple.harness,
        redactor.redact_cow(&to_triple.model_id),
        to_triple.effort
    ));

    out.push_str("## Recent Timeline Events\n\n");
    let mut chronological: Vec<&EventEnvelope> = recent_events.iter().collect();
    chronological.sort_by_key(|e| e.event_seq);
    let mut recorded_lines = 0usize;
    for env in chronological.into_iter().rev().take(40).rev() {
        let line_opt = match &env.event {
            DomainEvent::TurnStarted {
                turn_seq, prompt, ..
            } => Some(format!(
                "- [Turn #{turn_seq} Prompt] {}",
                truncate_utf8_at_char_boundary(prompt.trim(), 280).0
            )),
            DomainEvent::MessageCompleted { full_text, .. } => Some(format!(
                "- [Assistant] {}",
                truncate_utf8_at_char_boundary(full_text.trim(), 360).0
            )),
            DomainEvent::FileEdited {
                rel_path,
                additions,
                deletions,
            } => Some(format!(
                "- [FileEdited] `{rel_path}` (+{additions}/-{deletions})"
            )),
            DomainEvent::ToolCallStarted {
                title, summary, ..
            } => Some(format!(
                "- [Tool] {title}: {}",
                truncate_utf8_at_char_boundary(summary.trim(), 160).0
            )),
            DomainEvent::TurnFailed {
                turn_seq,
                category,
                error,
                ..
            } => Some(format!(
                "- [Turn #{turn_seq} Suspended ({category:?})] {}",
                error.summary
            )),
            DomainEvent::TurnSteered { text, .. } => Some(format!(
                "- [Steer] {}",
                truncate_utf8_at_char_boundary(text.trim(), 200).0
            )),
            _ => None,
        };
        if let Some(line) = line_opt {
            out.push_str(&redactor.redact_cow(&line));
            out.push('\n');
            recorded_lines += 1;
        }
    }
    if recorded_lines == 0 {
        out.push_str("- (No prior completed turns recorded in event_log yet.)\n");
    }

    out.push_str("\n## Worktree Dirty Files Snapshot (BLAKE3 Verified)\n\n");
    if dirty_files.is_empty() {
        out.push_str("- Working tree is clean.\n");
    } else {
        for (rel, digest) in dirty_files {
            let short = if digest == HANDOFF_DELETED_SENTINEL {
                HANDOFF_DELETED_SENTINEL
            } else {
                &digest[..digest.len().min(12)]
            };
            out.push_str(&format!("- `{}` (`{short}`)\n", redactor.redact_cow(rel)));
        }
    }

    let clean_diff = redactor.redact_cow(diff_stat.trim());
    if !clean_diff.is_empty() {
        out.push_str("\n## Git Diff Stat\n\n```text\n");
        out.push_str(&clean_diff);
        out.push_str("\n```\n");
    }

    redactor.redact_cow(&out).into_owned()
}

/// Writes the redacted handoff markdown to `.agents/task/handoff-<seq>.md` and updates the
/// `.agents/task/handoff.md` latest pointer file (`S-21` §一 Step 2).
///
/// Authoritative handoff content is written **100% Verbatim** (already scrubbed by `SecretRedactor`
/// without any structural wrapper or rewriting).
pub fn write_handoff_artifacts(
    worktree: &Path,
    seq: u32,
    redacted_markdown: &str,
    host_id: Option<&str>,
    harness: Option<HarnessKind>,
) -> Result<(String, String), AppError> {
    let agents_task_dir = worktree.join(".agents").join("task");
    std::fs::create_dir_all(&agents_task_dir).map_err(|_| {
        AppError::from_code(
            ErrorCode::HandoffArtifactFailed,
            host_id.map(str::to_owned),
            harness,
        )
    })?;

    let rel_path = format!(".agents/task/handoff-{seq}.md");
    let seq_path = agents_task_dir.join(format!("handoff-{seq}.md"));
    let latest_path = agents_task_dir.join("handoff.md");

    std::fs::write(&seq_path, redacted_markdown.as_bytes()).map_err(|_| {
        AppError::from_code(
            ErrorCode::HandoffArtifactFailed,
            host_id.map(str::to_owned),
            harness,
        )
    })?;
    std::fs::write(&latest_path, redacted_markdown.as_bytes()).map_err(|_| {
        AppError::from_code(
            ErrorCode::HandoffArtifactFailed,
            host_id.map(str::to_owned),
            harness,
        )
    })?;

    let preview = build_preview_slice(redacted_markdown);
    Ok((rel_path, preview))
}

/// Produces a UTF-8 safe preview slice capped at `HANDOFF_PREVIEW_MAX_BYTES` (`8 KiB`).
pub fn build_preview_slice(markdown: &str) -> String {
    if markdown.len() <= HANDOFF_PREVIEW_MAX_BYTES {
        return markdown.to_owned();
    }
    truncate_utf8_at_char_boundary(markdown, HANDOFF_PREVIEW_MAX_BYTES)
        .0
        .to_owned()
}

/// Scans `worktree` for active rule anchors, `.agents/skills/*`, and registered MCP server names
/// (names ONLY — never reading secret environment values) and unions them with `previous` so
/// multi-hop `Lineage Bridge` (`A -> B -> C`) never drops lineage (`S-21` §一 Step 3 & §4.2 row 2).
pub fn accumulate_lineage_bridge(
    worktree: &Path,
    previous: &SessionLineageEnvelope,
    handoff_artifact_path: String,
    safe_switchback: Option<SafeSwitchbackState>,
    redactor: &SecretRedactor,
) -> SessionLineageEnvelope {
    let mut rules: BTreeSet<String> = previous.rule_anchors.iter().cloned().collect();
    for candidate in WORKSPACE_RULE_ANCHORS {
        if worktree.join(candidate).is_file() {
            rules.insert(redactor.redact_cow(candidate).into_owned());
        }
    }

    let mut skills: BTreeSet<String> = previous.skills.iter().cloned().collect();
    let skills_root = worktree.join(".agents").join("skills");
    if let Ok(entries) = std::fs::read_dir(&skills_root) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() && path.join("SKILL.md").is_file() {
                let raw_name = entry.file_name().to_string_lossy().trim().to_owned();
                let slug: String = raw_name
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':'))
                    .collect();
                if !slug.is_empty() {
                    let formatted = format!("/{}", redactor.redact_cow(&slug));
                    skills.insert(formatted);
                }
            }
        }
    }

    let mut mcps: BTreeSet<String> = previous.mcp_servers.iter().cloned().collect();
    for json_rel in &[".mcp.json", ".claude/mcp.json", ".gemini/settings.json"] {
        let cfg_path = worktree.join(json_rel);
        if cfg_path.is_file()
            && let Ok(text) = std::fs::read_to_string(&cfg_path)
            && let Ok(val) = serde_json::from_str::<serde_json::Value>(&text)
            && let Some(servers) = val.get("mcpServers").and_then(|v| v.as_object())
        {
            for name in servers.keys() {
                let clean = redactor.redact_cow(name.trim()).into_owned();
                if !clean.is_empty() {
                    mcps.insert(clean);
                }
            }
        }
    }
    let codex_toml = worktree.join(".codex").join("config.toml");
    if codex_toml.is_file()
        && let Ok(text) = std::fs::read_to_string(&codex_toml)
    {
        for line in text.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed
                .strip_prefix("[mcp_servers.")
                .and_then(|r| r.strip_suffix(']'))
            {
                let key = rest.trim().trim_matches(['"', '\'']);
                let first_seg = key.split('.').next().unwrap_or("").trim();
                if !first_seg.is_empty() {
                    mcps.insert(redactor.redact_cow(first_seg).into_owned());
                }
            }
        }
    }

    SessionLineageEnvelope {
        rule_anchors: rules.into_iter().collect(),
        skills: skills.into_iter().collect(),
        mcp_servers: mcps.into_iter().collect(),
        handoff_artifact_path: Some(redactor.redact_cow(&handoff_artifact_path).into_owned()),
        handoff_consumed: false,
        safe_switchback,
    }
}

/// Validates that `rel_path` strictly targets a file inside `<worktree>/.agents/task/` with zero
/// path traversal (`..`), absolute paths, or symlink escape, and returns its `SecretRedactor`-
/// scrubbed UTF-8 content (`S-21` §三 row 3 & §五 `readTaskArtifact`).
pub fn read_task_artifact_markdown(
    worktree: &Path,
    rel_path: &str,
    redactor: &SecretRedactor,
    host_id: Option<&str>,
) -> Result<String, AppError> {
    let trimmed = rel_path.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("任务产物路径无效，仅允许读取 .agents/task/ 下的受限文件"));
    }

    let normalized = trimmed.replace('\\', "/");
    let rel = Path::new(&normalized);
    if rel.is_absolute() {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("禁止使用绝对路径读取任务产物，仅允许读取 .agents/task/ 下的受限文件"));
    }

    let mut clean_segments: Vec<String> = Vec::new();
    for comp in rel.components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(seg) => {
                clean_segments.push(seg.to_string_lossy().into_owned());
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(AppError::from_code(
                    ErrorCode::InvalidProjectConfig,
                    host_id.map(str::to_owned),
                    None,
                )
                .with_summary("检测到非法路径穿越，仅允许读取 .agents/task/ 下的受限文件"));
            }
        }
    }

    if clean_segments.len() < 3
        || clean_segments[0] != ".agents"
        || clean_segments[1] != "task"
    {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("越权路径已被拦截：仅允许读取 .agents/task/ 下的任务交接产物"));
    }

    let canonical_worktree = std::fs::canonicalize(worktree).map_err(|_| {
        AppError::from_code(
            ErrorCode::HandoffArtifactFailed,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("工作区目录不可访问，无法读取任务交接产物")
    })?;

    let agents_dir = worktree.join(".agents");
    let task_root = agents_dir.join("task");
    if std::fs::symlink_metadata(&agents_dir)
        .is_ok_and(|meta| meta.file_type().is_symlink())
        || std::fs::symlink_metadata(&task_root).is_ok_and(|meta| meta.file_type().is_symlink())
    {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("越权路径或符号链接逃逸已被拦截"));
    }

    let canonical_root = std::fs::canonicalize(&task_root).map_err(|_| {
        AppError::from_code(
            ErrorCode::HandoffArtifactFailed,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("未找到该任务的交接产物文件")
    })?;
    if !canonical_root.starts_with(&canonical_worktree) {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("越权路径或符号链接逃逸已被拦截"));
    }

    let mut target = PathBuf::from(&task_root);
    for seg in &clean_segments[2..] {
        target.push(seg);
    }
    let canonical_target = std::fs::canonicalize(&target).map_err(|_| {
        AppError::from_code(
            ErrorCode::HandoffArtifactFailed,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("未找到指定的任务交接产物文件")
    })?;

    if !canonical_target.starts_with(&canonical_root) || !canonical_target.is_file() {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("越权路径或符号链接逃逸已被拦截"));
    }

    let raw = std::fs::read_to_string(&canonical_target).map_err(|_| {
        AppError::from_code(
            ErrorCode::HandoffArtifactFailed,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("读取任务交接产物内容失败")
    })?;

    Ok(redactor.redact_cow(&raw).into_owned())
}

/// Formats the highest-priority first-turn context block injecting the Verbatim handoff markdown
/// and cumulative `Lineage Bridge` into a newly switched target Harness session (`S-21` §一 Step 4).
pub fn build_handoff_turn_context(
    artifact_path: &str,
    verbatim_markdown: &str,
    lineage: &SessionLineageEnvelope,
) -> String {
    let mut block = String::new();
    block.push_str(&format!("<cc_handoff_context artifact=\"{artifact_path}\">\n"));
    block.push_str(verbatim_markdown);
    if !verbatim_markdown.ends_with('\n') {
        block.push('\n');
    }
    block.push_str("</cc_handoff_context>");

    if lineage.lineage_count() > 0 {
        block.push_str("\n\n<cc_lineage_bridge>\n");
        if !lineage.rule_anchors.is_empty() {
            block.push_str(&format!(
                "Rule Anchors: {}\n",
                lineage.rule_anchors.join(", ")
            ));
        }
        if !lineage.skills.is_empty() {
            block.push_str(&format!("Skills: {}\n", lineage.skills.join(", ")));
        }
        if !lineage.mcp_servers.is_empty() {
            block.push_str(&format!(
                "MCP Servers: {}\n",
                lineage.mcp_servers.join(", ")
            ));
        }
        block.push_str("</cc_lineage_bridge>");
    }

    block
}
