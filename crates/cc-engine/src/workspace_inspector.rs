//! L4 `WorkspaceInspector`: `notify 8.2.0` live dirty-path cache, `ignore::WalkParallel` +
//! `(len, mtime_ns)` + `BLAKE3` incremental fingerprinting, `imara-diff 0.2.0` Histogram diff,
//! Stage-1 `< 20 ms` warmed `syntect` viewport slicing (`SR-08` / `S-14`), and External IDE handoff.
//!
//! Strict invariants:
//! - Zero `unsafe`, zero `.unwrap()`/`.expect()`/`panic!` in production paths (`CS-01`).
//! - Zero `git2`/`cmake`: uses `notify` + `ignore::WalkParallel` + `blake3` + `imara-diff` +
//!   lightweight `git` CLI reads (`rev-parse HEAD`, `ls-files`, `show HEAD:<path>`) cached per `head_oid`.
//! - Binary files and lockfiles/snapshots (`Cargo.lock`, `pnpm-lock.yaml`, `*.snap`, etc.) are
//!   automatically marked `collapsed_by_default = true`.
//! - Strict path-traversal validation prevents escaping `worktree_root` for both diff viewports
//!   and external IDE launching.

use cc_crypto::SecretRedactor;
use cc_protocol::{
    AppError, ChangedFileSummary, DiffCommentItem, DiffSide, DiffSyntaxSpan, DiffViewport,
    ErrorCode, SyntaxTokenKind,
};
use ignore::WalkBuilder;
use imara_diff::{Algorithm, BasicLineDiffPrinter, Diff, InternedInput, UnifiedDiffConfig};
use notify::{Event as NotifyEvent, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, UNIX_EPOCH};
use syntect::parsing::{ParseState, Scope, ScopeStack, ScopeStackOp, SyntaxReference, SyntaxSet};

/// Default Stage-1 visible line window (`SR-08` / `S-14` §1.1).
pub const DEFAULT_DIFF_VIEWPORT_LINES: u32 = 80;
/// Maximum lines returned in a single viewport query to keep wire frames bounded.
pub const MAX_DIFF_VIEWPORT_LINES: u32 = 400;
/// Maximum file bytes scanned inline for text diff (files larger than 8 MiB collapse as oversized).
const MAX_INLINE_DIFF_BYTES: usize = 8 * 1024 * 1024;
/// Prefix probe size for NUL-byte binary file detection.
const BINARY_PROBE_BYTES: usize = 8192;

const WARMUP_EXTENSIONS: &[(&str, &str)] = &[
    ("rs", "pub fn warm(x: u64) -> Result<String, ()> { let s = \"ok\"; /* c */ Ok(s.into()) }\n"),
    ("js", "export async function warm(x) { const n = 42; return `ok ${x}`; // note\n}\n"),
    ("json", "{\"relPath\": \"src/lib.rs\", \"additions\": 128, \"ok\": true}\n"),
    ("css", ".cc-diff-row { color: var(--fg-primary); /* comment */ padding: 4px; }\n"),
    ("md", "# Heading\n\n`code` and **bold** text\n"),
    ("sh", "#!/usr/bin/env bash\nset -euo pipefail\necho \"warm\" 123\n"),
    ("py", "def warm(x: int) -> str:\n    # note\n    return f\"ok-{x}\"\n"),
];

fn lock_mutex<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    match m.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Supported external desktop editors and native OS file manager (`S-14` §1.3 & `S-07` preferences).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExternalIdeKind {
    Zed,
    Cursor,
    VsCode,
    RevealInFileManager,
}

impl ExternalIdeKind {
    pub fn from_pref(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "cursor" => Self::Cursor,
            "vscode" | "code" | "vs_code" => Self::VsCode,
            "finder" | "explorer" | "reveal" => Self::RevealInFileManager,
            _ => Self::Zed,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Zed => "Zed",
            Self::Cursor => "Cursor",
            Self::VsCode => "VS Code",
            Self::RevealInFileManager => {
                if cfg!(target_os = "windows") {
                    "资源管理器"
                } else {
                    "Finder"
                }
            }
        }
    }
}

/// Request describing an external IDE or file manager handoff target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalIdeOpenRequest {
    pub ide: ExternalIdeKind,
    pub worktree_root: PathBuf,
    pub rel_path: Option<String>,
    pub line_no: Option<u32>,
    pub host_id: Option<String>,
}

/// Seam for launching local Desktop IDEs (allows deterministic Fake in tests without spawning GUI apps).
pub trait ExternalIdeLauncher: Send + Sync {
    fn open(&self, req: &ExternalIdeOpenRequest) -> Result<(), AppError>;
}

/// Production Desktop IDE launcher using non-shell `Command::new` argv arrays.
#[derive(Debug, Default, Clone)]
pub struct SystemExternalIdeLauncher;

impl SystemExternalIdeLauncher {
    pub fn new() -> Self {
        Self
    }

