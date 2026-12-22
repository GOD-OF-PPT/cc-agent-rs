//! `.gitignore`-aware workspace fuzzy file index & budgeted `@file`/`@dir` context expander
//! (`S-12` & `FD-2` §2.2).
//!
//! Strict invariants:
//! - Fuzzy search completes in `< 20 ms` weighted by exact/prefix match, path depth, and mtime.
//! - Single turn accepts at most `10` `@` mentions (`ErrorCode::MentionLimitExceeded`).
//! - Single `@file` inline budget is `128 KiB`, always sliced on UTF-8 char boundaries (zero CJK panic).
//!   Files `> 128 KiB` degrade cleanly to the first `64` lines + total line count + `Read` tool hint.
//! - `@dir` NEVER inlines source files; expands strictly to a `.gitignore`-filtered tree (`<= 2` levels,
//!   `<= 200` entries).
//! - Any path traversal (`..`, absolute paths, symlink escaping `worktree_root`) is hard-rejected.
//! - Syntactically safe relative paths deleted before `SendTurn` produce a calm non-fatal missing-file note.

use cc_crypto::SecretRedactor;
use cc_protocol::{AppError, ContextMention, ErrorCode, HarnessKind, WorkspaceFileMatch};
use ignore::WalkBuilder;
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, UNIX_EPOCH};

pub const MAX_MENTIONS_PER_TURN: usize = 10;
pub const MAX_INLINE_FILE_BYTES: usize = 128 * 1024;
pub const OVERSIZED_PREVIEW_LINES: usize = 64;
pub const MAX_DIR_TREE_DEPTH: usize = 2;
pub const MAX_DIR_TREE_ENTRIES: usize = 200;
const MAX_INDEXED_ENTRIES: usize = 40_000;
const MAX_READ_BYTES_FOR_EXPANSION: usize = 2 * 1024 * 1024;
const INDEX_CACHE_TTL: Duration = Duration::from_secs(10);

#[derive(Debug, Clone)]
struct IndexedEntry {
    rel_path: String,
    lower_path: String,
    lower_name: String,
    is_dir: bool,
    depth: u32,
    mtime_ms: u64,
}

#[derive(Debug, Clone)]
struct CachedWorkspaceIndex {
    built_at: Instant,
    entries: Vec<IndexedEntry>,
}

/// Thread-safe `.gitignore`-aware workspace file index supporting `< 20 ms` fuzzy `@file`/`@dir` lookup.
#[derive(Debug, Default)]
pub struct WorkspaceFileIndex {
    caches: Mutex<HashMap<PathBuf, CachedWorkspaceIndex>>,
}

impl WorkspaceFileIndex {
    pub fn new() -> Self {
        Self::default()
    }

    /// Forces cache invalidation for a worktree root (e.g. after file mutations).
    pub fn invalidate(&self, worktree_root: &Path) {
        let key = canonical_root_or_fallback(worktree_root);
        let mut guard = self.caches.lock().unwrap_or_else(|e| e.into_inner());
        guard.remove(&key);
    }

