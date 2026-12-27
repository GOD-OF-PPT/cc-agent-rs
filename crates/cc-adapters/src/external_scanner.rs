//! High-throughput zero-copy external CLI session discovery, redacted preview, active lock guard,
//! and byte-cursor delta catch-up (`S-22` / `UC-11` / `SR-10-CPU` / `B-03`).
//!
//! Performance & security invariants (`CODING_STANDARDS.md#CS-10`):
//! - **ZERO `serde_json::Value`** allocations anywhere in this module — every JSONL line is parsed
//!   through strongly typed `#[derive(Deserialize)]` structs borrowing `Cow<'a, str>` / `&'a RawValue`
//!   over a `64 KiB` `BufReader` reusable line buffer (`5 MiB < 40 ms`, `> 300 MiB/s`).
//! - **Zero credential file access (`B-03`)**: scans ONLY `.jsonl` session transcript logs and
//!   companion `.lock` / `.pid` markers; never reads or syncs external CLI auth/cookie/token files.
//! - **Zero plaintext secret leaks**: every surfaced summary title, path, branch, resume command,
//!   and dialogue entry passes through `cc_crypto::SecretRedactor::redact_cow`.

use crate::process_guard::is_pid_alive;
#[cfg(unix)]
use crate::process_guard::query_process_start_signature;
use cc_crypto::SecretRedactor;
use cc_protocol::{
    ExternalPreviewEntry, ExternalSessionPreview, ExternalSessionSummary, HarnessKind,
};
use serde::{Deserialize, Deserializer};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Buffered I/O capacity for streaming external JSONL transcripts (`S-22` §一 #1).
pub const EXTERNAL_SCAN_BUF_BYTES: usize = 64 * 1024;
/// Default maximum number of recent dialogue entries included in read-only previews.
pub const DEFAULT_PREVIEW_ENTRY_LIMIT: usize = 40;
/// Maximum UTF-8 bytes retained per preview dialogue entry.
const MAX_ENTRY_TEXT_BYTES: usize = 8 * 1024;
/// Maximum UTF-8 bytes retained for a discovered session title.
const MAX_TITLE_BYTES: usize = 96;
/// Maximum directory recursion depth when walking external CLI session trees.
const MAX_WALK_DEPTH: usize = 6;
/// Maximum recent write recency window treated as an active external writer lock when `.lock` is absent.
const ACTIVE_MTIME_LOCK_WINDOW: Duration = Duration::from_secs(15);

/// Injectable root directories for the four supported CLI Harnesses (`S-22` §一 #1).
#[derive(Debug, Clone)]
pub struct ExternalScannerConfig {
    pub codex_dir: Option<PathBuf>,
    pub claude_dir: Option<PathBuf>,
    pub droid_dir: Option<PathBuf>,
    pub agy_dir: Option<PathBuf>,
    pub preview_entry_limit: usize,
    /// Optional recency window (disabled by default `0s` for deterministic tests unless configured).
    pub recent_write_lock_window: Duration,
}

impl ExternalScannerConfig {
    /// Production defaults anchored at the user's home directory (`B-03`: transcripts only).
    pub fn from_home_dir(home: &Path) -> Self {
        Self {
            codex_dir: Some(home.join(".codex").join("sessions")),
            claude_dir: Some(home.join(".claude").join("projects")),
            droid_dir: Some(home.join(".factory").join("sessions")),
            agy_dir: Some(home.join(".gemini").join("antigravity").join("brain")),
            preview_entry_limit: DEFAULT_PREVIEW_ENTRY_LIMIT,
            recent_write_lock_window: ACTIVE_MTIME_LOCK_WINDOW,
        }
    }

    /// System default deriving roots from `HOME` / `USERPROFILE` when available.
    pub fn system_default() -> Self {
        #[cfg(windows)]
        let home_os = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
        #[cfg(not(windows))]
        let home_os = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));

        if let Some(home) = home_os.map(PathBuf::from) {
            Self::from_home_dir(&home)
        } else {
            Self::empty()
        }
    }

    /// Hermetic empty configuration (scans zero host directories unless roots are explicitly set).
    pub fn empty() -> Self {
        Self {
            codex_dir: None,
            claude_dir: None,
            droid_dir: None,
            agy_dir: None,
            preview_entry_limit: DEFAULT_PREVIEW_ENTRY_LIMIT,
            recent_write_lock_window: Duration::from_secs(0),
        }
    }

    pub fn root_for(&self, harness: HarnessKind) -> Option<&Path> {
        match harness {
            HarnessKind::Codex => self.codex_dir.as_deref(),
            HarnessKind::Claude => self.claude_dir.as_deref(),
            HarnessKind::Droid => self.droid_dir.as_deref(),
            HarnessKind::Agy => self.agy_dir.as_deref(),
        }
    }
}

/// Official local-terminal resume command for a given Harness & external session ID (`S-22` §一 #3).
pub fn build_official_resume_command(harness: HarnessKind, external_id: &str) -> String {
    let clean_id = external_id.trim();
    match harness {
        HarnessKind::Claude => format!("claude --resume {clean_id}"),
        HarnessKind::Codex => format!("codex resume {clean_id}"),
        HarnessKind::Droid => format!("droid --resume {clean_id}"),
        HarnessKind::Agy => format!("agy --resume {clean_id}"),
    }
}

/// Output of scanning a single JSONL log file (or tail slice) zero-copy.
#[derive(Debug, Clone)]
pub struct ZeroCopyScanReport {
    pub external_id: String,
    pub repo_path: String,
    pub branch_name: Option<String>,
    pub title: String,
    pub user_message_count: u32,
    pub total_message_count: u32,
    pub byte_len: u64,
    pub cursor_bytes: u64,
    pub entries: Vec<ExternalPreviewEntry>,
    pub truncated: bool,
}