    fn resolve_target_path(req: &ExternalIdeOpenRequest) -> Result<PathBuf, AppError> {
        let redactor = SecretRedactor::default();
        let redacted_host = req
            .host_id
            .as_deref()
            .map(|h| redactor.redact_cow(h).into_owned());
        if req.worktree_root.as_os_str().is_empty() {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                redacted_host,
                None,
            ));
        }
        let root = std::fs::canonicalize(&req.worktree_root).map_err(|_| {
            AppError::from_code(ErrorCode::InvalidProjectConfig, redacted_host.clone(), None)
        })?;
        if !root.is_dir() || root.to_string_lossy().starts_with('-') {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                redacted_host,
                None,
            ));
        }
        let Some(raw_rel) = req.rel_path.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(root);
        };
        let normalized_rel = validate_safe_worktree_rel_path(raw_rel).map_err(|_| {
            AppError::from_code(ErrorCode::InvalidProjectConfig, redacted_host.clone(), None)
        })?;
        if normalized_rel.starts_with('-')
            || normalized_rel.split('/').any(|seg| seg.starts_with('-'))
        {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                redacted_host,
                None,
            ));
        }
        let joined = root.join(&normalized_rel);
        let resolved = if joined.exists() {
            std::fs::canonicalize(&joined).map_err(|_| {
                AppError::from_code(ErrorCode::InvalidProjectConfig, redacted_host.clone(), None)
            })?
        } else {
            // Canonicalize deepest existing ancestor and reject any dangling symlink along the path
            // so deleted files or dangling symlinks cannot bypass `starts_with(&root)` (`CS-01`).
            let mut cursor = joined.as_path();
            let mut suffix_parts = Vec::new();
            while !cursor.exists() {
                if std::fs::symlink_metadata(cursor).is_ok_and(|m| m.file_type().is_symlink()) {
                    return Err(AppError::from_code(
                        ErrorCode::InvalidProjectConfig,
                        redacted_host,
                        None,
                    ));
                }
                if let Some(name) = cursor.file_name() {
                    suffix_parts.push(name.to_os_string());
                }
                let Some(parent) = cursor.parent() else {
                    return Err(AppError::from_code(
                        ErrorCode::InvalidProjectConfig,
                        redacted_host,
                        None,
                    ));
                };
                cursor = parent;
            }
            let mut base = std::fs::canonicalize(cursor).map_err(|_| {
                AppError::from_code(ErrorCode::InvalidProjectConfig, redacted_host.clone(), None)
            })?;
            if !base.starts_with(&root) {
                return Err(AppError::from_code(
                    ErrorCode::InvalidProjectConfig,
                    redacted_host,
                    None,
                ));
            }
            for part in suffix_parts.into_iter().rev() {
                base.push(part);
            }
            base
        };
        if !resolved.starts_with(&root) || resolved.to_string_lossy().starts_with('-') {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                redacted_host,
                None,
            ));
        }
        Ok(resolved)
    }

    fn build_invocation(
        ide: ExternalIdeKind,
        target: &Path,
        line_no: Option<u32>,
    ) -> Option<(String, Vec<String>)> {
        let target_str = target.to_string_lossy().into_owned();
        if target_str.is_empty() || target_str.starts_with('-') {
            return None;
        }
        let line_suffix = line_no.filter(|&l| l > 0);
        match ide {
            ExternalIdeKind::Zed => {
                let bin = find_binary_on_path("zed")?;
                let arg = match line_suffix {
                    Some(line) if target.is_file() => format!("{target_str}:{line}"),
                    _ => target_str,
                };
                Some((bin, vec!["--".to_owned(), arg]))
            }
            ExternalIdeKind::Cursor => {
                let bin = find_binary_on_path("cursor")?;
                if let Some(line) = line_suffix
                    && target.is_file()
                {
                    Some((bin, vec!["--goto".to_owned(), format!("{target_str}:{line}")]))
                } else {
                    Some((bin, vec!["--".to_owned(), target_str]))
                }
            }
            ExternalIdeKind::VsCode => {
                let bin = find_binary_on_path("code")?;
                if let Some(line) = line_suffix
                    && target.is_file()
                {
                    Some((bin, vec!["--goto".to_owned(), format!("{target_str}:{line}")]))
                } else {
                    Some((bin, vec!["--".to_owned(), target_str]))
                }
            }
            ExternalIdeKind::RevealInFileManager => {
                if cfg!(target_os = "macos") {
                    if target.is_file() {
                        Some(("open".to_owned(), vec!["-R".to_owned(), "--".to_owned(), target_str]))
                    } else {
                        Some(("open".to_owned(), vec!["--".to_owned(), target_str]))
                    }
                } else if cfg!(target_os = "windows") {
                    if target.is_file() {
                        Some((
                            "explorer.exe".to_owned(),
                            vec![format!("/select,{target_str}")],
                        ))
                    } else {
                        Some(("explorer.exe".to_owned(), vec![target_str]))
                    }
                } else {
                    let dir = if target.is_file() {
                        target
                            .parent()
                            .map(|p| p.to_string_lossy().into_owned())
                            .unwrap_or(target_str)
                    } else {
                        target_str
                    };
                    if dir.starts_with('-') {
                        return None;
                    }
                    let bin = find_binary_on_path("xdg-open")?;
                    Some((bin, vec![dir]))
                }
            }
        }
    }
}

impl ExternalIdeLauncher for SystemExternalIdeLauncher {
    fn open(&self, req: &ExternalIdeOpenRequest) -> Result<(), AppError> {
        let target = Self::resolve_target_path(req)?;
        let Some((program, args)) = Self::build_invocation(req.ide, &target, req.line_no) else {
            return Err(external_ide_not_found_error(req.ide, req.host_id.clone()));
        };
        Command::new(&program).args(&args).spawn().map_err(|_| {
            external_ide_not_found_error(req.ide, req.host_id.clone())
        })?;
        Ok(())
    }
}

/// Deterministic scripted IDE launcher for unit & integration tests (zero real GUI launches).
#[derive(Debug, Default)]
pub struct ScriptedExternalIdeLauncher {
    installed: Mutex<HashSet<ExternalIdeKind>>,
    launched: Mutex<Vec<ExternalIdeOpenRequest>>,
}

impl ScriptedExternalIdeLauncher {
    pub fn with_installed(ides: impl IntoIterator<Item = ExternalIdeKind>) -> Self {
        Self {
            installed: Mutex::new(ides.into_iter().collect()),
            launched: Mutex::new(Vec::new()),
        }
    }

    pub fn launched_requests(&self) -> Vec<ExternalIdeOpenRequest> {
        lock_mutex(&self.launched).clone()
    }
}

impl ExternalIdeLauncher for ScriptedExternalIdeLauncher {
    fn open(&self, req: &ExternalIdeOpenRequest) -> Result<(), AppError> {
        let _ = SystemExternalIdeLauncher::resolve_target_path(req)?;
        if !lock_mutex(&self.installed).contains(&req.ide) {
            return Err(external_ide_not_found_error(req.ide, req.host_id.clone()));
        }
        lock_mutex(&self.launched).push(req.clone());
        Ok(())
    }
}

pub fn external_ide_not_found_error(ide: ExternalIdeKind, host_id: Option<String>) -> AppError {
    let redactor = SecretRedactor::default();
    let redacted_host = host_id.map(|h| redactor.redact_cow(&h).into_owned());
    let mut err = AppError::from_code(ErrorCode::ExternalIdeNotFound, redacted_host, None);
    err.summary = format!(
        "未在本机找到已配置的 {}，请检查安装路径或更换默认编辑器",
        ide.display_name()
    );
    err
}

fn find_binary_on_path(bin_name: &str) -> Option<String> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        #[cfg(target_os = "windows")]
        {
            let lower = bin_name.to_ascii_lowercase();
            let has_win_ext = lower.ends_with(".exe")
                || lower.ends_with(".cmd")
                || lower.ends_with(".bat")
                || lower.ends_with(".com");
            if has_win_ext {
                let candidate = dir.join(bin_name);
                if candidate.is_file() {
                    return Some(candidate.to_string_lossy().into_owned());
                }
            } else {
                for ext in ["exe", "cmd", "bat", "com"] {
                    let win_cand = dir.join(format!("{bin_name}.{ext}"));
                    if win_cand.is_file() {
                        return Some(win_cand.to_string_lossy().into_owned());
                    }
                }
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let candidate = dir.join(bin_name);
            if candidate.is_file() {
                return Some(candidate.to_string_lossy().into_owned());
            }
        }
    }
    None
}

#[derive(Debug, Clone)]
struct CachedFileStat {
    len: u64,
    mtime_ns: u128,
    blake3_hex: String,
    is_binary: bool,
    collapsed_by_default: bool,
}

#[derive(Debug, Clone)]
struct CachedDiffDocument {
    head_oid: String,
    worktree_blake3_hex: String,
    is_binary: bool,
    collapsed_by_default: bool,
    additions: u32,
    deletions: u32,
    lines: Vec<String>,
    old_line_numbers: Vec<Option<u32>>,
    new_line_numbers: Vec<Option<u32>>,
}