    /// Searches `worktree_root` with fuzzy subsequence/substring ranking (`limit` defaults to `30`).
    pub fn search(
        &self,
        worktree_root: &Path,
        raw_query: &str,
        limit: usize,
    ) -> Vec<WorkspaceFileMatch> {
        let limit = if limit == 0 { 30 } else { limit.min(200) };
        let (path_query, _, _) = parse_mention_query(raw_query);
        let query_lower = path_query.trim().to_ascii_lowercase();
        let entries = self.get_or_build_entries(worktree_root);

        let now_ms = current_unix_ms();
        let mut scored: Vec<(u32, &IndexedEntry)> = Vec::new();
        for entry in &entries {
            if query_lower.is_empty() {
                let depth_bonus = 60u32.saturating_sub(entry.depth.saturating_mul(8));
                let recency = recency_bonus(entry.mtime_ms, now_ms);
                let dir_bias = if entry.is_dir { 4 } else { 8 };
                scored.push((100 + depth_bonus + recency + dir_bias, entry));
            } else if let Some(base_score) =
                fuzzy_score(&query_lower, &entry.lower_path, &entry.lower_name)
            {
                let depth_bonus = 40u32.saturating_sub(entry.depth.saturating_mul(5));
                let recency = recency_bonus(entry.mtime_ms, now_ms);
                scored.push((base_score + depth_bonus + recency, entry));
            }
        }

        scored.sort_by(|(sa, ea), (sb, eb)| {
            sb.cmp(sa)
                .then_with(|| ea.depth.cmp(&eb.depth))
                .then_with(|| eb.mtime_ms.cmp(&ea.mtime_ms))
                .then_with(|| ea.rel_path.cmp(&eb.rel_path))
        });

        scored
            .into_iter()
            .take(limit)
            .map(|(score, entry)| WorkspaceFileMatch {
                rel_path: entry.rel_path.clone(),
                is_dir: entry.is_dir,
                score,
            })
            .collect()
    }

    fn get_or_build_entries(&self, worktree_root: &Path) -> Vec<IndexedEntry> {
        let key = canonical_root_or_fallback(worktree_root);
        {
            let guard = self.caches.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(cached) = guard.get(&key)
                && cached.built_at.elapsed() < INDEX_CACHE_TTL
            {
                return cached.entries.clone();
            }
        }

        let entries = scan_workspace_entries(&key);
        let mut guard = self.caches.lock().unwrap_or_else(|e| e.into_inner());
        guard.insert(
            key,
            CachedWorkspaceIndex {
                built_at: Instant::now(),
                entries: entries.clone(),
            },
        );
        entries
    }
}

/// Parses an `@` query string with optional line-range suffix (`:L10-L40`, `:10-40`, `:L10`, `:10`).
pub fn parse_mention_query(raw: &str) -> (String, Option<u32>, Option<u32>) {
    let trimmed = raw.trim().trim_start_matches('@');
    if let Some((path_part, range_part)) = trimmed.rsplit_once(':')
        && !path_part.is_empty()
        && let Some((start, end)) = parse_line_range_suffix(range_part)
    {
        return (path_part.to_owned(), Some(start), end);
    }
    (trimmed.to_owned(), None, None)
}

fn parse_line_range_suffix(s: &str) -> Option<(u32, Option<u32>)> {
    let clean = s.trim();
    if clean.is_empty() {
        return None;
    }
    if let Some((a, b)) = clean.split_once('-') {
        let start = a.trim_start_matches(['L', 'l']).parse::<u32>().ok()?;
        if start == 0 {
            return None;
        }
        if b.trim().is_empty() {
            return Some((start, None));
        }
        let end = b.trim_start_matches(['L', 'l']).parse::<u32>().ok()?;
        let normalized_end = end.max(start);
        return Some((start, Some(normalized_end)));
    }
    let single = clean.trim_start_matches(['L', 'l']).parse::<u32>().ok()?;
    if single == 0 {
        return None;
    }
    Some((single, Some(single)))
}

/// Truncates `s` to at most `max_bytes` strictly on a valid UTF-8 scalar boundary (zero panics on CJK).
pub fn truncate_utf8_at_char_boundary(s: &str, max_bytes: usize) -> (&str, bool) {
    if s.len() <= max_bytes {
        return (s, false);
    }
    let mut end = max_bytes.min(s.len());
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    (&s[..end], true)
}

/// Output of budgeted `@file`/`@dir` context expansion prior to `HarnessAdapter::run_turn`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpandedMentions {
    pub context_block: String,
    pub missing_paths: Vec<String>,
}