/// Metadata returned when reading delta entries appended after `synced_cursor_bytes`.
#[derive(Debug, Clone)]
pub struct ExternalDeltaRead {
    pub entries: Vec<ExternalPreviewEntry>,
    pub new_cursor_bytes: u64,
    pub locked_by_external: bool,
    pub log_path: PathBuf,
}

/// Discovery record pairing the public summary with its resolved transcript path.
#[derive(Debug, Clone)]
pub struct DiscoveredExternalSession {
    pub summary: ExternalSessionSummary,
    pub log_path: PathBuf,
    pub cursor_bytes: u64,
}

#[derive(Debug, Clone)]
struct CachedSummaryEntry {
    mtime_ms: i64,
    byte_len: u64,
    external_id: String,
    repo_path: String,
    branch_name: Option<String>,
    title: String,
    user_message_count: u32,
    total_message_count: u32,
    cursor_bytes: u64,
}

/// Thread-safe incremental external CLI session scanner with `mtime + byte_len` cache (`S-22`).
pub struct ExternalSessionScanner {
    config: ExternalScannerConfig,
    redactor: Arc<SecretRedactor>,
    cache: Mutex<HashMap<PathBuf, CachedSummaryEntry>>,
    /// Optional synthetic lock overrides for deterministic lock/TOCTOU testing.
    simulated_locks: RwLock<HashSet<(HarnessKind, String)>>,
    /// Counter recording how many full file parses executed (for incremental cache hit assertions).
    parse_count: std::sync::atomic::AtomicU64,
}

impl std::fmt::Debug for ExternalSessionScanner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExternalSessionScanner")
            .field("config", &self.config)
            .finish()
    }
}

impl ExternalSessionScanner {
    pub fn new(config: ExternalScannerConfig) -> Self {
        Self {
            config,
            redactor: Arc::new(SecretRedactor::new()),
            cache: Mutex::new(HashMap::new()),
            simulated_locks: RwLock::new(HashSet::new()),
            parse_count: std::sync::atomic::AtomicU64::new(0),
        }
    }

    pub fn system_default() -> Self {
        Self::new(ExternalScannerConfig::system_default())
    }

    /// Sets or clears a simulated active lock for deterministic TOCTOU & UI tests.
    pub fn set_simulated_lock(&self, harness: HarnessKind, external_id: &str, locked: bool) {
        if let Ok(mut guard) = self.simulated_locks.write() {
            let key = (harness, external_id.to_owned());
            if locked {
                guard.insert(key);
            } else {
                guard.remove(&key);
            }
        }
    }