#[derive(Debug, Default)]
struct WorktreeDiffCache {
    head_oid: Option<String>,
    tracked_files: HashSet<String>,
    head_blobs: HashMap<String, Option<Vec<u8>>>,
    file_stats: HashMap<String, CachedFileStat>,
    diffs: HashMap<String, CachedDiffDocument>,
    dirty_paths: HashSet<String>,
    needs_full_scan: bool,
}

/// Active `notify 8.2.0` live watcher handle (stops watching automatically on drop).
pub struct ActiveWorktreeWatch {
    _watcher: RecommendedWatcher,
}

/// Background-warmed `WorkspaceInspector` providing dirty-path diff caching and Stage-1 `< 20 ms`
/// viewport queries (`SR-08` / `S-14`).
pub struct WorkspaceInspector {
    caches: Arc<Mutex<HashMap<PathBuf, WorktreeDiffCache>>>,
    syntax_set: Arc<OnceLock<SyntaxSet>>,
    redactor: Arc<SecretRedactor>,
}

impl Default for WorkspaceInspector {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkspaceInspector {
    /// Creates a new `WorkspaceInspector` and immediately launches background `syntect` warmup.
    pub fn new() -> Self {
        let syntax_set = Arc::new(OnceLock::new());
        let bg = Arc::clone(&syntax_set);
        let _ = std::thread::Builder::new()
            .name("cc-engine-syntect-warmup".to_owned())
            .spawn(move || {
                let ps = build_and_warm_syntax_set();
                let _ = bg.set(ps);
            });
        Self {
            caches: Arc::new(Mutex::new(HashMap::new())),
            syntax_set,
            redactor: Arc::new(SecretRedactor::new()),
        }
    }

    /// Blocks until the background `syntect` grammar warmup completes (used in tests/benchmarks).
    pub fn wait_until_syntax_warm(&self) {
        let _ = self.syntax_set();
    }

    fn syntax_set(&self) -> &SyntaxSet {
        self.syntax_set.get_or_init(build_and_warm_syntax_set)
    }

    /// Marks specific relative paths dirty (triggered by `notify` watcher or post-tool write hook).
    pub fn mark_dirty_paths(&self, worktree_root: &Path, rel_paths: impl IntoIterator<Item = String>) {
        let key = canonical_or_original(worktree_root);
        let mut caches = lock_mutex(&self.caches);
        let entry = caches.entry(key).or_insert_with(|| WorktreeDiffCache {
            needs_full_scan: true,
            ..WorktreeDiffCache::default()
        });
        for rel in rel_paths {
            let normalized = rel.replace('\\', "/");
            if normalized == ".git/HEAD" || normalized == ".git/index" || normalized.starts_with(".git/refs/") {
                entry.head_oid = None;
                entry.needs_full_scan = true;
            } else if !normalized.is_empty()
                && !normalized.starts_with(".git/")
                && !normalized.starts_with(".agents/task/assets/")
                && let Ok(safe_rel) = validate_safe_worktree_rel_path(&normalized)
            {
                entry.dirty_paths.insert(safe_rel);
            }
        }
    }

    /// Attaches a real `notify 8.2.0` recursive filesystem watcher to `worktree_root`.
    /// When tracked or working-tree files mutate, marks only the affected paths dirty, computes
    /// updated `ChangedFileSummary` list, and invokes `on_updated` with the latest snapshot.
    pub fn watch_worktree<F>(
        self: &Arc<Self>,
        worktree_root: &Path,
        on_updated: F,
    ) -> Result<ActiveWorktreeWatch, AppError>
    where
        F: Fn(Vec<ChangedFileSummary>) + Send + Sync + 'static,
    {
        let root_canonical = canonical_or_original(worktree_root);
        let root_for_cb = root_canonical.clone();
        let inspector = Arc::clone(self);
        let callback = Arc::new(on_updated);

        let mut watcher = notify::recommended_watcher(move |res: Result<NotifyEvent, notify::Error>| {
            let Ok(ev) = res else {
                return;
            };
            let mut dirty = Vec::new();
            for path in ev.paths {
                let norm = canonical_or_original(&path);
                let rel = norm
                    .strip_prefix(&root_for_cb)
                    .ok()
                    .or_else(|| path.strip_prefix(&root_for_cb).ok());
                if let Some(rel_path) = rel {
                    let s = rel_path.to_string_lossy().replace('\\', "/");
                    if s.is_empty() {
                        continue;
                    }
                    if s.starts_with(".git/")
                        && s != ".git/HEAD"
                        && s != ".git/index"
                        && !s.starts_with(".git/refs/")
                    {
                        continue;
                    }
                    dirty.push(s);
                }
            }
            if dirty.is_empty() {
                return;
            }
            inspector.mark_dirty_paths(&root_for_cb, dirty);
            if let Ok(changed) = inspector.list_changed_files(&root_for_cb) {
                callback(changed);
            }
        })
        .map_err(|_| AppError::from_code(ErrorCode::InternalError, None, None))?;

        watcher
            .watch(&root_canonical, RecursiveMode::Recursive)
            .map_err(|_| AppError::from_code(ErrorCode::InternalError, None, None))?;

        // Prime initial snapshot so subsequent `notify` edits only re-hash dirty paths!
        let _ = self.list_changed_files(&root_canonical);

        Ok(ActiveWorktreeWatch { _watcher: watcher })
    }