/// Expands up to `10` `@file`/`@dir` mentions under strict security & budget guards (`FD-2` §2.2).
pub fn expand_context_mentions(
    worktree_root: &Path,
    mentions: &[ContextMention],
    redactor: &SecretRedactor,
    host_id: Option<&str>,
    harness: Option<HarnessKind>,
) -> Result<ExpandedMentions, AppError> {
    if mentions.len() > MAX_MENTIONS_PER_TURN {
        return Err(AppError::from_code(
            ErrorCode::MentionLimitExceeded,
            host_id.map(str::to_owned),
            harness,
        ));
    }
    if mentions.is_empty() {
        return Ok(ExpandedMentions {
            context_block: String::new(),
            missing_paths: Vec::new(),
        });
    }

    let canonical_root = dunce::canonicalize(worktree_root).map_err(|_| {
        let mut err = AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            host_id.map(str::to_owned),
            harness,
        );
        err.summary = "工作区根目录不存在或不可访问".to_owned();
        err
    })?;

    let mut sections: Vec<String> = Vec::with_capacity(mentions.len());
    let mut missing_paths: Vec<String> = Vec::new();

    for mention in mentions {
        let normalized_rel =
            validate_safe_relative_path(&mention.rel_path, redactor, host_id, harness)?;
        let safe_rel = redactor.redact_cow(&normalized_rel).into_owned();
        let candidate = canonical_root.join(&normalized_rel);

        // Verify no parent symlink or target symlink escapes `canonical_root` (`CS-10`)
        ensure_within_root(
            &canonical_root,
            &candidate,
            &normalized_rel,
            redactor,
            host_id,
            harness,
        )?;

        if !candidate.exists() {
            missing_paths.push(safe_rel.clone());
            sections.push(format!("[注：用户引用的 {safe_rel} 当前在磁盘不存在]"));
            continue;
        }

        let canonical_target = dunce::canonicalize(&candidate).map_err(|_| {
            let mut err = AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                host_id.map(str::to_owned),
                harness,
            );
            err.summary = format!("无法解析引用路径：{safe_rel}");
            err
        })?;
        if !canonical_target.starts_with(&canonical_root) {
            return Err(path_traversal_error(
                &normalized_rel,
                redactor,
                host_id,
                harness,
            ));
        }

        let meta = std::fs::metadata(&canonical_target).map_err(|_| {
            let mut err = AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                host_id.map(str::to_owned),
                harness,
            );
            err.summary = format!("无法读取引用文件元信息：{safe_rel}");
            err
        })?;

        if mention.is_dir || meta.is_dir() {
            let tree = expand_directory_tree(&canonical_target, &normalized_rel);
            sections.push(tree);
        } else {
            let snippet = expand_single_file(
                &canonical_target,
                &normalized_rel,
                meta.len(),
                mention.start_line,
                mention.end_line,
            );
            sections.push(snippet);
        }
    }

    let combined = format!(
        "<referenced_context>\n{}\n</referenced_context>",
        sections.join("\n\n")
    );
    let scrubbed = redactor.redact_cow(&combined).into_owned();
    Ok(ExpandedMentions {
        context_block: scrubbed,
        missing_paths,
    })
}