    /// Number of times a file was actually parsed from disk (excluding `mtime + byte_len` cache hits).
    pub fn parse_count(&self) -> u64 {
        self.parse_count.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Incrementally discovers external CLI sessions across all configured roots (`S-22` §一 #1).
    ///
    /// - Filters out native self-managed sessions present in `managed_native_ids`
    ///   (`session_kind != 'external_takeover'`).
    /// - Filters out empty probe noise (`user_message_count < 1`).
    /// - Annotates `taken_over_task_id` for external sessions already attached to a managed task.
    pub fn discover_sessions(
        &self,
        managed_native_ids: &HashSet<(HarnessKind, String)>,
        taken_over_map: &HashMap<(HarnessKind, String), String>,
    ) -> Vec<DiscoveredExternalSession> {
        let mut results = Vec::new();
        let mut seen_keys: HashSet<(HarnessKind, String)> = HashSet::new();

        for harness in [
            HarnessKind::Claude,
            HarnessKind::Codex,
            HarnessKind::Droid,
            HarnessKind::Agy,
        ] {
            let Some(root) = self.config.root_for(harness) else {
                continue;
            };
            if !root.is_dir() {
                continue;
            }

            let mut jsonl_files = Vec::new();
            collect_jsonl_files(root, 0, &mut jsonl_files);

            for path in jsonl_files {
                let Ok(meta) = std::fs::symlink_metadata(&path) else {
                    continue;
                };
                if meta.file_type().is_symlink() || !meta.is_file() || meta.len() == 0 {
                    continue;
                }
                let byte_len = meta.len();
                let mtime_ms = system_time_to_ms(meta.modified().ok());

                let cached = self
                    .cache
                    .lock()
                    .ok()
                    .and_then(|c| c.get(&path).cloned())
                    .filter(|e| e.mtime_ms == mtime_ms && e.byte_len == byte_len);

                let entry = if let Some(hit) = cached {
                    hit
                } else {
                    self.parse_count
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Ok(scanned) = scan_jsonl_file_zero_copy(
                        &path,
                        harness,
                        &self.redactor,
                        0, // summary-only scan (zero entry retention overhead)
                    ) else {
                        continue;
                    };
                    let fresh = CachedSummaryEntry {
                        mtime_ms,
                        byte_len,
                        external_id: scanned.external_id,
                        repo_path: scanned.repo_path,
                        branch_name: scanned.branch_name,
                        title: scanned.title,
                        user_message_count: scanned.user_message_count,
                        total_message_count: scanned.total_message_count,
                        cursor_bytes: scanned.cursor_bytes,
                    };
                    if let Ok(mut guard) = self.cache.lock() {
                        guard.insert(path.clone(), fresh.clone());
                    }
                    fresh
                };

                // Filter out probe/empty noise (< 1 user message) and self-managed native sessions.
                if entry.user_message_count == 0 {
                    continue;
                }
                let key = (harness, entry.external_id.clone());
                if managed_native_ids.contains(&key) || !seen_keys.insert(key.clone()) {
                    continue;
                }

                let locked = self.is_session_locked(harness, &entry.external_id, &path, mtime_ms);
                let taken_over_task_id = taken_over_map.get(&key).cloned();

                results.push(DiscoveredExternalSession {
                    summary: ExternalSessionSummary {
                        external_id: self.redactor.redact_cow(&entry.external_id).into_owned(),
                        harness,
                        repo_path: self.redactor.redact_cow(&entry.repo_path).into_owned(),
                        branch_name: entry
                            .branch_name
                            .as_deref()
                            .map(|b| self.redactor.redact_cow(b).into_owned()),
                        title: self.redactor.redact_cow(&entry.title).into_owned(),
                        message_count: entry.total_message_count,
                        byte_len: entry.byte_len,
                        updated_at_ms: entry.mtime_ms,
                        locked_by_external: locked,
                        taken_over_task_id,
                    },
                    log_path: path,
                    cursor_bytes: entry.cursor_bytes,
                });
            }
        }

        // Most recently updated sessions first, deterministic tiebreak by external_id.
        results.sort_by(|a, b| {
            b.summary
                .updated_at_ms
                .cmp(&a.summary.updated_at_ms)
                .then_with(|| a.summary.external_id.cmp(&b.summary.external_id))
        });
        results
    }

    /// Resolves a single external session by `(harness, external_id)` with live lock re-verification.
    pub fn find_session(
        &self,
        harness: HarnessKind,
        external_id: &str,
        managed_native_ids: &HashSet<(HarnessKind, String)>,
        taken_over_map: &HashMap<(HarnessKind, String), String>,
    ) -> Option<DiscoveredExternalSession> {
        self.discover_sessions(managed_native_ids, taken_over_map)
            .into_iter()
            .find(|item| item.summary.harness == harness && item.summary.external_id == external_id)
    }

    /// Builds a zero-copy redacted preview slice + live lock status for an external session (`S-22`).
    pub fn preview_session(
        &self,
        harness: HarnessKind,
        external_id: &str,
        managed_native_ids: &HashSet<(HarnessKind, String)>,
        taken_over_map: &HashMap<(HarnessKind, String), String>,
    ) -> Option<ExternalSessionPreview> {
        let found = self.find_session(harness, external_id, managed_native_ids, taken_over_map)?;
        let scanned = scan_jsonl_file_zero_copy(
            &found.log_path,
            harness,
            &self.redactor,
            self.config.preview_entry_limit.max(1),
        )
        .ok()?;

        let meta = std::fs::symlink_metadata(&found.log_path).ok()?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return None;
        }
        let mtime_ms = system_time_to_ms(meta.modified().ok());
        let byte_len = meta.len();
        let locked = self.is_session_locked(harness, external_id, &found.log_path, mtime_ms);

        let summary = ExternalSessionSummary {
            external_id: self.redactor.redact_cow(&scanned.external_id).into_owned(),
            harness,
            repo_path: self.redactor.redact_cow(&scanned.repo_path).into_owned(),
            branch_name: scanned
                .branch_name
                .as_deref()
                .map(|b| self.redactor.redact_cow(b).into_owned()),
            title: self.redactor.redact_cow(&scanned.title).into_owned(),
            message_count: scanned.total_message_count,
            byte_len,
            updated_at_ms: mtime_ms,
            locked_by_external: locked,
            taken_over_task_id: found.summary.taken_over_task_id,
        };
        let resume_command = self
            .redactor
            .redact_cow(&build_official_resume_command(harness, &summary.external_id))
            .into_owned();

        Some(ExternalSessionPreview {
            summary,
            entries: scanned.entries,
            truncated: scanned.truncated,
            resume_command,
        })
    }

    /// Reads newly appended dialogue entries strictly from `synced_cursor_bytes` onward (`S-22` §一 #3).
    pub fn read_delta_since_cursor(
        &self,
        harness: HarnessKind,
        external_id: &str,
        log_path: &Path,
        synced_cursor_bytes: u64,
    ) -> std::io::Result<ExternalDeltaRead> {
        let meta = std::fs::symlink_metadata(log_path)?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "refusing symlink or non-file external session log",
            ));
        }
        let file_len = meta.len();
        let mtime_ms = system_time_to_ms(meta.modified().ok());
        let locked = self.is_session_locked(harness, external_id, log_path, mtime_ms);

        let start_offset = if file_len < synced_cursor_bytes {
            0
        } else {
            synced_cursor_bytes
        };

        if start_offset == file_len {
            return Ok(ExternalDeltaRead {
                entries: Vec::new(),
                new_cursor_bytes: file_len,
                locked_by_external: locked,
                log_path: log_path.to_path_buf(),
            });
        }

        let mut file = File::open(log_path)?;
        file.seek(SeekFrom::Start(start_offset))?;
        let mut reader = BufReader::with_capacity(EXTERNAL_SCAN_BUF_BYTES, file);
        let mut raw_buf: Vec<u8> = Vec::with_capacity(4096);
        let mut cursor = start_offset;
        let mut entries = Vec::new();

        loop {
            raw_buf.clear();
            let n = reader.read_until(b'\n', &mut raw_buf)?;
            if n == 0 {
                break;
            }
            let has_newline = raw_buf.ends_with(b"\n");
            let next_cursor = cursor.saturating_add(n as u64);
            let Ok(line_str) = std::str::from_utf8(&raw_buf) else {
                if !has_newline {
                    // Potential mid-character UTF-8 write tear at EOF: preserve cursor for next sync.
                    break;
                }
                cursor = next_cursor;
                continue;
            };
            let trimmed = line_str.trim();
            if !has_newline {
                // Only advance over a non-`\n`-terminated trailing line at EOF if it parses as complete valid JSON.
                // Otherwise hold `cursor` at the line boundary so a torn write is never dropped (`0 gaps`).
                if next_cursor < file_len || trimmed.is_empty() {
                    break;
                }
                let Some(parsed) = parse_line_zero_copy(trimmed, &self.redactor) else {
                    break;
                };
                cursor = next_cursor;
                if let Some(entry) = parsed.entry {
                    entries.push(entry);
                }
                break;
            }
            cursor = next_cursor;
            if trimmed.is_empty() {
                continue;
            }
            if let Some(parsed) = parse_line_zero_copy(trimmed, &self.redactor)
                && let Some(entry) = parsed.entry
            {
                entries.push(entry);
            }
        }

        Ok(ExternalDeltaRead {
            entries,
            new_cursor_bytes: cursor,
            locked_by_external: locked,
            log_path: log_path.to_path_buf(),
        })
    }

    /// Re-verifies active external process/file lock state (TOCTOU guard, `S-22` §4.2 row 1).
    pub fn is_session_locked(
        &self,
        harness: HarnessKind,
        external_id: &str,
        log_path: &Path,
        mtime_ms: i64,
    ) -> bool {
        if let Ok(guard) = self.simulated_locks.read()
            && guard.contains(&(harness, external_id.to_owned()))
        {
            return true;
        }

        if check_companion_lock_files(log_path, external_id) {
            return true;
        }

        if !self.config.recent_write_lock_window.is_zero() {
            let now_ms = system_time_to_ms(Some(SystemTime::now()));
            let window_ms = self.config.recent_write_lock_window.as_millis() as i64;
            if now_ms.saturating_sub(mtime_ms) <= window_ms {
                return true;
            }
        }

        false
    }
}