    /// Lists changed files in `worktree_root` relative to `HEAD`, reusing `(len, mtime_ns)` and
    /// `BLAKE3` caches so steady-state refreshes after `notify` events only re-diff dirty paths.
    pub fn list_changed_files(
        &self,
        worktree_root: &Path,
    ) -> Result<Vec<ChangedFileSummary>, AppError> {
        let root = canonical_or_original(worktree_root);
        let current_head = read_git_head_oid(&root);

        // Determine whether we need a full `ignore::WalkParallel` scan or only incremental dirty refresh
        let (run_full_scan, pending_dirty) = {
            let mut caches = lock_mutex(&self.caches);
            let cache = caches.entry(root.clone()).or_insert_with(|| WorktreeDiffCache {
                needs_full_scan: true,
                ..WorktreeDiffCache::default()
            });
            let head_changed = cache.head_oid != current_head;
            if head_changed {
                cache.head_oid = current_head.clone();
                cache.tracked_files = read_git_tracked_files(&root);
                cache.head_blobs.clear();
                cache.diffs.clear();
                cache.needs_full_scan = true;
            }
            let full = cache.needs_full_scan;
            let dirty: Vec<String> = cache.dirty_paths.drain().collect();
            cache.needs_full_scan = false;
            (full, dirty)
        };

        let head_oid_str = current_head.unwrap_or_else(|| "UNBORN".to_owned());

        if run_full_scan {
            let scanned = parallel_scan_worktree(&root);
            let mut caches = lock_mutex(&self.caches);
            if let Some(cache) = caches.get_mut(&root) {
                // Remove deleted files from file_stats
                cache.file_stats.retain(|path, _| scanned.contains_key(path));
                for (rel_path, (len, mtime_ns)) in scanned {
                    let unchanged = cache
                        .file_stats
                        .get(&rel_path)
                        .is_some_and(|st| st.len == len && st.mtime_ns == mtime_ns);
                    if !unchanged
                        && let Some(stat) = compute_file_stat(&root, &rel_path, len, mtime_ns)
                    {
                        cache.file_stats.insert(rel_path.clone(), stat);
                        cache.diffs.remove(&rel_path);
                    }
                }
            }
        } else if !pending_dirty.is_empty() {
            let mut caches = lock_mutex(&self.caches);
            if let Some(cache) = caches.get_mut(&root) {
                for rel_path in pending_dirty {
                    let is_tracked = cache.tracked_files.contains(&rel_path);
                    if !is_tracked && is_ignored_or_excluded_rel_path(&root, &rel_path) {
                        cache.file_stats.remove(&rel_path);
                        cache.diffs.remove(&rel_path);
                        continue;
                    }
                    if ensure_no_symlink_in_worktree_rel_path(&root, &rel_path).is_err() {
                        cache.file_stats.remove(&rel_path);
                        cache.diffs.remove(&rel_path);
                        continue;
                    }
                    let full_path = root.join(&rel_path);
                    match std::fs::symlink_metadata(&full_path) {
                        Ok(meta) if !meta.file_type().is_symlink() && meta.is_file() => {
                            let len = meta.len();
                            let mtime_ns = meta
                                .modified()
                                .ok()
                                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                                .map(|d| d.as_nanos())
                                .unwrap_or(0);
                            if let Some(stat) = compute_file_stat(&root, &rel_path, len, mtime_ns) {
                                cache.file_stats.insert(rel_path.clone(), stat);
                                cache.diffs.remove(&rel_path);
                            }
                        }
                        _ => {
                            cache.file_stats.remove(&rel_path);
                            cache.diffs.remove(&rel_path);
                        }
                    }
                }
            }
        }

        // Compute summaries across tracked + working-tree files
        let mut summaries = BTreeMap::<String, ChangedFileSummary>::new();
        let mut caches = lock_mutex(&self.caches);
        let Some(cache) = caches.get_mut(&root) else {
            return Ok(Vec::new());
        };

        let mut candidate_paths: HashSet<String> = cache.tracked_files.clone();
        for p in cache.file_stats.keys() {
            candidate_paths.insert(p.clone());
        }

        for rel_path in candidate_paths {
            let is_tracked = cache.tracked_files.contains(&rel_path);
            let work_stat = cache.file_stats.get(&rel_path).cloned();

            match (is_tracked, work_stat) {
                // Deleted tracked file
                (true, None) => {
                    let head_bytes = load_or_cache_head_blob(
                        &root,
                        &head_oid_str,
                        &rel_path,
                        &mut cache.head_blobs,
                    );
                    let is_binary = head_bytes
                        .as_deref()
                        .is_some_and(|b| is_binary_content(&rel_path, b));
                    let collapsed_by_default =
                        is_binary || is_collapsed_by_default_filename(&rel_path);
                    let doc = get_or_build_diff_doc(
                        cache,
                        &head_oid_str,
                        &rel_path,
                        head_bytes.as_deref(),
                        None,
                        "DELETED",
                        is_binary,
                        collapsed_by_default,
                        &self.redactor,
                    );
                    summaries.insert(
                        rel_path.clone(),
                        ChangedFileSummary {
                            rel_path: self.redactor.redact_cow(&rel_path).into_owned(),
                            status: self.redactor.redact_cow("D").into_owned(),
                            additions: doc.additions,
                            deletions: doc.deletions,
                            is_binary: doc.is_binary,
                            collapsed_by_default: doc.collapsed_by_default,
                            blake3_hex: self.redactor.redact_cow(&doc.worktree_blake3_hex).into_owned(),
                        },
                    );
                }
                // Added (untracked) file
                (false, Some(stat)) => {
                    let work_bytes = if stat.is_binary || stat.len as usize > MAX_INLINE_DIFF_BYTES {
                        None
                    } else {
                        std::fs::read(root.join(&rel_path)).ok()
                    };
                    let doc = get_or_build_diff_doc(
                        cache,
                        &head_oid_str,
                        &rel_path,
                        None,
                        work_bytes.as_deref(),
                        &stat.blake3_hex,
                        stat.is_binary,
                        stat.collapsed_by_default,
                        &self.redactor,
                    );
                    summaries.insert(
                        rel_path.clone(),
                        ChangedFileSummary {
                            rel_path: self.redactor.redact_cow(&rel_path).into_owned(),
                            status: self.redactor.redact_cow("A").into_owned(),
                            additions: doc.additions,
                            deletions: doc.deletions,
                            is_binary: doc.is_binary,
                            collapsed_by_default: doc.collapsed_by_default,
                            blake3_hex: self.redactor.redact_cow(&stat.blake3_hex).into_owned(),
                        },
                    );
                }
                // Modified tracked file (compare against HEAD blob)
                (true, Some(stat)) => {
                    let head_bytes = load_or_cache_head_blob(
                        &root,
                        &head_oid_str,
                        &rel_path,
                        &mut cache.head_blobs,
                    );
                    let head_hash = head_bytes
                        .as_deref()
                        .map(|b| blake3::hash(b).to_hex().to_string())
                        .unwrap_or_default();
                    if head_hash == stat.blake3_hex {
                        cache.diffs.remove(&rel_path);
                        continue;
                    }
                    let is_binary = stat.is_binary
                        || head_bytes
                            .as_deref()
                            .is_some_and(|b| is_binary_content(&rel_path, b));
                    let collapsed_by_default =
                        is_binary || stat.collapsed_by_default;
                    let work_bytes = if is_binary || stat.len as usize > MAX_INLINE_DIFF_BYTES {
                        None
                    } else {
                        std::fs::read(root.join(&rel_path)).ok()
                    };
                    let doc = get_or_build_diff_doc(
                        cache,
                        &head_oid_str,
                        &rel_path,
                        head_bytes.as_deref(),
                        work_bytes.as_deref(),
                        &stat.blake3_hex,
                        is_binary,
                        collapsed_by_default,
                        &self.redactor,
                    );
                    summaries.insert(
                        rel_path.clone(),
                        ChangedFileSummary {
                            rel_path: self.redactor.redact_cow(&rel_path).into_owned(),
                            status: self.redactor.redact_cow("M").into_owned(),
                            additions: doc.additions,
                            deletions: doc.deletions,
                            is_binary: doc.is_binary,
                            collapsed_by_default: doc.collapsed_by_default,
                            blake3_hex: self.redactor.redact_cow(&stat.blake3_hex).into_owned(),
                        },
                    );
                }
                (false, None) => {}
            }
        }

        Ok(summaries.into_values().collect())
    }