fn expand_single_file(
    path: &Path,
    rel_path: &str,
    disk_len: u64,
    start_line: Option<u32>,
    end_line: Option<u32>,
) -> String {
    let Ok(file) = File::open(path) else {
        return format!("[注：无法打开引用文件 {rel_path}]");
    };

    let mut raw = Vec::new();
    let mut bounded = file.take((MAX_READ_BYTES_FOR_EXPANSION + 1) as u64);
    if bounded.read_to_end(&mut raw).is_err() {
        return format!("[注：读取引用文件 {rel_path} 失败]");
    }
    let hit_read_cap = raw.len() > MAX_READ_BYTES_FOR_EXPANSION;
    if hit_read_cap {
        raw.truncate(MAX_READ_BYTES_FOR_EXPANSION);
    }

    // Binary file guard
    let probe_len = raw.len().min(8192);
    if raw[..probe_len].contains(&0) {
        return format!("[注：{rel_path} 为二进制文件（{disk_len} B），已跳过源码内联]");
    }

    let text = String::from_utf8_lossy(&raw);

    // Explicit `:Lstart-Lend` slice path
    if let Some(req_start) = start_line {
        let start_idx = req_start.saturating_sub(1) as usize;
        let all_lines: Vec<&str> = text.lines().collect();
        let total_lines = all_lines.len();
        let end_idx = end_line
            .map(|e| (e as usize).min(total_lines))
            .unwrap_or(total_lines)
            .max(start_idx.min(total_lines));
        let slice = if start_idx < total_lines {
            all_lines[start_idx..end_idx].join("\n")
        } else {
            String::new()
        };
        let (safe_slice, truncated) = truncate_utf8_at_char_boundary(&slice, MAX_INLINE_FILE_BYTES);
        let range_label = match end_line {
            Some(end) => format!("L{req_start}-L{end}"),
            None => format!("L{req_start}-EOF"),
        };
        let trunc_note = if truncated {
            "\n[行段内容超过 128 KiB 上限，已按 UTF-8 字符边界安全截断；请按需调用 Read 工具分段读取]"
        } else {
            ""
        };
        return format!(
            "### @{rel_path}:{range_label} (共 {total_lines} 行)\n```\n{safe_slice}\n```{trunc_note}"
        );
    }

    // Full file `> 128 KiB` -> degrade to first 64 lines + total line count + `Read` tool hint (`FD-2` §2.2)
    if disk_len > MAX_INLINE_FILE_BYTES as u64 || text.len() > MAX_INLINE_FILE_BYTES {
        let total_lines = count_lines_exact(path, &text, hit_read_cap);
        let preview_joined = text
            .lines()
            .take(OVERSIZED_PREVIEW_LINES)
            .collect::<Vec<_>>()
            .join("\n");
        let (safe_preview, _) =
            truncate_utf8_at_char_boundary(&preview_joined, MAX_INLINE_FILE_BYTES);
        return format!(
            "### @{rel_path}（概要模式 · 文件共 {total_lines} 行 / {disk_len} B）\n\
             [文件超过 128 KiB 上限，仅展示前 {OVERSIZED_PREVIEW_LINES} 行概要；请按需调用 Read 工具分段读取]\n\
             ```\n{safe_preview}\n```"
        );
    }

    let (safe_body, _) = truncate_utf8_at_char_boundary(&text, MAX_INLINE_FILE_BYTES);
    let total_lines = safe_body.lines().count();
    format!("### @{rel_path} (共 {total_lines} 行)\n```\n{safe_body}\n```")
}

fn count_lines_exact(path: &Path, already_loaded: &str, hit_read_cap: bool) -> usize {
    if !hit_read_cap {
        return already_loaded.lines().count();
    }
    let Ok(mut file) = File::open(path) else {
        return already_loaded.lines().count();
    };
    let mut buf = [0u8; 16 * 1024];
    let mut newlines = 0usize;
    let mut total_bytes = 0usize;
    let mut last_byte = 0u8;
    while let Ok(n) = file.read(&mut buf) {
        if n == 0 {
            break;
        }
        total_bytes += n;
        last_byte = buf[n - 1];
        newlines += buf[..n].iter().filter(|&&b| b == b'\n').count();
    }
    if total_bytes == 0 {
        0
    } else if last_byte == b'\n' {
        newlines
    } else {
        newlines + 1
    }
}