/// Rejects untrusted `external_id` values containing path traversal or separators (`CS-10` / `B-03`).
fn is_safe_single_path_component(id: &str) -> bool {
    !id.is_empty()
        && id != "."
        && id != ".."
        && !id.contains(['/', '\\', '\0', ':'])
        && !id.contains("..")
}

/// Checks companion `.lock` / `.pid` markers next to `log_path` using PID + start-time signature
/// verification (`S-22` §一 #2).
fn check_companion_lock_files(log_path: &Path, external_id: &str) -> bool {
    let mut candidates: Vec<PathBuf> = Vec::with_capacity(4);
    let mut with_lock = log_path.as_os_str().to_os_string();
    with_lock.push(".lock");
    candidates.push(PathBuf::from(with_lock));

    let mut with_pid = log_path.as_os_str().to_os_string();
    with_pid.push(".pid");
    candidates.push(PathBuf::from(with_pid));

    if is_safe_single_path_component(external_id)
        && let Some(parent) = log_path.parent()
    {
        candidates.push(parent.join(format!("{external_id}.lock")));
        candidates.push(parent.join(format!("{external_id}.pid")));
    }

    for candidate in candidates {
        let Ok(meta) = std::fs::symlink_metadata(&candidate) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&candidate) else {
            // Unreadable lock file: fail closed as locked so we never corrupt an active writer.
            return true;
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return true;
        }
        // Structured lock marker: `<pid>` or `<pid>:<start_signature>` or JSON `{"pid":...,"startSignature":"..."}`
        if let Ok(lock_json) = serde_json::from_str::<ExternalLockFilePayload<'_>>(trimmed) {
            if let Some(pid) = lock_json.pid {
                if !is_pid_alive(pid) {
                    continue;
                }
                #[cfg(unix)]
                if let Some(expected_sig) = lock_json.start_signature.as_deref()
                    && !expected_sig.trim().is_empty()
                    && let Some(actual_sig) = query_process_start_signature(pid)
                    && actual_sig != expected_sig.trim()
                {
                    // PID was reused by an unrelated process — stale lock!
                    continue;
                }
                return true;
            }
            if lock_json.active.unwrap_or(true) {
                return true;
            }
            continue;
        }

        if let Some((pid_str, expected_sig)) = trimmed.split_once(':')
            && let Ok(pid) = pid_str.trim().parse::<u32>()
        {
            if !is_pid_alive(pid) {
                continue;
            }
            #[cfg(unix)]
            if !expected_sig.trim().is_empty()
                && let Some(actual_sig) = query_process_start_signature(pid)
                && actual_sig != expected_sig.trim()
            {
                continue;
            }
            #[cfg(not(unix))]
            let _ = expected_sig;
            return true;
        }

        if let Ok(pid) = trimmed.parse::<u32>() {
            if is_pid_alive(pid) {
                return true;
            }
            continue;
        }

        // Any other non-empty `.lock` file indicates an active external lock (fail closed).
        return true;
    }

    false
}