    /// Two-stage viewport-first diff query (`SR-08` < 20 ms first paint):
    /// slices `[start_line .. start_line + count)` from the cached `imara-diff` document and runs
    /// warmed `syntect` tokenization ONLY on the returned visible lines.
    pub fn get_diff_viewport(
        &self,
        worktree_root: &Path,
        rel_path: &str,
        start_line: u32,
        count: u32,
    ) -> Result<DiffViewport, AppError> {
        let normalized_rel = validate_safe_worktree_rel_path(rel_path)
            .map_err(|_| AppError::from_code(ErrorCode::InvalidProjectConfig, None, None))?;
        let root = canonical_or_original(worktree_root);
        ensure_no_symlink_in_worktree_rel_path(&root, &normalized_rel)?;
        let clamped_count = if count == 0 {
            DEFAULT_DIFF_VIEWPORT_LINES
        } else {
            count.min(MAX_DIFF_VIEWPORT_LINES)
        };

        // Ensure cache is populated for `normalized_rel`
        let cached_doc = {
            let caches = lock_mutex(&self.caches);
            caches
                .get(&root)
                .and_then(|c| c.diffs.get(&normalized_rel))
                .cloned()
        };
        let doc = match cached_doc {
            Some(d) => d,
            None => {
                let _ = self.list_changed_files(&root)?;
                let caches = lock_mutex(&self.caches);
                caches
                    .get(&root)
                    .and_then(|c| c.diffs.get(&normalized_rel))
                    .cloned()
                    .unwrap_or(CachedDiffDocument {
                        head_oid: String::new(),
                        worktree_blake3_hex: String::new(),
                        is_binary: false,
                        collapsed_by_default: false,
                        additions: 0,
                        deletions: 0,
                        lines: Vec::new(),
                        old_line_numbers: Vec::new(),
                        new_line_numbers: Vec::new(),
                    })
            }
        };

        let redacted_rel = self.redactor.redact_cow(&normalized_rel).into_owned();
        let total_lines = doc.lines.len() as u32;
        if doc.is_binary || total_lines == 0 {
            return Ok(DiffViewport {
                rel_path: redacted_rel,
                start_line: 0,
                total_lines,
                lines: Vec::new(),
                old_line_numbers: Vec::new(),
                new_line_numbers: Vec::new(),
                is_binary: doc.is_binary,
                collapsed_by_default: doc.collapsed_by_default,
                highlighted_tokens_json: None,
            });
        }

        let start = (start_line as usize).min(doc.lines.len());
        let end = start.saturating_add(clamped_count as usize).min(doc.lines.len());
        let slice_lines = doc.lines[start..end].to_vec();
        let slice_old = doc.old_line_numbers[start..end].to_vec();
        let slice_new = doc.new_line_numbers[start..end].to_vec();

        let spans = highlight_diff_lines_with_set(self.syntax_set(), &normalized_rel, &slice_lines);
        let highlighted_tokens_json = serde_json::to_string(&spans).ok();

        Ok(DiffViewport {
            rel_path: redacted_rel,
            start_line: start as u32,
            total_lines,
            lines: slice_lines,
            old_line_numbers: slice_old,
            new_line_numbers: slice_new,
            is_binary: doc.is_binary,
            collapsed_by_default: doc.collapsed_by_default,
            highlighted_tokens_json,
        })
    }

    /// Direct pure-memory 10k-line diff + Stage-1 viewport builder (used for deterministic benchmarking
    /// and unit testing of `SR-08` without spawning git).
    pub fn compute_viewport_from_texts(
        &self,
        rel_path: &str,
        before: &str,
        after: &str,
        start_line: u32,
        count: u32,
    ) -> DiffViewport {
        let built = build_unified_diff_lines(before, after, &self.redactor);
        let total_lines = built.lines.len() as u32;
        let clamped_count = if count == 0 {
            DEFAULT_DIFF_VIEWPORT_LINES
        } else {
            count.min(MAX_DIFF_VIEWPORT_LINES)
        };
        let start = (start_line as usize).min(built.lines.len());
        let end = start.saturating_add(clamped_count as usize).min(built.lines.len());
        let slice_lines = built.lines[start..end].to_vec();
        let slice_old = built.old_line_numbers[start..end].to_vec();
        let slice_new = built.new_line_numbers[start..end].to_vec();
        let spans = highlight_diff_lines_with_set(self.syntax_set(), rel_path, &slice_lines);
        DiffViewport {
            rel_path: self.redactor.redact_cow(rel_path).into_owned(),
            start_line: start as u32,
            total_lines,
            lines: slice_lines,
            old_line_numbers: slice_old,
            new_line_numbers: slice_new,
            is_binary: false,
            collapsed_by_default: is_collapsed_by_default_filename(rel_path),
            highlighted_tokens_json: serde_json::to_string(&spans).ok(),
        }
    }
}

/// Formats a batch of inline diff review comments into a structured Chinese rework instruction
/// grouped cleanly by file path and line number (`S-14` §1.2 & §3).
pub fn format_diff_comments_rework_prompt(comments: &[DiffCommentItem]) -> String {
    let mut grouped: BTreeMap<&str, Vec<&DiffCommentItem>> = BTreeMap::new();
    for item in comments {
        grouped.entry(item.rel_path.as_str()).or_default().push(item);
    }
    let mut out = format!(
        "请根据以下 {} 条代码 Diff 行内审阅意见进行精准修改与返工，完成后运行相关测试验证：\n",
        comments.len()
    );
    for (rel_path, mut items) in grouped {
        items.sort_by_key(|c| (c.line_no, c.created_at_ms));
        out.push_str(&format!("\n### 文件 `{rel_path}`\n"));
        for c in items {
            let side_label = match c.side {
                DiffSide::Old => "旧代码行",
                DiffSide::New => "新代码行",
            };
            out.push_str(&format!(
                "- 第 {} 行（{}）：{}\n",
                c.line_no,
                side_label,
                c.body.trim()
            ));
        }
    }
    out
}

/// Rejects any symlink segment along `root.join(normalized_rel)` so diff inspection can never
/// follow a symlink escaping `worktree_root` (`S-33` §一 #1 / `CS-10`).
pub(crate) fn ensure_no_symlink_in_worktree_rel_path(
    root: &Path,
    normalized_rel: &str,
) -> Result<(), AppError> {
    let mut cur = root.to_path_buf();
    for comp in Path::new(normalized_rel).components() {
        match comp {
            Component::Normal(seg) => {
                cur.push(seg);
                if let Ok(meta) = std::fs::symlink_metadata(&cur)
                    && meta.file_type().is_symlink()
                {
                    return Err(AppError::from_code(
                        ErrorCode::InvalidProjectConfig,
                        None,
                        None,
                    )
                    .with_summary("检测到工作区符号链接逃逸，已拦截读取"));
                }
            }
            _ => {
                return Err(AppError::from_code(
                    ErrorCode::InvalidProjectConfig,
                    None,
                    None,
                ));
            }
        }
    }
    Ok(())
}

/// Validates a relative path inside a Task Worktree (rejects absolute paths, `..`, and NUL bytes).
pub fn validate_safe_worktree_rel_path(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim().replace('\\', "/");
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err("empty_or_nul");
    }
    if trimmed.starts_with('/')
        || trimmed
            .as_bytes()
            .get(1)
            .is_some_and(|b| *b == b':')
            && trimmed
                .as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_alphabetic())
    {
        return Err("absolute_path_forbidden");
    }
    let p = Path::new(&trimmed);
    if p.is_absolute() {
        return Err("absolute_path_forbidden");
    }
    let mut parts = Vec::new();
    for comp in p.components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(seg) => {
                let s = seg.to_str().ok_or("non_utf8")?;
                if s == ".git" {
                    return Err("dot_git_forbidden");
                }
                parts.push(s);
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err("traversal_forbidden");
            }
        }
    }
    if parts.is_empty() {
        return Err("empty_normalized");
    }
    Ok(parts.join("/"))
}