fn expand_directory_tree(dir_path: &Path, rel_dir: &str) -> String {
    let mut entries: Vec<(String, bool)> = Vec::new();
    let mut truncated = false;

    let mut builder = WalkBuilder::new(dir_path);
    builder
        .hidden(false)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .max_depth(Some(MAX_DIR_TREE_DEPTH))
        .filter_entry(|entry| {
            let name = entry.file_name().to_string_lossy();
            name != ".git"
        });

    for result in builder.build() {
        let Ok(dent) = result else { continue };
        if dent.depth() == 0 {
            continue;
        }
        let Ok(rel) = dent.path().strip_prefix(dir_path) else {
            continue;
        };
        let norm = normalize_rel_slashes(rel);
        if norm.is_empty() {
            continue;
        }
        let is_dir = dent.file_type().is_some_and(|ft| ft.is_dir());
        entries.push((norm, is_dir));
    }

    entries.sort_by(|a, b| a.0.cmp(&b.0));
    if entries.len() > MAX_DIR_TREE_ENTRIES {
        entries.truncate(MAX_DIR_TREE_ENTRIES);
        truncated = true;
    }

    let mut lines = Vec::with_capacity(entries.len() + 2);
    for (path, is_dir) in &entries {
        if *is_dir {
            lines.push(format!("- {path}/"));
        } else {
            lines.push(format!("- {path}"));
        }
    }
    let body = if lines.is_empty() {
        "（空目录）".to_owned()
    } else {
        lines.join("\n")
    };
    let trunc_note = if truncated {
        format!("\n[目录树已达 {MAX_DIR_TREE_ENTRIES} 项上限（最多 {MAX_DIR_TREE_DEPTH} 层），其余项已省略]")
    } else {
        String::new()
    };
    format!(
        "### @{rel_dir}/（目录树 · 最多 {MAX_DIR_TREE_DEPTH} 层 / 上限 {MAX_DIR_TREE_ENTRIES} 项，已过滤 .gitignore）\n{body}{trunc_note}"
    )
}

/// Validates that a client-supplied workspace relative path is strictly relative with zero `..` escapes.
pub fn validate_safe_relative_path(
    raw_rel: &str,
    redactor: &SecretRedactor,
    host_id: Option<&str>,
    harness: Option<HarnessKind>,
) -> Result<String, AppError> {
    let trimmed = raw_rel.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || trimmed.contains('\0')
    {
        return Err(path_traversal_error(raw_rel, redactor, host_id, harness));
    }
    // Reject Windows drive prefix like `C:\...` or `C:/...` on any OS
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(path_traversal_error(raw_rel, redactor, host_id, harness));
    }

    let normalized_slashes = trimmed.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for comp in Path::new(&normalized_slashes).components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_string_lossy();
                if s.is_empty() || s == "." || s == ".." {
                    return Err(path_traversal_error(raw_rel, redactor, host_id, harness));
                }
                parts.push(seg.to_str().ok_or_else(|| {
                    path_traversal_error(raw_rel, redactor, host_id, harness)
                })?);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(path_traversal_error(raw_rel, redactor, host_id, harness));
            }
        }
    }
    if parts.is_empty() {
        return Err(path_traversal_error(raw_rel, redactor, host_id, harness));
    }
    Ok(parts.join("/"))
}

fn ensure_within_root(
    canonical_root: &Path,
    candidate: &Path,
    display_rel: &str,
    redactor: &SecretRedactor,
    host_id: Option<&str>,
    harness: Option<HarnessKind>,
) -> Result<(), AppError> {
    // Walk up to the deepest existing ancestor to catch symlink escapes even for missing leaf files.
    // Never pass host absolute `candidate.display()` to errors (`CS-10`).
    let mut cursor = candidate.to_path_buf();
    while !cursor.exists() {
        if !cursor.pop() {
            return Err(path_traversal_error(display_rel, redactor, host_id, harness));
        }
    }
    let resolved = dunce::canonicalize(&cursor)
        .map_err(|_| path_traversal_error(display_rel, redactor, host_id, harness))?;
    if !resolved.starts_with(canonical_root) {
        return Err(path_traversal_error(display_rel, redactor, host_id, harness));
    }
    Ok(())
}