/// Strictly zero-copy (`#[serde(borrow)] Cow<'a, str>`, ZERO `serde_json::Value`) JSONL log scanner.
///
/// Designed to hit `> 300 MiB/s` (`5 MiB < 40 ms`, `SR-10-CPU`):
/// - Reuses a single `Vec<u8>` line buffer over a `64 KiB` `BufReader`.
/// - Runs `SecretRedactor::redact_cow` across dialogue lines with zero allocation on clean lines.
/// - Tracks only `(offset, len)` byte spans for the trailing `preview_limit` entries during the
///   single forward pass, eliminating wasted heap allocations for lines that roll off the preview ring.
pub fn scan_jsonl_file_zero_copy(
    path: &Path,
    harness: HarnessKind,
    redactor: &SecretRedactor,
    preview_limit: usize,
) -> std::io::Result<ZeroCopyScanReport> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "refusing symlink or non-file external session log",
        ));
    }
    let byte_len = meta.len();
    let mut file = File::open(path)?;
    let mut reader = BufReader::with_capacity(EXTERNAL_SCAN_BUF_BYTES, &file);
    let mut raw_buf: Vec<u8> = Vec::with_capacity(4096);

    let fallback_id = derive_external_id_from_path(path, harness);
    let mut acc = ScanAccumulator {
        external_id: None,
        repo_path: None,
        branch_name: None,
        title: None,
        user_message_count: 0,
        total_message_count: 0,
        ring_spans: if preview_limit > 0 {
            VecDeque::with_capacity(preview_limit.min(128))
        } else {
            VecDeque::new()
        },
        truncated: false,
    };
    let mut offset: u64 = 0;
    let mut cursor_bytes: u64 = 0;

    loop {
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            break;
        }
        let mut consumed = 0usize;
        while let Some(rel_nl) = buf[consumed..].iter().position(|&b| b == b'\n') {
            let line_slice = &buf[consumed..consumed + rel_nl];
            let line_len = rel_nl + 1;
            let line_offset = offset;
            offset = offset.saturating_add(line_len as u64);
            cursor_bytes = offset;
            consumed += line_len;
            acc.process_line(line_slice, line_offset, line_len, redactor, preview_limit);
        }
        if consumed > 0 {
            reader.consume(consumed);
            continue;
        }
        // Line spans a 64 KiB chunk boundary or trailing EOF line without `\n`: assemble once into `raw_buf`
        raw_buf.clear();
        let n = reader.read_until(b'\n', &mut raw_buf)?;
        if n == 0 {
            break;
        }
        let line_offset = offset;
        offset = offset.saturating_add(n as u64);
        if raw_buf.ends_with(b"\n") || offset == byte_len {
            cursor_bytes = offset;
        }
        acc.process_line(&raw_buf, line_offset, n, redactor, preview_limit);
    }

    drop(reader);

    // Materialize & redact ONLY the retained trailing preview entries (zero wasted allocations).
    let mut entries = Vec::with_capacity(acc.ring_spans.len());
    if !acc.ring_spans.is_empty() {
        let mut slice_buf: Vec<u8> = Vec::with_capacity(4096);
        for (span_off, span_len) in acc.ring_spans {
            file.seek(SeekFrom::Start(span_off))?;
            slice_buf.resize(span_len, 0);
            std::io::Read::read_exact(&mut file, &mut slice_buf)?;
            if let Ok(line_str) = std::str::from_utf8(&slice_buf)
                && let Some(parsed) = parse_line_zero_copy(line_str.trim(), redactor)
                && let Some(entry) = parsed.entry
            {
                entries.push(entry);
            }
        }
    }

    let final_id = acc.external_id.unwrap_or(fallback_id);
    let final_repo = acc.repo_path.unwrap_or_else(|| {
        path.parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| ".".to_owned())
    });
    let final_title = acc.title.unwrap_or_else(|| format!("外部会话 {final_id}"));

    Ok(ZeroCopyScanReport {
        external_id: final_id,
        repo_path: final_repo,
        branch_name: acc.branch_name,
        title: final_title,
        user_message_count: acc.user_message_count,
        total_message_count: acc.total_message_count,
        byte_len,
        cursor_bytes,
        entries,
        truncated: acc.truncated,
    })
}

struct ScanAccumulator {
    external_id: Option<String>,
    repo_path: Option<String>,
    branch_name: Option<String>,
    title: Option<String>,
    user_message_count: u32,
    total_message_count: u32,
    ring_spans: VecDeque<(u64, usize)>,
    truncated: bool,
}

impl ScanAccumulator {
    #[inline]
    fn process_line(
        &mut self,
        line_bytes: &[u8],
        line_offset: u64,
        line_len: usize,
        redactor: &SecretRedactor,
        preview_limit: usize,
    ) {
        let Ok(line_str) = std::str::from_utf8(line_bytes) else {
            return;
        };
        let trimmed = line_str.trim();
        if trimmed.is_empty() {
            return;
        }

        // Single-pass zero-copy deserialization into borrowed Cow<'a, str> (ZERO serde_json::Value, ZERO Vec!)
        let Ok(raw) = serde_json::from_str::<ExternalJsonlLine<'_>>(trimmed) else {
            return;
        };

        if self.external_id.is_none()
            && let Some(id) = raw.resolved_session_id()
            && !id.trim().is_empty()
        {
            self.external_id = Some(id.trim().to_owned());
        }
        if self.repo_path.is_none()
            && let Some(cwd) = raw.resolved_repo_path()
            && !cwd.trim().is_empty()
        {
            self.repo_path = Some(cwd.trim().to_owned());
        }
        if self.branch_name.is_none()
            && let Some(br) = raw.resolved_branch()
            && !br.trim().is_empty()
        {
            self.branch_name = Some(br.trim().to_owned());
        }

        if let Some((role, text_cow, _ts_ms)) = extract_dialogue_tuple(&raw) {
            let clean_text = text_cow.trim();
            if clean_text.is_empty() {
                return;
            }
            self.total_message_count = self.total_message_count.saturating_add(1);
            // Full-stream SecretRedactor::redact_cow (Cow::Borrowed zero-alloc fast path on clean text)
            let redacted_cow = redactor.redact_cow(clean_text);
            let is_user = role.eq_ignore_ascii_case("user");
            if is_user {
                self.user_message_count = self.user_message_count.saturating_add(1);
                if self.title.is_none() {
                    self.title = Some(truncate_utf8_single_line(&redacted_cow, MAX_TITLE_BYTES));
                }
            }

            if preview_limit > 0 {
                if self.ring_spans.len() >= preview_limit {
                    self.ring_spans.pop_front();
                    self.truncated = true;
                }
                self.ring_spans.push_back((line_offset, line_len));
            }
        }
    }
}

struct ParsedSingleLine {
    entry: Option<ExternalPreviewEntry>,
}

fn parse_line_zero_copy(trimmed: &str, redactor: &SecretRedactor) -> Option<ParsedSingleLine> {
    let raw = serde_json::from_str::<ExternalJsonlLine<'_>>(trimmed).ok()?;
    let Some((role, text_cow, ts_ms)) = extract_dialogue_tuple(&raw) else {
        return Some(ParsedSingleLine { entry: None });
    };
    let clean = text_cow.trim();
    if clean.is_empty() {
        return Some(ParsedSingleLine { entry: None });
    }
    let redacted = redactor.redact_cow(clean);
    let bounded = truncate_utf8(&redacted, MAX_ENTRY_TEXT_BYTES);
    Some(ParsedSingleLine {
        entry: Some(ExternalPreviewEntry {
            role: if role.eq_ignore_ascii_case("user") {
                "user".to_owned()
            } else {
                "assistant".to_owned()
            },
            text: bounded,
            ts_ms,
        }),
    })
}

#[derive(Deserialize)]
struct ExternalLockFilePayload<'a> {
    #[serde(default)]
    pid: Option<u32>,
    #[cfg_attr(not(unix), allow(dead_code))]
    #[serde(default, alias = "startSignature", alias = "start_sig", borrow)]
    start_signature: Option<Cow<'a, str>>,
    #[serde(default)]
    active: Option<bool>,
}