pub fn is_collapsed_by_default_filename(rel_path: &str) -> bool {
    let lower = rel_path.trim().replace('\\', "/").to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(lower.as_str());
    matches!(
        name,
        "cargo.lock"
            | "pnpm-lock.yaml"
            | "package-lock.json"
            | "yarn.lock"
            | "bun.lock"
            | "bun.lockb"
            | "poetry.lock"
            | "uv.lock"
            | "gemfile.lock"
            | "composer.lock"
    ) || name.ends_with(".snap")
        || name.ends_with(".min.js")
        || name.ends_with(".min.css")
}

pub fn is_binary_content(rel_path: &str, bytes: &[u8]) -> bool {
    let lower = rel_path.trim().to_ascii_lowercase();
    if [
        ".png", ".jpg", ".jpeg", ".webp", ".gif", ".ico", ".bmp", ".wasm", ".pdf", ".zip", ".gz",
        ".tar", ".tgz", ".7z", ".db", ".sqlite", ".sqlite3", ".ttf", ".otf", ".woff", ".woff2",
        ".mp4", ".mov", ".mp3", ".wav",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
    {
        return true;
    }
    let probe_len = bytes.len().min(BINARY_PROBE_BYTES);
    bytes[..probe_len].contains(&0)
}

fn canonical_or_original(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn read_git_head_oid(root: &Path) -> Option<String> {
    let out = Command::new("git")
        .args(["rev-parse", "--verify", "HEAD"])
        .current_dir(root)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if s.is_empty() { None } else { Some(s) }
}

fn read_git_tracked_files(root: &Path) -> HashSet<String> {
    let Ok(out) = Command::new("git")
        .args(["ls-files", "-z"])
        .current_dir(root)
        .output()
    else {
        return HashSet::new();
    };
    if !out.status.success() {
        return HashSet::new();
    }
    out.stdout
        .split(|&b| b == 0)
        .filter(|slice| !slice.is_empty())
        .map(|slice| String::from_utf8_lossy(slice).replace('\\', "/"))
        .collect()
}

fn load_or_cache_head_blob(
    root: &Path,
    head_oid: &str,
    rel_path: &str,
    cache: &mut HashMap<String, Option<Vec<u8>>>,
) -> Option<Vec<u8>> {
    if head_oid == "UNBORN" {
        return None;
    }
    if let Some(existing) = cache.get(rel_path) {
        return existing.clone();
    }
    let spec = format!("HEAD:{rel_path}");
    let blob = Command::new("git")
        .args(["show", &spec])
        .current_dir(root)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| o.stdout);
    cache.insert(rel_path.to_owned(), blob.clone());
    blob
}

fn is_ignored_or_excluded_rel_path(root: &Path, rel_path: &str) -> bool {
    let Ok(safe_rel) = validate_safe_worktree_rel_path(rel_path) else {
        return true;
    };
    if safe_rel.starts_with(".agents/task/assets/")
        || safe_rel == ".git"
        || safe_rel.starts_with(".git/")
    {
        return true;
    }
    let target = root.join(&safe_rel);
    if !target.exists() {
        return false;
    }
    // Descend strictly along the ancestor chain of `safe_rel` using the exact same `WalkBuilder`
    // configuration as `parallel_scan_worktree` so root `.gitignore`, nested `.gitignore` anchored/
    // slash patterns, linked Git Worktree `commondir/info/exclude`, and global gitignore match 1:1.
    let mut allowed_prefixes = HashSet::<String>::new();
    allowed_prefixes.insert(safe_rel.clone());
    let mut cur = Path::new(&safe_rel).parent();
    while let Some(p) = cur {
        let s = p.to_string_lossy().replace('\\', "/");
        if s.is_empty() {
            break;
        }
        allowed_prefixes.insert(s);
        cur = p.parent();
    }
    let root_buf = root.to_path_buf();
    let walker = WalkBuilder::new(root)
        .hidden(false)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .filter_entry(move |entry| {
            let name = entry.file_name().to_string_lossy();
            if name == ".git" {
                return false;
            }
            let Ok(rel) = entry.path().strip_prefix(&root_buf) else {
                return false;
            };
            let s = rel.to_string_lossy().replace('\\', "/");
            s.is_empty() || allowed_prefixes.contains(&s)
        })
        .build();

    for entry in walker.flatten() {
        if let Ok(rel) = entry.path().strip_prefix(root)
            && rel.to_string_lossy().replace('\\', "/") == safe_rel
        {
            return false;
        }
    }
    true
}

fn parallel_scan_worktree(root: &Path) -> HashMap<String, (u64, u128)> {
    let map = Arc::new(Mutex::new(HashMap::<String, (u64, u128)>::new()));
    let threads = std::thread::available_parallelism()
        .map(|n| n.get().min(8))
        .unwrap_or(4);

    WalkBuilder::new(root)
        .hidden(false)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .filter_entry(|entry| {
            let name = entry.file_name().to_string_lossy();
            name != ".git"
        })
        .threads(threads)
        .build_parallel()
        .run(|| {
            let map = Arc::clone(&map);
            let root_buf = root.to_path_buf();
            Box::new(move |entry| {
                if let Ok(e) = entry
                    && e.file_type().is_some_and(|ft| ft.is_file())
                    && let Ok(meta) = e.metadata()
                    && let Ok(rel) = e.path().strip_prefix(&root_buf)
                {
                    let rel_str = rel.to_string_lossy().replace('\\', "/");
                    if !rel_str.is_empty() && !rel_str.starts_with(".agents/task/assets/") {
                        let mtime_ns = meta
                            .modified()
                            .ok()
                            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                            .map(|d| d.as_nanos())
                            .unwrap_or(0);
                        lock_mutex(&map).insert(rel_str, (meta.len(), mtime_ns));
                    }
                }
                ignore::WalkState::Continue
            })
        });

    let guard = lock_mutex(&map);
    guard.clone()
}

fn compute_file_stat(
    root: &Path,
    rel_path: &str,
    len: u64,
    mtime_ns: u128,
) -> Option<CachedFileStat> {
    let full = root.join(rel_path);
    let mut hasher = blake3::Hasher::new();
    let mut file = std::fs::File::open(&full).ok()?;
    let mut probe = Vec::with_capacity(BINARY_PROBE_BYTES);
    let mut buf = [0u8; 16384];
    loop {
        let n = std::io::Read::read(&mut file, &mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        if probe.len() < BINARY_PROBE_BYTES {
            let take = (BINARY_PROBE_BYTES - probe.len()).min(n);
            probe.extend_from_slice(&buf[..take]);
        }
    }
    let is_binary = is_binary_content(rel_path, &probe);
    let collapsed_by_default = is_binary
        || (len as usize > MAX_INLINE_DIFF_BYTES)
        || is_collapsed_by_default_filename(rel_path);
    Some(CachedFileStat {
        len,
        mtime_ns,
        blake3_hex: hasher.finalize().to_hex().to_string(),
        is_binary,
        collapsed_by_default,
    })
}

struct BuiltDiffLines {
    additions: u32,
    deletions: u32,
    lines: Vec<String>,
    old_line_numbers: Vec<Option<u32>>,
    new_line_numbers: Vec<Option<u32>>,
}

#[allow(clippy::too_many_arguments)]
fn get_or_build_diff_doc(
    cache: &mut WorktreeDiffCache,
    head_oid: &str,
    rel_path: &str,
    before_bytes: Option<&[u8]>,
    after_bytes: Option<&[u8]>,
    worktree_blake3_hex: &str,
    is_binary: bool,
    collapsed_by_default: bool,
    redactor: &SecretRedactor,
) -> CachedDiffDocument {
    if let Some(existing) = cache.diffs.get(rel_path)
        && existing.head_oid == head_oid
        && existing.worktree_blake3_hex == worktree_blake3_hex
    {
        return existing.clone();
    }

    let doc = if is_binary {
        CachedDiffDocument {
            head_oid: head_oid.to_owned(),
            worktree_blake3_hex: worktree_blake3_hex.to_owned(),
            is_binary: true,
            collapsed_by_default: true,
            additions: 0,
            deletions: 0,
            lines: Vec::new(),
            old_line_numbers: Vec::new(),
            new_line_numbers: Vec::new(),
        }
    } else {
        let before_str = before_bytes
            .map(|b| String::from_utf8_lossy(b))
            .unwrap_or_default();
        let after_str = after_bytes
            .map(|b| String::from_utf8_lossy(b))
            .unwrap_or_default();
        let built = build_unified_diff_lines(&before_str, &after_str, redactor);
        CachedDiffDocument {
            head_oid: head_oid.to_owned(),
            worktree_blake3_hex: worktree_blake3_hex.to_owned(),
            is_binary: false,
            collapsed_by_default,
            additions: built.additions,
            deletions: built.deletions,
            lines: built.lines,
            old_line_numbers: built.old_line_numbers,
            new_line_numbers: built.new_line_numbers,
        }
    };

    cache.diffs.insert(rel_path.to_owned(), doc.clone());
    doc
}

fn build_unified_diff_lines(before: &str, after: &str, redactor: &SecretRedactor) -> BuiltDiffLines {
    let input = InternedInput::new(before, after);
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);
    let unified = diff
        .unified_diff(
            &BasicLineDiffPrinter(&input.interner),
            UnifiedDiffConfig::default(),
            &input,
        )
        .to_string();

    let mut lines = Vec::new();
    let mut old_nums = Vec::new();
    let mut new_nums = Vec::new();
    let mut additions = 0u32;
    let mut deletions = 0u32;
    let mut cur_old = 1u32;
    let mut cur_new = 1u32;

    for raw in unified.lines() {
        let safe_line = redactor.redact_cow(raw).into_owned();
        if let Some((old_start, new_start)) = parse_hunk_header_starts(&safe_line) {
            cur_old = old_start;
            cur_new = new_start;
            lines.push(safe_line);
            old_nums.push(None);
            new_nums.push(None);
        } else if safe_line.starts_with('+') {
            additions = additions.saturating_add(1);
            lines.push(safe_line);
            old_nums.push(None);
            new_nums.push(Some(cur_new));
            cur_new = cur_new.saturating_add(1);
        } else if safe_line.starts_with('-') {
            deletions = deletions.saturating_add(1);
            lines.push(safe_line);
            old_nums.push(Some(cur_old));
            new_nums.push(None);
            cur_old = cur_old.saturating_add(1);
        } else if safe_line.starts_with(' ') {
            lines.push(safe_line);
            old_nums.push(Some(cur_old));
            new_nums.push(Some(cur_new));
            cur_old = cur_old.saturating_add(1);
            cur_new = cur_new.saturating_add(1);
        } else {
            lines.push(safe_line);
            old_nums.push(None);
            new_nums.push(None);
        }
    }

    BuiltDiffLines {
        additions,
        deletions,
        lines,
        old_line_numbers: old_nums,
        new_line_numbers: new_nums,
    }
}

fn parse_hunk_header_starts(line: &str) -> Option<(u32, u32)> {
    let rest = line.strip_prefix("@@ -")?;
    let (old_part, after_space) = rest.split_once(" +")?;
    let old_num_str = old_part.split(',').next()?;
    let new_part = after_space.split_whitespace().next()?;
    let new_num_str = new_part.split(',').next()?;
    let old_start: u32 = old_num_str.parse().ok()?;
    let new_start: u32 = new_num_str.parse().ok()?;
    Some((old_start.max(1), new_start.max(1)))
}

fn build_and_warm_syntax_set() -> SyntaxSet {
    let ps = SyntaxSet::load_defaults_newlines();
    for (ext, sample) in WARMUP_EXTENSIONS {
        if let Some(syntax) = ps.find_syntax_by_extension(ext) {
            let mut state = ParseState::new(syntax);
            let mut stack = ScopeStack::new();
            for line in sample.split_inclusive('\n') {
                if let Ok(ops) = state.parse_line(line, &ps) {
                    for (_pos, op) in ops {
                        let _ = stack.apply(&op);
                    }
                }
            }
        }
    }
    ps
}

fn resolve_syntax_for_path<'a>(ps: &'a SyntaxSet, rel_path: &str) -> &'a SyntaxReference {
    let ext = Path::new(rel_path)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase());
    let mapped_ext = match ext.as_deref() {
        Some("ts" | "tsx" | "mts" | "cts" | "jsx" | "mjs" | "cjs") => Some("js"),
        Some("toml") => Some("yaml"),
        other => other,
    };
    if let Some(e) = mapped_ext
        && let Some(found) = ps.find_syntax_by_extension(e)
    {
        return found;
    }
    if let Some(raw_ext) = ext.as_deref()
        && let Some(found) = ps.find_syntax_by_extension(raw_ext)
    {
        return found;
    }
    ps.find_syntax_plain_text()
}