fn path_traversal_error(
    raw_rel: &str,
    redactor: &SecretRedactor,
    host_id: Option<&str>,
    harness: Option<HarnessKind>,
) -> AppError {
    let mut err = AppError::from_code(
        ErrorCode::InvalidProjectConfig,
        host_id.map(str::to_owned),
        harness,
    );
    let scrubbed = redactor.redact_cow(raw_rel);
    let preview: String = scrubbed.chars().take(80).collect();
    err.summary = format!("已拒绝越界引用路径（仅允许当前工作区内相对路径）：{preview}");
    err
}

fn scan_workspace_entries(root: &Path) -> Vec<IndexedEntry> {
    if !root.is_dir() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut builder = WalkBuilder::new(root);
    builder
        .hidden(false)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .filter_entry(|entry| {
            let name = entry.file_name().to_string_lossy();
            if name == ".git" {
                return false;
            }
            // Exclude internal binary asset drop directory from `@file` code search noise
            let path_str = entry.path().to_string_lossy().replace('\\', "/");
            !path_str.ends_with("/.agents/task/assets")
        });

    for result in builder.build() {
        if out.len() >= MAX_INDEXED_ENTRIES {
            break;
        }
        let Ok(dent) = result else { continue };
        if dent.depth() == 0 {
            continue;
        }
        let Ok(rel) = dent.path().strip_prefix(root) else {
            continue;
        };
        let rel_path = normalize_rel_slashes(rel);
        if rel_path.is_empty() {
            continue;
        }
        let is_dir = dent.file_type().is_some_and(|ft| ft.is_dir());
        let depth = dent.depth().min(u32::MAX as usize) as u32;
        let mtime_ms = dent
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let lower_path = rel_path.to_ascii_lowercase();
        let lower_name = lower_path
            .rsplit('/')
            .next()
            .unwrap_or(&lower_path)
            .to_owned();
        out.push(IndexedEntry {
            rel_path,
            lower_path,
            lower_name,
            is_dir,
            depth,
            mtime_ms,
        });
    }
    out
}

fn fuzzy_score(query: &str, path: &str, name: &str) -> Option<u32> {
    if name == query {
        return Some(1_000);
    }
    if path == query {
        return Some(980);
    }
    if name.starts_with(query) {
        return Some(860);
    }
    if let Some(pos) = name.find(query) {
        return Some(740u32.saturating_sub((pos as u32).min(100)));
    }
    if let Some(pos) = path.find(query) {
        return Some(620u32.saturating_sub((pos as u32).min(150)));
    }

    // Subsequence match with word-boundary & consecutive character boosts
    let q_bytes = query.as_bytes();
    let p_bytes = path.as_bytes();
    let mut qi = 0usize;
    let mut score = 200u32;
    let mut prev_match: Option<usize> = None;

    for (pi, &pb) in p_bytes.iter().enumerate() {
        if qi >= q_bytes.len() {
            break;
        }
        if pb == q_bytes[qi] {
            if let Some(prev) = prev_match
                && pi == prev + 1
            {
                score += 18;
            }
            if pi == 0 || matches!(p_bytes[pi - 1], b'/' | b'_' | b'-' | b'.') {
                score += 24;
            }
            prev_match = Some(pi);
            qi += 1;
        }
    }

    if qi == q_bytes.len() {
        let compactness = 80u32.saturating_sub((path.len().saturating_sub(query.len())) as u32);
        Some(score + compactness)
    } else {
        None
    }
}

fn recency_bonus(mtime_ms: u64, now_ms: u64) -> u32 {
    if mtime_ms == 0 || now_ms < mtime_ms {
        return 0;
    }
    let age_secs = (now_ms - mtime_ms) / 1000;
    if age_secs < 300 {
        32
    } else if age_secs < 3600 {
        20
    } else if age_secs < 86_400 {
        10
    } else {
        0
    }
}

fn current_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn canonical_root_or_fallback(path: &Path) -> PathBuf {
    dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn normalize_rel_slashes(rel: &Path) -> String {
    rel.components()
        .filter_map(|c| match c {
            Component::Normal(seg) => Some(seg.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}