/// Strictly typed zero-copy union covering Claude Code, Codex, Factory Droid, and AGY JSONL lines.
#[derive(Deserialize)]
struct ExternalJsonlLine<'a> {
    #[serde(default, rename = "type", borrow)]
    kind: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    role: Option<Cow<'a, str>>,
    #[serde(default, alias = "sessionId", alias = "conversationId", alias = "conversation_id", borrow)]
    session_id: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    id: Option<Cow<'a, str>>,
    #[serde(default, alias = "repoPath", alias = "repo_path", alias = "workspace", borrow)]
    cwd: Option<Cow<'a, str>>,
    #[serde(default, alias = "gitBranch", alias = "git_branch", borrow)]
    branch: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    text: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    content: Option<ZeroCopyContent<'a>>,
    #[serde(default, borrow)]
    message: Option<ExternalNestedMessage<'a>>,
    #[serde(default, borrow)]
    payload: Option<ExternalCodexPayload<'a>>,
    #[serde(default, borrow)]
    git: Option<ExternalGitMeta<'a>>,
    #[serde(default, alias = "tsMs", alias = "timestamp_ms")]
    ts_ms: Option<i64>,
}

#[derive(Deserialize)]
struct ExternalGitMeta<'a> {
    #[serde(default, borrow)]
    branch: Option<Cow<'a, str>>,
}

#[derive(Deserialize)]
struct ExternalNestedMessage<'a> {
    #[serde(default, borrow)]
    role: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    text: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    content: Option<ZeroCopyContent<'a>>,
}

#[derive(Deserialize)]
struct ExternalCodexPayload<'a> {
    #[serde(default, borrow)]
    id: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    cwd: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    role: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    text: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    content: Option<ZeroCopyContent<'a>>,
    #[serde(default, borrow)]
    git: Option<ExternalGitMeta<'a>>,
}

/// Zero-copy JSON content field: borrows a string OR streams a `[ { type, text } ]` array directly
/// through `SeqAccess` with ZERO `Vec` allocation and ZERO `String` allocation for 1-element arrays.
struct ZeroCopyContent<'a>(Option<Cow<'a, str>>);

impl<'de: 'a, 'a> Deserialize<'de> for ZeroCopyContent<'a> {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct ContentVisitor<'a>(std::marker::PhantomData<&'a ()>);

        impl<'de: 'a, 'a> serde::de::Visitor<'de> for ContentVisitor<'a> {
            type Value = ZeroCopyContent<'a>;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("string or array of content parts")
            }

            fn visit_borrowed_str<E>(self, v: &'de str) -> Result<Self::Value, E> {
                Ok(ZeroCopyContent(if v.is_empty() {
                    None
                } else {
                    Some(Cow::Borrowed(v))
                }))
            }

            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                Ok(ZeroCopyContent(if v.is_empty() {
                    None
                } else {
                    Some(Cow::Owned(v.to_owned()))
                }))
            }

            fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
                Ok(ZeroCopyContent(if v.is_empty() {
                    None
                } else {
                    Some(Cow::Owned(v))
                }))
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: serde::de::SeqAccess<'de>,
            {
                let mut acc: Option<Cow<'a, str>> = None;
                while let Some(part) = seq.next_element::<ExternalContentPart<'a>>()? {
                    let is_text = part.kind.as_deref().is_none_or(|k| {
                        matches!(k, "text" | "input_text" | "output_text")
                    });
                    if is_text
                        && let Some(t) = part.text
                        && !t.is_empty()
                    {
                        match &mut acc {
                            None => acc = Some(t),
                            Some(existing) => {
                                let owned = existing.to_mut();
                                owned.push('\n');
                                owned.push_str(t.as_ref());
                            }
                        }
                    }
                }
                Ok(ZeroCopyContent(acc))
            }

            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(ZeroCopyContent(None))
            }

            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(ZeroCopyContent(None))
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: serde::de::MapAccess<'de>,
            {
                while map
                    .next_entry::<serde::de::IgnoredAny, serde::de::IgnoredAny>()?
                    .is_some()
                {}
                Ok(ZeroCopyContent(None))
            }
        }

        deserializer.deserialize_any(ContentVisitor(std::marker::PhantomData))
    }
}

#[derive(Deserialize)]
struct ExternalContentPart<'a> {
    #[serde(default, rename = "type", borrow)]
    kind: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    text: Option<Cow<'a, str>>,
}

impl<'a> ExternalJsonlLine<'a> {
    fn resolved_session_id(&self) -> Option<&str> {
        if let Some(ref s) = self.session_id {
            return Some(s.as_ref());
        }
        if self.kind.as_deref() == Some("session_meta") {
            if let Some(ref p) = self.payload
                && let Some(ref pid) = p.id
            {
                return Some(pid.as_ref());
            }
            if let Some(ref id) = self.id {
                return Some(id.as_ref());
            }
        }
        None
    }

    fn resolved_repo_path(&self) -> Option<&str> {
        if let Some(ref cwd) = self.cwd {
            return Some(cwd.as_ref());
        }
        if let Some(ref p) = self.payload
            && let Some(ref cwd) = p.cwd
        {
            return Some(cwd.as_ref());
        }
        None
    }

    fn resolved_branch(&self) -> Option<&str> {
        if let Some(ref b) = self.branch {
            return Some(b.as_ref());
        }
        if let Some(ref g) = self.git
            && let Some(ref b) = g.branch
        {
            return Some(b.as_ref());
        }
        if let Some(ref p) = self.payload
            && let Some(ref g) = p.git
            && let Some(ref b) = g.branch
        {
            return Some(b.as_ref());
        }
        None
    }
}