fn highlight_diff_lines_with_set(
    ps: &SyntaxSet,
    rel_path: &str,
    lines: &[String],
) -> Vec<Vec<DiffSyntaxSpan>> {
    let syntax = resolve_syntax_for_path(ps, rel_path);
    let mut parse_state = ParseState::new(syntax);
    let mut scope_stack = ScopeStack::new();
    let mut out = Vec::with_capacity(lines.len());

    for raw_line in lines {
        if raw_line.starts_with("@@") {
            out.push(vec![DiffSyntaxSpan {
                text: raw_line.clone(),
                token: SyntaxTokenKind::Comment,
            }]);
            continue;
        }
        let code_slice = if let Some(first) = raw_line.as_bytes().first().copied()
            && matches!(first, b'+' | b'-' | b' ')
        {
            &raw_line[1..]
        } else {
            raw_line.as_str()
        };
        out.push(highlight_code_line(
            code_slice,
            ps,
            &mut parse_state,
            &mut scope_stack,
        ));
    }
    out
}

fn highlight_code_line(
    code_slice: &str,
    ps: &SyntaxSet,
    parse_state: &mut ParseState,
    scope_stack: &mut ScopeStack,
) -> Vec<DiffSyntaxSpan> {
    if code_slice.is_empty() {
        return Vec::new();
    }
    let mut owned_buf;
    let parse_input = if code_slice.ends_with('\n') {
        code_slice
    } else {
        owned_buf = String::with_capacity(code_slice.len() + 1);
        owned_buf.push_str(code_slice);
        owned_buf.push('\n');
        owned_buf.as_str()
    };

    let Ok(ops) = parse_state.parse_line(parse_input, ps) else {
        return vec![DiffSyntaxSpan {
            text: code_slice.to_owned(),
            token: SyntaxTokenKind::Plain,
        }];
    };

    let mut spans: Vec<DiffSyntaxSpan> = Vec::with_capacity(8);
    let mut cursor = 0usize;
    let visible_len = code_slice.len();
    for (byte_offset, op) in ops {
        let clamped = byte_offset.min(visible_len);
        if clamped > cursor
            && code_slice.is_char_boundary(cursor)
            && code_slice.is_char_boundary(clamped)
        {
            let slice = &code_slice[cursor..clamped];
            let token = classify_scope_stack(scope_stack);
            push_coalesced_span(&mut spans, slice, token);
            cursor = clamped;
        }
        apply_scope_op(scope_stack, &op);
    }
    if cursor < visible_len && code_slice.is_char_boundary(cursor) {
        let slice = &code_slice[cursor..visible_len];
        let token = classify_scope_stack(scope_stack);
        push_coalesced_span(&mut spans, slice, token);
    }
    spans
}