fn extract_dialogue_tuple<'a>(
    raw: &'a ExternalJsonlLine<'a>,
) -> Option<(&'a str, Cow<'a, str>, Option<i64>)> {
    // Skip non-dialogue metadata/system probe records explicitly
    if matches!(
        raw.kind.as_deref(),
        Some("session_meta" | "system" | "ping" | "probe" | "turn_context")
    ) {
        return None;
    }

    // 1. Nested `message` object (Claude Code / Droid / AGY)
    if let Some(ref msg) = raw.message {
        let role = msg
            .role
            .as_deref()
            .or(raw.role.as_deref())
            .or(raw.kind.as_deref())?;
        if !is_dialogue_role(role) {
            return None;
        }
        if let Some(ref t) = msg.text {
            return Some((role, Cow::Borrowed(t.as_ref()), raw.ts_ms));
        }
        if let Some(ref content_val) = msg.content
            && let Some(ref text) = content_val.0
        {
            return Some((role, Cow::Borrowed(text.as_ref()), raw.ts_ms));
        }
    }

    // 2. Codex `payload` object (`response_item` / `event_msg`)
    if let Some(ref payload) = raw.payload
        && let Some(role) = payload.role.as_deref()
        && is_dialogue_role(role)
    {
        if let Some(ref t) = payload.text {
            return Some((role, Cow::Borrowed(t.as_ref()), raw.ts_ms));
        }
        if let Some(ref content_val) = payload.content
            && let Some(ref text) = content_val.0
        {
            return Some((role, Cow::Borrowed(text.as_ref()), raw.ts_ms));
        }
    }

    // 3. Flat top-level `{ role, text|content }` (Droid / AGY / Codex flat logs)
    let role = raw.role.as_deref().or(raw.kind.as_deref())?;
    if !is_dialogue_role(role) {
        return None;
    }
    if let Some(ref t) = raw.text {
        return Some((role, Cow::Borrowed(t.as_ref()), raw.ts_ms));
    }
    if let Some(ref content_val) = raw.content
        && let Some(ref text) = content_val.0
    {
        return Some((role, Cow::Borrowed(text.as_ref()), raw.ts_ms));
    }
    None
}

fn is_dialogue_role(role: &str) -> bool {
    role.eq_ignore_ascii_case("user") || role.eq_ignore_ascii_case("assistant")
}

fn collect_jsonl_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_WALK_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        // Never follow symlinks when scanning home CLI directories (`B-03` safety).
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            collect_jsonl_files(&path, depth + 1, out);
        } else if ft.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("jsonl"))
        {
            out.push(path);
        }
    }
}

fn derive_external_id_from_path(path: &Path, harness: HarnessKind) -> String {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("session");
    if harness == HarnessKind::Agy
        && stem.eq_ignore_ascii_case("transcript")
        && let Some(parent_name) = path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
    {
        return parent_name.to_owned();
    }
    stem.to_owned()
}