fn apply_scope_op(stack: &mut ScopeStack, op: &ScopeStackOp) {
    let _ = stack.apply(op);
}

fn push_coalesced_span(spans: &mut Vec<DiffSyntaxSpan>, text: &str, token: SyntaxTokenKind) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = spans.last_mut()
        && last.token == token
    {
        last.text.push_str(text);
        return;
    }
    spans.push(DiffSyntaxSpan {
        text: text.to_owned(),
        token,
    });
}

struct ScopeMatchers {
    comment: Scope,
    string: Scope,
    numeric: Scope,
    const_lang: Scope,
    keyword: Scope,
    storage_mod: Scope,
    storage_fn: Scope,
    entity_fn: Scope,
    support_fn: Scope,
    var_fn: Scope,
    entity_type: Scope,
    entity_struct: Scope,
    entity_enum: Scope,
    entity_trait: Scope,
    entity_class: Scope,
    support_type: Scope,
    storage_type: Scope,
}

impl ScopeMatchers {
    fn global() -> &'static Self {
        static MATCHERS: OnceLock<ScopeMatchers> = OnceLock::new();
        MATCHERS.get_or_init(|| Self {
            comment: Scope::new("comment").unwrap_or_default(),
            string: Scope::new("string").unwrap_or_default(),
            numeric: Scope::new("constant.numeric").unwrap_or_default(),
            const_lang: Scope::new("constant.language").unwrap_or_default(),
            keyword: Scope::new("keyword").unwrap_or_default(),
            storage_mod: Scope::new("storage.modifier").unwrap_or_default(),
            storage_fn: Scope::new("storage.type.function").unwrap_or_default(),
            entity_fn: Scope::new("entity.name.function").unwrap_or_default(),
            support_fn: Scope::new("support.function").unwrap_or_default(),
            var_fn: Scope::new("variable.function").unwrap_or_default(),
            entity_type: Scope::new("entity.name.type").unwrap_or_default(),
            entity_struct: Scope::new("entity.name.struct").unwrap_or_default(),
            entity_enum: Scope::new("entity.name.enum").unwrap_or_default(),
            entity_trait: Scope::new("entity.name.trait").unwrap_or_default(),
            entity_class: Scope::new("entity.name.class").unwrap_or_default(),
            support_type: Scope::new("support.type").unwrap_or_default(),
            storage_type: Scope::new("storage.type").unwrap_or_default(),
        })
    }

    fn classify(&self, scope: Scope) -> Option<SyntaxTokenKind> {
        if self.comment.is_prefix_of(scope) {
            return Some(SyntaxTokenKind::Comment);
        }
        if self.string.is_prefix_of(scope) {
            return Some(SyntaxTokenKind::String);
        }
        if self.numeric.is_prefix_of(scope) || self.const_lang.is_prefix_of(scope) {
            return Some(SyntaxTokenKind::Number);
        }
        if self.keyword.is_prefix_of(scope)
            || self.storage_mod.is_prefix_of(scope)
            || self.storage_fn.is_prefix_of(scope)
        {
            return Some(SyntaxTokenKind::Keyword);
        }
        if self.entity_fn.is_prefix_of(scope)
            || self.support_fn.is_prefix_of(scope)
            || self.var_fn.is_prefix_of(scope)
        {
            return Some(SyntaxTokenKind::Function);
        }
        if self.entity_type.is_prefix_of(scope)
            || self.entity_struct.is_prefix_of(scope)
            || self.entity_enum.is_prefix_of(scope)
            || self.entity_trait.is_prefix_of(scope)
            || self.entity_class.is_prefix_of(scope)
            || self.support_type.is_prefix_of(scope)
            || self.storage_type.is_prefix_of(scope)
        {
            return Some(SyntaxTokenKind::Type);
        }
        None
    }
}

fn classify_scope_stack(stack: &ScopeStack) -> SyntaxTokenKind {
    let matchers = ScopeMatchers::global();
    for scope in stack.scopes.iter().rev() {
        if let Some(kind) = matchers.classify(*scope) {
            return kind;
        }
    }
    SyntaxTokenKind::Plain
}

/// Helper constant re-exported for tests validating debounce intervals.
pub const WATCHER_DEBOUNCE_HINT: Duration = Duration::from_millis(50);