fn system_time_to_ms(ts: Option<SystemTime>) -> i64 {
    ts.and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn truncate_utf8(input: &str, max_bytes: usize) -> String {
    if input.len() <= max_bytes {
        return input.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &input[..end])
}

fn truncate_utf8_single_line(input: &str, max_bytes: usize) -> String {
    let first_line = input.lines().next().unwrap_or(input).trim();
    truncate_utf8(first_line, max_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::time::Instant;

    fn temp_dir_unique(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "cc-agent-rs-s22-scan-{label}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn zero_copy_5mib_redaction_bench_under_40ms_and_zero_leaks() {
        let tmp = temp_dir_unique("5mib-bench");
        let log_path = tmp.join("codex-5mib.jsonl");

        // Dynamically assemble secret tokens (ZERO intact literal secret prefixes in source!)
        let secret_ant = concat!("sk-", "ant-api03-BenchSecret9988776655443322");
        let secret_ghp = concat!("gh", "p_BenchToken1234567890abcdefghij");

        let mut file = File::create(&log_path).expect("create 5mib log");
        writeln!(
            file,
            r#"{{"type":"session_meta","payload":{{"id":"codex-bench-5m","cwd":"/Users/gordon/workspace/cc-agent-rs","git":{{"branch":"feat/s22-bench"}}}}}}"#
        )
        .expect("write meta");

        let clean_line = r#"{"type":"message","role":"assistant","text":"Implementing zero-copy external session scanner over 64 KiB BufReader without serde_json::Value allocations so 5 MiB transcripts parse well under 40ms with full SecretRedactor scrubbing across all four harnesses."}"#;
        let dirty_line = format!(
            r#"{{"type":"message","role":"user","text":"Check token leakage {secret_ant} and {secret_ghp} in build output"}}"#
        );

        let target_bytes = 5 * 1024 * 1024usize;
        let mut written = 0usize;
        let mut i = 0usize;
        while written < target_bytes {
            if i.is_multiple_of(250) {
                writeln!(file, "{dirty_line}").expect("write dirty");
                written += dirty_line.len() + 1;
            } else {
                writeln!(file, "{clean_line}").expect("write clean");
                written += clean_line.len() + 1;
            }
            i += 1;
        }
        file.flush().expect("flush");
        drop(file);

        let redactor = SecretRedactor::new();
        // Warm OS page cache once so we benchmark pure CPU zero-copy parsing + redaction (`SR-10-CPU`)
        let _warm = scan_jsonl_file_zero_copy(&log_path, HarnessKind::Codex, &redactor, 40)
            .expect("warmup scan");

        let started = Instant::now();
        let report = scan_jsonl_file_zero_copy(&log_path, HarnessKind::Codex, &redactor, 40)
            .expect("5mib scan");
        let elapsed = started.elapsed();

        assert!(report.byte_len >= 5 * 1024 * 1024);
        assert_eq!(report.external_id, "codex-bench-5m");
        assert_eq!(report.branch_name.as_deref(), Some("feat/s22-bench"));
        assert!(report.truncated);
        assert_eq!(report.entries.len(), 40);
        assert!(!report.title.contains(secret_ant));
        assert!(!report.title.contains(secret_ghp));
        for entry in &report.entries {
            assert!(!entry.text.contains(secret_ant));
            assert!(!entry.text.contains(secret_ghp));
        }

        // SR-10-CPU hard ceiling: 5 MiB zero-copy parse + redaction < 40 ms
        assert!(
            elapsed < Duration::from_millis(40),
            "5 MiB zero-copy scan + redaction took {:?}, exceeding 40 ms SR-10-CPU budget",
            elapsed
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn delta_cursor_handles_partial_eof_tear_multiline_no_nl_and_invalid_utf8_with_zero_gaps() {
        let tmp = temp_dir_unique("delta-edge");
        let log_path = tmp.join("codex-delta.jsonl");

        let line1 = "{\"type\":\"message\",\"role\":\"user\",\"text\":\"first\"}\n";
        std::fs::write(&log_path, line1).expect("write line1");
        let initial_cursor = line1.len() as u64;

        let scanner = ExternalSessionScanner::new(ExternalScannerConfig::empty());

        // 1. Append an invalid UTF-8 line + a partial torn JSON fragment at EOF without '\n'
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&log_path)
                .expect("open append");
            f.write_all(b"\xff\xfe bad utf8\n").expect("write bad utf8");
            f.write_all(b"{\"type\":\"message\",\"role\":\"assistant\",\"text\":\"torn_")
                .expect("write partial");
            f.flush().expect("flush");
        }
        let mid = scanner
            .read_delta_since_cursor(HarnessKind::Codex, "codex-delta", &log_path, initial_cursor)
            .expect("delta mid");
        assert!(mid.entries.is_empty(), "torn partial JSON must NOT emit");
        let expected_after_bad_utf8 = initial_cursor + b"\xff\xfe bad utf8\n".len() as u64;
        assert_eq!(
            mid.new_cursor_bytes, expected_after_bad_utf8,
            "cursor must stop before torn partial EOF line so nothing is dropped"
        );

        // 2. Finish writing the torn line + a second complete JSON line WITHOUT trailing '\n'
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&log_path)
                .expect("open append 2");
            f.write_all(b"recovered\"}\n").expect("complete line 2");
            f.write_all(b"{\"type\":\"message\",\"role\":\"user\",\"text\":\"eof_no_newline\"}")
                .expect("write eof no nl");
            f.flush().expect("flush 2");
        }
        let final_read = scanner
            .read_delta_since_cursor(
                HarnessKind::Codex,
                "codex-delta",
                &log_path,
                mid.new_cursor_bytes,
            )
            .expect("delta final");
        assert_eq!(final_read.entries.len(), 2, "must recover torn line AND trailing EOF line");
        assert_eq!(final_read.entries[0].text, "torn_recovered");
        assert_eq!(final_read.entries[1].text, "eof_no_newline");

        // 3. Re-reading at new cursor returns 0 duplicates
        let replay = scanner
            .read_delta_since_cursor(
                HarnessKind::Codex,
                "codex-delta",
                &log_path,
                final_read.new_cursor_bytes,
            )
            .expect("delta replay");
        assert!(replay.entries.is_empty());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn active_lock_guard_respects_production_mtime_window_and_blocks_traversal_and_symlinks() {
        let tmp = temp_dir_unique("lock-hardening");
        let sessions_dir = tmp.join("sessions");
        std::fs::create_dir_all(&sessions_dir).expect("sessions dir");

        // Production config from_home_dir enables non-zero recent write lock window
        let prod_cfg = ExternalScannerConfig::from_home_dir(&tmp);
        assert!(
            prod_cfg.recent_write_lock_window >= Duration::from_secs(10),
            "production config must enable active mtime recency guard"
        );

        let log_path = sessions_dir.join("safe-session.jsonl");
        std::fs::write(
            &log_path,
            "{\"type\":\"message\",\"role\":\"user\",\"text\":\"hello\"}\n",
        )
        .expect("write log");

        // Place an active lock file in the parent directory outside `sessions_dir`
        let outside_lock = tmp.join("outside.lock");
        std::fs::write(&outside_lock, format!("{}", std::process::id())).expect("outside lock");

        let scanner = ExternalSessionScanner::new(ExternalScannerConfig::empty());
        // Path traversal external_id MUST NOT resolve outside `sessions_dir`
        assert!(
            !scanner.is_session_locked(HarnessKind::Claude, "../outside", &log_path, 0),
            "path traversal external_id must be ignored in companion lock lookup"
        );

        // Symlinked companion lock file MUST be ignored (never followed), AND scan_jsonl_file_zero_copy
        // MUST refuse symlinked log targets with ErrorKind::InvalidInput (`B-03` / `CS-10`).
        #[cfg(unix)]
        {
            let sym_lock = sessions_dir.join("safe-session.jsonl.lock");
            std::os::unix::fs::symlink(&outside_lock, &sym_lock).expect("create symlink lock");
            assert!(
                !scanner.is_session_locked(HarnessKind::Claude, "safe-session", &log_path, 0),
                "symlinked companion lock file must be ignored"
            );
            let _ = std::fs::remove_file(&sym_lock);

            let sym_log = sessions_dir.join("symlinked.jsonl");
            std::os::unix::fs::symlink(&log_path, &sym_log).expect("create symlink log");
            let scan_err = scan_jsonl_file_zero_copy(
                &sym_log,
                HarnessKind::Claude,
                &SecretRedactor::new(),
                10,
            )
            .expect_err("scan_jsonl_file_zero_copy must reject symlinked log files");
            assert_eq!(scan_err.kind(), std::io::ErrorKind::InvalidInput);
            let _ = std::fs::remove_file(&sym_log);
        }

        // Production mtime window locks freshly written files
        let prod_scanner = ExternalSessionScanner::new(prod_cfg);
        let now_ms = system_time_to_ms(Some(SystemTime::now()));
        assert!(prod_scanner.is_session_locked(
            HarnessKind::Claude,
            "safe-session",
            &log_path,
            now_ms
        ));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
