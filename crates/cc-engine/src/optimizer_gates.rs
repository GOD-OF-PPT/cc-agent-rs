//! System 2 Anti-Deadlock 4-Gate Verifier, Worktree BLAKE3 Read-Only Guard,
//! Activity-Heartbeat Dynamic Timeouts, and Lenient Unescaped-Quote JSON Parser (`S-41` / `FD-9 §9.3`).
//!
//! Hard invariants enforced here:
//! - Read-only roles (`Scanner`, `Architect`, `Reviewer`) are verified via full-worktree `BLAKE3`
//!   snapshots before and after execution; any single-byte edit or untracked file triggers immediate
//!   `ErrorCode::OptimizerReadonlyRoleMutated` abort and sandbox cleanup.
//! - `0`-byte / whitespace-only outputs are rejected and NEVER misclassified as `HEALTHY_NOOP` or `PASS`.
//! - Gate 1 enforces `Architect` whitelist + sensitive file blocking while auto-allowing co-located `.css`
//!   alongside whitelisted frontend files.
//! - Gate 2 enforces `SecretRedactor` zero-leakage and **`surface_kind`-aware UI rules**:
//!   `BackendState` & `HostRuntime` are 100% exempt from frontend production file requirements (eliminating
//!   Catch-22 deadlocks), while `UiUx` requires `>= 1` non-test frontend production file.
//! - Gate 3 caps production files `<= 4` and net production LoC `<= 250` (`800` for `arch_consolidation`),
//!   exempting test file LoC from net production LoC while enforcing a `3x` total changed LoC ceiling.
//! - Gate 4 executes `< 10 s` Tier-1 verify commands inside the isolated worktree (rejecting Playwright/E2E
//!   and dangerous commands via Layer-0 `CommandSafetyGuard`) and extracts prioritized root-cause lines
//!   (`FAIL`, `error[E`, `AssertionError`, `panicked at`) rather than truncating tail bytes.

use crate::optimizer_scheduler::{sanitize_optimizer_text, validate_repo_relative_path};
use cc_adapters::{
    CommandSafetyGuard, SafetyVerdict, configure_tokio_command_process_group,
    create_native_process_tree_guard,
};
use cc_crypto::SecretRedactor;
use cc_protocol::{
    AppError, ErrorCode, FourGateEvaluationDto, OPTIMIZER_DIFF_SNAPSHOT_MAX_BYTES,
    OPTIMIZER_MAX_NET_PROD_LOC_CONSOLIDATION, OPTIMIZER_MAX_NET_PROD_LOC_NORMAL,
    OPTIMIZER_MAX_PRODUCTION_FILES, OPTIMIZER_RUN_HARD_TIMEOUT_MS, OPTIMIZER_RUN_SOFT_TIMEOUT_MS,
    OPTIMIZER_STAGE_HARD_TIMEOUT_MS, OPTIMIZER_STAGE_SILENCE_MS, OPTIMIZER_STAGE_SOFT_TIMEOUT_MS,
    OptimizationRole, OptimizationSurfaceKind, SingleGateCheckDto,
};
use serde::de::DeserializeOwned;
use std::collections::BTreeMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

const GATE_VERIFY_CMD_TIMEOUT_SECS: u64 = 120;
const GATE_VERIFY_PIPE_CAP_BYTES: usize = 256 * 1024;
const ROOT_CAUSE_MAX_BYTES: usize = 1_200;

/// Activity-heartbeat dynamic timeout verdict (`FD-9 §9.3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeartbeatTimeoutVerdict {
    Active,
    SoftTimeoutSilent,
    HardTimeoutExceeded,
}

/// Evaluates stage-level activity-heartbeat dynamic timeout (`8 m` silence -> `35 m` soft / `60 m` hard, `FD-9 §9.3`).
pub fn evaluate_stage_timeout(
    stage_started_ms: i64,
    last_activity_ms: i64,
    now_ms: i64,
) -> HeartbeatTimeoutVerdict {
    let elapsed = now_ms.saturating_sub(stage_started_ms);
    let silence = now_ms.saturating_sub(last_activity_ms);
    if elapsed >= OPTIMIZER_STAGE_HARD_TIMEOUT_MS {
        HeartbeatTimeoutVerdict::HardTimeoutExceeded
    } else if elapsed >= OPTIMIZER_STAGE_SOFT_TIMEOUT_MS && silence >= OPTIMIZER_STAGE_SILENCE_MS {
        HeartbeatTimeoutVerdict::SoftTimeoutSilent
    } else {
        HeartbeatTimeoutVerdict::Active
    }
}

/// Evaluates whole-run activity-heartbeat dynamic timeout (`120 m` soft when silent `>= 8 m` / `160 m` hard, `FD-9 §9.3`).
pub fn evaluate_run_timeout(
    run_started_ms: i64,
    last_activity_ms: i64,
    now_ms: i64,
) -> HeartbeatTimeoutVerdict {
    let elapsed = now_ms.saturating_sub(run_started_ms);
    let silence = now_ms.saturating_sub(last_activity_ms);
    if elapsed >= OPTIMIZER_RUN_HARD_TIMEOUT_MS {
        HeartbeatTimeoutVerdict::HardTimeoutExceeded
    } else if elapsed >= OPTIMIZER_RUN_SOFT_TIMEOUT_MS && silence >= OPTIMIZER_STAGE_SILENCE_MS {
        HeartbeatTimeoutVerdict::SoftTimeoutSilent
    } else {
        HeartbeatTimeoutVerdict::Active
    }
}

/// Truncates a UTF-8 string safely at or below `max_bytes` on a char boundary (`CS-10`).
pub fn truncate_utf8_bytes_safe(input: &str, max_bytes: usize) -> (String, bool) {
    if input.len() <= max_bytes {
        return (input.to_owned(), false);
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    (input[..end].to_owned(), true)
}

/// Redacts and caps a unified diff snapshot to `<= 256 KiB` on a valid UTF-8 boundary (`FD-9 §9.3`).
pub fn redact_and_cap_diff_snapshot(raw_diff: &str, redactor: &SecretRedactor) -> (String, bool) {
    let redacted = redactor.redact(raw_diff);
    truncate_utf8_bytes_safe(&redacted, OPTIMIZER_DIFF_SNAPSHOT_MAX_BYTES)
}

/// Rejects `0`-byte / whitespace-only outputs from any pipeline role so they never spoof `HEALTHY_NOOP` or `PASS` (`S-41`).
pub fn validate_non_empty_role_output(
    role: OptimizationRole,
    raw_output: &str,
    host_id: Option<&str>,
) -> Result<u32, AppError> {
    if raw_output.trim().is_empty() {
        return Err(AppError::from_code(
            ErrorCode::TurnExecutionFailed,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary(format!(
            "角色 {role:?} 返回 0 字节空输出，严禁误判为 HEALTHY_NOOP 或 PASS"
        )));
    }
    Ok(u32::try_from(raw_output.len()).unwrap_or(u32::MAX))
}

/// Computes a deterministic `BLAKE3` digest of every file and symlink in `worktree_path` (excluding `.git`).
/// Any 1-byte modification, added untracked file, deletion, or symlink change alters the digest (`FD-9 §9.3`).
pub fn compute_worktree_blake3_snapshot_sync(worktree_path: &Path) -> Result<String, AppError> {
    let mut entries: BTreeMap<String, PathBuf> = BTreeMap::new();
    let mut stack = vec![worktree_path.to_path_buf()];

    while let Some(dir) = stack.pop() {
        let rd = std::fs::read_dir(&dir).map_err(|e| {
            AppError::from_code(ErrorCode::InternalError, None, None)
                .with_summary(format!("扫描沙箱目录计算 BLAKE3 失败：{e}"))
        })?;
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.eq_ignore_ascii_case(".git") {
                continue;
            }
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            let ft = meta.file_type();
            if ft.is_dir() {
                stack.push(path);
            } else {
                let Ok(rel) = path.strip_prefix(worktree_path) else {
                    continue;
                };
                let rel_norm = rel.to_string_lossy().replace('\\', "/");
                entries.insert(rel_norm, path);
            }
        }
    }

    let mut hasher = blake3::Hasher::new();
    for (rel, abs) in entries {
        hasher.update(rel.as_bytes());
        hasher.update(&[0u8]);
        let meta = std::fs::symlink_metadata(&abs).map_err(|e| {
            AppError::from_code(ErrorCode::InternalError, None, None)
                .with_summary(format!("读取沙箱文件元数据失败：{e}"))
        })?;
        if meta.file_type().is_symlink() {
            hasher.update(b"L:");
            let target = std::fs::read_link(&abs)
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            hasher.update(&(target.len() as u64).to_le_bytes());
            hasher.update(target.as_bytes());
        } else if meta.file_type().is_file() {
            hasher.update(b"F:");
            hasher.update(&meta.len().to_le_bytes());
            let mut file = std::fs::File::open(&abs).map_err(|e| {
                AppError::from_code(ErrorCode::InternalError, None, None)
                    .with_summary(format!("打开沙箱文件计算哈希失败：{e}"))
            })?;
            std::io::copy(&mut file, &mut hasher).map_err(|e| {
                AppError::from_code(ErrorCode::InternalError, None, None)
                    .with_summary(format!("流式读取沙箱文件内容失败：{e}"))
            })?;
        } else {
            hasher.update(b"O:");
        }
        hasher.update(&[0xFFu8]);
    }
    Ok(hasher.finalize().to_hex().to_string())
}

/// Async `spawn_blocking` wrapper around `compute_worktree_blake3_snapshot_sync` (`CS-10`).
pub async fn compute_worktree_blake3_snapshot(worktree_path: &Path) -> Result<String, AppError> {
    let root = worktree_path.to_path_buf();
    tokio::task::spawn_blocking(move || compute_worktree_blake3_snapshot_sync(&root))
        .await
        .map_err(|e| {
            AppError::from_code(ErrorCode::InternalError, None, None)
                .with_summary(format!("BLAKE3 后台快照任务中断：{e}"))
        })?
}

/// Deterministic state machine repairing unescaped double quotes and literal newlines inside
/// JSON string literals emitted by LLMs (`FD-9 §9.3`).
pub fn repair_unescaped_json_quotes(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let len = chars.len();
    let mut out = String::with_capacity(input.len() + 32);
    let mut in_string = false;
    let mut escaped = false;

    for i in 0..len {
        let ch = chars[i];
        if !in_string {
            if ch == '"' {
                in_string = true;
            }
            out.push(ch);
            continue;
        }

        if escaped {
            out.push(ch);
            escaped = false;
            continue;
        }

        match ch {
            '\\' => {
                out.push('\\');
                escaped = true;
            }
            '\n' => {
                out.push_str("\\n");
            }
            '\r' => {}
            '"' => {
                // Peek past horizontal/vertical JSON whitespace to decide if this closes the string.
                let mut j = i + 1;
                while j < len && matches!(chars[j], ' ' | '\t' | '\n' | '\r') {
                    j += 1;
                }
                let is_closing = if j >= len {
                    true
                } else {
                    match chars[j] {
                        ':' | '}' | ']' => true,
                        ',' => {
                            // After `,`, skip whitespace: valid JSON continues with a value or key starter.
                            let mut k = j + 1;
                            while k < len && matches!(chars[k], ' ' | '\t' | '\n' | '\r') {
                                k += 1;
                            }
                            if k >= len {
                                true
                            } else {
                                matches!(
                                    chars[k],
                                    '"' | '{' | '[' | ']' | '}' | '-' | '0'..='9' | 't' | 'f' | 'n'
                                )
                            }
                        }
                        _ => false,
                    }
                };
                if is_closing {
                    in_string = false;
                    out.push('"');
                } else {
                    out.push_str("\\\"");
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// Extracts `<TAG_NAME>...</TAG_NAME>` from role output and parses JSON with unescaped-quote repair (`FD-9 §9.3`).
pub fn extract_tagged_json_lenient<T: DeserializeOwned>(
    raw: &str,
    tag_name: &str,
    host_id: Option<&str>,
) -> Result<Option<T>, AppError> {
    let open = format!("<{tag_name}>");
    let close = format!("</{tag_name}>");
    let Some(start_idx) = raw.find(&open) else {
        return Ok(None);
    };
    let after_open = &raw[start_idx + open.len()..];
    let Some(end_idx) = after_open.find(&close) else {
        return Err(AppError::from_code(
            ErrorCode::TurnExecutionFailed,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary(format!("结构化标签 <{tag_name}> 缺少闭合标签")));
    };
    let mut body = after_open[..end_idx].trim();
    if let Some(stripped) = body.strip_prefix("```json") {
        body = stripped.trim();
        if let Some(end_fence) = body.strip_suffix("```") {
            body = end_fence.trim();
        }
    } else if let Some(stripped) = body.strip_prefix("```") {
        body = stripped.trim();
        if let Some(end_fence) = body.strip_suffix("```") {
            body = end_fence.trim();
        }
    }

    if let Ok(parsed) = serde_json::from_str::<T>(body) {
        return Ok(Some(parsed));
    }
    let repaired = repair_unescaped_json_quotes(body);
    let parsed = serde_json::from_str::<T>(&repaired).map_err(|e| {
        AppError::from_code(
            ErrorCode::TurnExecutionFailed,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary(format!("解析 <{tag_name}> 结构化 JSON 失败：{e}"))
    })?;
    Ok(Some(parsed))
}

/// Extracts prioritized root-cause diagnostic lines (`FAIL`, `error[E`, `AssertionError`, `panicked at`)
/// from compiler/test logs instead of blindly truncating tail bytes, with full redaction (`FD-9 §9.3`).
pub fn extract_root_cause_excerpt(raw_log: &str, redactor: &SecretRedactor) -> String {
    let lines: Vec<&str> = raw_log.lines().collect();
    let mut selected: Vec<&str> = Vec::new();
    let mut picked_indices = std::collections::HashSet::new();

    for (idx, line) in lines.iter().enumerate() {
        let is_priority = line.contains("error[E")
            || line.contains("error:")
            || line.contains("FAIL")
            || line.contains("FAILED")
            || line.contains("AssertionError")
            || line.contains("panicked at")
            || line.contains("assertion `");
        if is_priority {
            let end = (idx + 3).min(lines.len());
            for (j, ctx_line) in lines.iter().enumerate().take(end).skip(idx) {
                if picked_indices.insert(j) {
                    selected.push(ctx_line);
                }
            }
            if selected.len() >= 24 {
                break;
            }
        }
    }

    let joined = if selected.is_empty() {
        lines
            .iter()
            .rev()
            .filter(|l| !l.trim().is_empty())
            .take(12)
            .copied()
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        selected.join("\n")
    };

    let clean = sanitize_optimizer_text(&joined, redactor);
    let (capped, _) = truncate_utf8_bytes_safe(&clean, ROOT_CAUSE_MAX_BYTES);
    capped
}

/// Returns `true` if `rel_path` is a test / spec / story file (exempt from production LoC cap).
pub fn is_test_file_path(rel_path: &str) -> bool {
    let norm = rel_path.trim().replace('\\', "/").to_ascii_lowercase();
    norm.starts_with("tests/")
        || norm.contains("/tests/")
        || norm.contains("/__tests__/")
        || norm.contains(".test.")
        || norm.contains(".spec.")
        || norm.ends_with("_test.rs")
        || norm.ends_with("_tests.rs")
        || norm.ends_with(".stories.tsx")
        || norm.ends_with(".stories.ts")
}

/// Returns `true` if `rel_path` is a non-test frontend production source/style file (`FD-9 §9.3`).
pub fn is_frontend_prod_file(rel_path: &str) -> bool {
    if is_test_file_path(rel_path) {
        return false;
    }
    let norm = rel_path.trim().replace('\\', "/").to_ascii_lowercase();
    if norm.contains("/bridge/generated/") {
        return false;
    }
    let ext = Path::new(&norm)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    matches!(ext, "tsx" | "ts" | "jsx" | "css" | "scss" | "html" | "vue" | "svelte")
}

/// Returns `true` if `rel_path` touches sensitive credential / CI / metadata files or fails path normalization (fail-closed).
pub fn is_sensitive_blocked_path(rel_path: &str) -> bool {
    let Ok(clean) = validate_repo_relative_path(rel_path, None) else {
        return true;
    };
    let norm = clean.to_ascii_lowercase();
    let file_name = Path::new(&norm)
        .file_name()
        .and_then(|f| f.to_str())
        .unwrap_or("");
    file_name == ".git"
        || file_name == ".env"
        || file_name.starts_with(".env.")
        || file_name.ends_with(".pem")
        || file_name.ends_with(".key")
        || file_name.ends_with(".p12")
        || file_name.ends_with(".pfx")
        || file_name.starts_with("id_rsa")
        || file_name.starts_with("id_ed25519")
        || file_name == "credentials.json"
        || file_name == "secrets.json"
        || norm.starts_with(".git/")
        || norm.contains("/.git/")
        || norm.starts_with(".github/workflows/")
}

fn path_matches_pattern(norm_rel_path: &str, pattern: &str) -> bool {
    let pat_raw = pattern.trim().replace('\\', "/");
    let pat = pat_raw.trim_start_matches("./");
    if pat.is_empty() || pat.contains("..") {
        return false;
    }
    if pat.ends_with('/') {
        norm_rel_path.starts_with(pat)
    } else {
        norm_rel_path == pat || norm_rel_path.starts_with(&format!("{pat}/"))
    }
}

/// Checks whether a changed path is permitted by Gate 1 (`Architect` whitelist + auto-allowed co-located `.css`
/// for frontend paths + scoped test files, `FD-9 §9.3`). Strictly rejects `..` / absolute / `.git` paths.
pub fn is_path_covered_by_gate1_whitelist(
    rel_path: &str,
    architect_whitelist: &[String],
    slice_allowed_paths: &[String],
) -> bool {
    let Ok(norm) = validate_repo_relative_path(rel_path, None) else {
        return false;
    };
    if is_sensitive_blocked_path(&norm) {
        return false;
    }
    if architect_whitelist
        .iter()
        .any(|pat| path_matches_pattern(&norm, pat))
    {
        return true;
    }

    // Auto-allow co-located `.css` in the same directory as any whitelisted frontend path (`FD-9 §9.3`).
    if norm.to_ascii_lowercase().ends_with(".css")
        && let Some(parent_dir) = Path::new(&norm).parent().and_then(|p| p.to_str())
    {
        let parent_clean = parent_dir.trim_end_matches('/');
        let has_colocated_frontend = architect_whitelist.iter().any(|pat| {
            let pat_norm = pat.trim().replace('\\', "/");
            let pat_lower = pat_norm.to_ascii_lowercase();
            let looks_frontend = pat_lower.starts_with("apps/client/")
                || pat_lower.starts_with("web/")
                || pat_lower.starts_with("ui/")
                || pat_lower.starts_with("frontend/")
                || pat_lower.ends_with(".tsx")
                || pat_lower.ends_with(".ts")
                || pat_lower.ends_with(".jsx")
                || pat_lower.ends_with(".vue")
                || pat_lower.ends_with(".svelte");
            if !looks_frontend {
                return false;
            }
            let pat_dir = if pat_norm.ends_with('/') {
                pat_norm.trim_end_matches('/')
            } else {
                Path::new(&pat_norm)
                    .parent()
                    .and_then(|p| p.to_str())
                    .unwrap_or("")
            };
            !pat_dir.is_empty() && (parent_clean == pat_dir || parent_clean.starts_with(&format!("{pat_dir}/")))
        });
        if has_colocated_frontend {
            return true;
        }
    }

    // Test files are allowed when scoped inside slice allowed_paths or same crate/app root as a whitelisted path.
    if is_test_file_path(&norm) {
        if slice_allowed_paths
            .iter()
            .any(|pat| path_matches_pattern(&norm, pat))
        {
            return true;
        }
        // Allow sibling `tests/` inside same crate/package root (e.g., `crates/cc-engine/tests/...` for `crates/cc-engine/src/...`).
        let norm_parts: Vec<&str> = norm.split('/').collect();
        for pat in architect_whitelist {
            let pat_norm = pat.trim().replace('\\', "/");
            let pat_parts: Vec<&str> = pat_norm.split('/').collect();
            if pat_parts.len() >= 2
                && norm_parts.len() >= 2
                && pat_parts[0] == norm_parts[0]
                && pat_parts[1] == norm_parts[1]
            {
                return true;
            }
            if pat_parts.first() == Some(&"src") && norm_parts.first() == Some(&"tests") {
                return true;
            }
        }
    }

    false
}

/// Validates that `Architect`'s proposed whitelist respects the `<= 4` production file hard cap (`FD-9 §9.3`).
pub fn validate_architect_whitelist(
    whitelist_files: &[String],
    host_id: Option<&str>,
) -> Result<Vec<String>, AppError> {
    let mut normalized = Vec::new();
    let mut prod_count = 0usize;
    for raw in whitelist_files {
        let clean = validate_repo_relative_path(raw, host_id)?;
        if is_sensitive_blocked_path(&clean) {
            return Err(AppError::from_code(
                ErrorCode::OptimizerGateFailed,
                host_id.map(str::to_owned),
                None,
            )
            .with_summary(format!("Architect 白名单禁止包含敏感文件：{clean}")));
        }
        if !is_test_file_path(&clean) {
            prod_count += 1;
        }
        if !normalized.contains(&clean) {
            normalized.push(clean);
        }
    }
    if prod_count == 0 {
        return Err(AppError::from_code(
            ErrorCode::OptimizerGateFailed,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("Architect 白名单须至少包含 1 个受控目标文件"));
    }
    if prod_count > OPTIMIZER_MAX_PRODUCTION_FILES {
        return Err(AppError::from_code(
            ErrorCode::OptimizerGateFailed,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary(format!(
            "Architect 生产文件白名单超出硬上限（{prod_count} > {OPTIMIZER_MAX_PRODUCTION_FILES}）"
        )));
    }
    Ok(normalized)
}

/// Per-file diff line counts collected from the isolated worktree (`S-41`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFileDiffStat {
    pub rel_path: String,
    pub additions: u32,
    pub deletions: u32,
}

/// Result of running one Gate 4 verify command inside the isolated worktree (`S-41`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateCommandOutput {
    pub exit_code: i32,
    pub combined_log: String,
}

/// Injectable Gate 4 command runner seam for deterministic vertical TDD (`CS-08`).
pub trait GateCommandRunner: Send + Sync {
    fn run_verify_command<'a>(
        &'a self,
        worktree_path: &'a Path,
        command_str: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<GateCommandOutput, AppError>> + Send + 'a>>;
}

async fn read_bounded_gate_pipe<R: AsyncRead + Unpin>(mut reader: R, cap: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        match reader.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let remaining = cap.saturating_sub(out.len());
                if remaining > 0 {
                    out.extend_from_slice(&buf[..n.min(remaining)]);
                }
            }
        }
    }
    out
}

/// Production Gate 4 command runner executing inside the isolated worktree with Layer-0
/// `ProcessTreeGuard` (`killpg` on Unix / Win32 `JobObject`), bounded pipe capture & redacted timeout (`CS-10`).
#[derive(Debug, Default)]
pub struct SystemGateCommandRunner;

impl GateCommandRunner for SystemGateCommandRunner {
    fn run_verify_command<'a>(
        &'a self,
        worktree_path: &'a Path,
        command_str: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<GateCommandOutput, AppError>> + Send + 'a>> {
        let wt = worktree_path.to_path_buf();
        let cmd_owned = command_str.to_owned();
        Box::pin(async move {
            let redactor = SecretRedactor::new();
            let mut cmd = if cfg!(windows) {
                let mut c = Command::new("cmd.exe");
                c.args(["/C", &cmd_owned]);
                c
            } else {
                let mut c = Command::new("/bin/sh");
                c.args(["-c", &cmd_owned]);
                c
            };
            cmd.current_dir(&wt)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .env("GIT_TERMINAL_PROMPT", "0")
                .env("LC_ALL", "C")
                .kill_on_drop(true);
            configure_tokio_command_process_group(&mut cmd);

            let mut child = cmd.spawn().map_err(|e| {
                AppError::from_code(ErrorCode::OptimizerGateFailed, None, None)
                    .with_summary(format!("Gate 4 启动验证命令失败：{e}"))
            })?;

            let proc_guard = create_native_process_tree_guard(None).ok();
            if let (Some(g), Some(pid)) = (proc_guard.as_deref(), child.id()) {
                let _ = g.attach(pid);
            }

            let stdout_task = child
                .stdout
                .take()
                .map(|s| tokio::spawn(read_bounded_gate_pipe(s, GATE_VERIFY_PIPE_CAP_BYTES)));
            let stderr_task = child
                .stderr
                .take()
                .map(|s| tokio::spawn(read_bounded_gate_pipe(s, GATE_VERIFY_PIPE_CAP_BYTES)));

            let wait_res = tokio::time::timeout(
                Duration::from_secs(GATE_VERIFY_CMD_TIMEOUT_SECS),
                child.wait(),
            )
            .await;

            let (exit_code, timed_out) = match wait_res {
                Ok(Ok(status)) => (status.code().unwrap_or(1), false),
                Ok(Err(_)) => (1, false),
                Err(_) => {
                    if let Some(g) = proc_guard.as_deref() {
                        let _ = g.terminate_tree();
                    }
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                    (124, true)
                }
            };
            // Always reap any lingering grandchildren before worktree cleanup!
            if let Some(g) = proc_guard.as_deref() {
                let _ = g.terminate_tree();
            }

            let stdout_bytes = match stdout_task {
                Some(h) => h.await.unwrap_or_default(),
                None => Vec::new(),
            };
            let stderr_bytes = match stderr_task {
                Some(h) => h.await.unwrap_or_default(),
                None => Vec::new(),
            };

            if timed_out {
                let scrubbed_cmd = sanitize_optimizer_text(&cmd_owned, &redactor);
                return Err(
                    AppError::from_code(ErrorCode::OptimizerGateFailed, None, None).with_summary(
                        format!(
                            "Gate 4 验证命令超时（>{GATE_VERIFY_CMD_TIMEOUT_SECS}s）：{scrubbed_cmd}"
                        ),
                    ),
                );
            }

            let stdout = String::from_utf8_lossy(&stdout_bytes);
            let stderr = String::from_utf8_lossy(&stderr_bytes);
            let combined_log = if stderr.is_empty() {
                stdout.into_owned()
            } else if stdout.is_empty() {
                stderr.into_owned()
            } else {
                format!("{stdout}\n{stderr}")
            };
            Ok(GateCommandOutput {
                exit_code,
                combined_log,
            })
        })
    }
}

/// Inputs to the anti-deadlock 4-Gate Verifier (`FD-9 §9.3`).
pub struct FourGateInput<'a> {
    pub worktree_path: &'a Path,
    pub surface_kind: OptimizationSurfaceKind,
    pub arch_consolidation: bool,
    pub architect_whitelist: &'a [String],
    pub slice_allowed_paths: &'a [String],
    pub fast_verify_commands: &'a [String],
    pub changed_files: &'a [ChangedFileDiffStat],
    pub unified_diff: &'a str,
    pub safety_guard: &'a dyn CommandSafetyGuard,
    pub cmd_runner: &'a dyn GateCommandRunner,
    pub redactor: &'a SecretRedactor,
    pub run_gate4: bool,
}

/// Evaluates all 4 anti-deadlock gates in sequence and returns a fully redacted `FourGateEvaluationDto`.
pub async fn evaluate_four_gates(input: FourGateInput<'_>) -> Result<FourGateEvaluationDto, AppError> {
    let mut checks = Vec::with_capacity(4);
    let mut prod_files = 0u32;
    let mut test_files = 0u32;
    let mut frontend_prod_files = 0u32;
    let mut net_prod_loc = 0i32;
    let mut total_changed_loc = 0u32;
    let mut gate1_violations = Vec::new();

    for stat in input.changed_files {
        let norm_rel = match validate_repo_relative_path(&stat.rel_path, None) {
            Ok(valid) => valid,
            Err(_) => {
                gate1_violations.push(format!("非法变更路径（越界/穿越）：{}", stat.rel_path));
                continue;
            }
        };
        let is_test = is_test_file_path(&norm_rel);
        if is_test {
            test_files = test_files.saturating_add(1);
        } else {
            prod_files = prod_files.saturating_add(1);
            let delta = (stat.additions as i64).saturating_sub(stat.deletions as i64);
            net_prod_loc = net_prod_loc.saturating_add(delta.clamp(i32::MIN as i64, i32::MAX as i64) as i32);
            if is_frontend_prod_file(&norm_rel) {
                frontend_prod_files = frontend_prod_files.saturating_add(1);
            }
        }
        total_changed_loc = total_changed_loc
            .saturating_add(stat.additions)
            .saturating_add(stat.deletions);

        if is_sensitive_blocked_path(&norm_rel) {
            gate1_violations.push(format!("禁止修改敏感文件：{norm_rel}"));
        } else if !is_path_covered_by_gate1_whitelist(
            &norm_rel,
            input.architect_whitelist,
            input.slice_allowed_paths,
        ) {
            gate1_violations.push(format!("越出白名单：{norm_rel}"));
        }
    }

    // Gate 1: Whitelist & Sensitive File Guard (auto-allows co-located `.css`)
    let gate1_passed = !input.changed_files.is_empty() && gate1_violations.is_empty();
    let gate1_detail = if input.changed_files.is_empty() {
        "沙箱未产生任何代码改动".to_owned()
    } else if gate1_passed {
        format!(
            "全部 {} 个变更文件均在受控白名单内（含同模块 .css 自动放行）",
            input.changed_files.len()
        )
    } else {
        sanitize_optimizer_text(&gate1_violations.join("; "), input.redactor)
    };
    checks.push(SingleGateCheckDto {
        gate_no: 1,
        gate_name: "白名单与敏感文件守卫".into(),
        passed: gate1_passed,
        detail: gate1_detail,
    });

    // Gate 2: Declarative Invariants, SecretRedactor Zero-Leak & `surface_kind` Anti-Deadlock UI Guard
    let mut leaked_secret = false;
    for line in input.unified_diff.lines() {
        if let Some(added_body) = line.strip_prefix('+')
            && !line.starts_with("+++")
            && (input.redactor.redact(added_body) != added_body
                || input.redactor.redact(line) != line)
        {
            leaked_secret = true;
            break;
        }
    }
    let ui_guard_ok = match input.surface_kind {
        OptimizationSurfaceKind::BackendState | OptimizationSurfaceKind::HostRuntime => true,
        OptimizationSurfaceKind::UiUx => frontend_prod_files >= 1,
    };
    let gate2_passed = !leaked_secret && ui_guard_ok;
    let gate2_detail = if leaked_secret {
        "检测到新增 Diff 含疑似明文密钥或凭据，Gate 2 已拦截".to_owned()
    } else if !ui_guard_ok {
        "UiUx 切片要求至少包含 1 个非测试前端生产文件改动（防纯测试充数）".to_owned()
    } else {
        match input.surface_kind {
            OptimizationSurfaceKind::UiUx => {
                format!("零密钥泄漏；UiUx 切片含 {frontend_prod_files} 个前端生产文件改动")
            }
            OptimizationSurfaceKind::BackendState | OptimizationSurfaceKind::HostRuntime => {
                format!(
                    "零密钥泄漏；{:?} 切片已按 surface_kind 豁免前端 UI 文件要求（零死锁）",
                    input.surface_kind
                )
            }
        }
    };
    checks.push(SingleGateCheckDto {
        gate_no: 2,
        gate_name: "不变量、零密钥与 surface_kind 守卫".into(),
        passed: gate2_passed,
        detail: gate2_detail,
    });

    // Gate 3: Production File Count & Net LoC Budget (Test LoC exempt up to 3x total ceiling)
    let net_prod_cap = if input.arch_consolidation {
        OPTIMIZER_MAX_NET_PROD_LOC_CONSOLIDATION
    } else {
        OPTIMIZER_MAX_NET_PROD_LOC_NORMAL
    };
    let total_loc_cap = net_prod_cap.saturating_mul(3);
    let gate3_files_ok = (prod_files as usize) <= OPTIMIZER_MAX_PRODUCTION_FILES;
    let gate3_prod_loc_ok = net_prod_loc <= (net_prod_cap as i32);
    let gate3_total_loc_ok = (total_changed_loc as usize) <= total_loc_cap;
    let gate3_passed = gate3_files_ok && gate3_prod_loc_ok && gate3_total_loc_ok;
    let gate3_detail = if gate3_passed {
        format!(
            "生产文件 {prod_files}/{OPTIMIZER_MAX_PRODUCTION_FILES}，生产净增 {net_prod_loc}/{net_prod_cap} 行（测试行数已豁免，总变更 {total_changed_loc}/{total_loc_cap} 行）"
        )
    } else {
        format!(
            "超出预算：生产文件 {prod_files}/{OPTIMIZER_MAX_PRODUCTION_FILES}，生产净增 {net_prod_loc}/{net_prod_cap}，总变更 {total_changed_loc}/{total_loc_cap}"
        )
    };
    checks.push(SingleGateCheckDto {
        gate_no: 3,
        gate_name: "生产文件数与净增行数预算".into(),
        passed: gate3_passed,
        detail: gate3_detail,
    });

    // Gate 4: Isolated Worktree Fast Verify Commands + Root-Cause Log Extraction
    let mut root_cause_excerpt: Option<String> = None;
    let gate4_passed = if !input.run_gate4 {
        checks.push(SingleGateCheckDto {
            gate_no: 4,
            gate_name: "隔离沙箱定向快测门禁".into(),
            passed: false,
            detail: "前置门禁未通过或 Tester 要求返工，已跳过冗余 Gate 4 执行".into(),
        });
        false
    } else if !(gate1_passed && gate2_passed && gate3_passed) {
        checks.push(SingleGateCheckDto {
            gate_no: 4,
            gate_name: "隔离沙箱定向快测门禁".into(),
            passed: false,
            detail: "前置门禁 1–3 未通过，已跳过 Gate 4".into(),
        });
        false
    } else {
        let mut all_cmds_ok = true;
        let mut fail_detail = String::new();
        for cmd in input.fast_verify_commands {
            let trimmed = cmd.trim();
            if trimmed.is_empty() {
                continue;
            }
            let lower = trimmed.to_ascii_lowercase();
            if lower.contains("playwright") || lower.contains("test:e2e") {
                all_cmds_ok = false;
                fail_detail = format!("禁止在 Gate 4 快测中执行慢速浏览器 E2E：{trimmed}");
                root_cause_excerpt = Some(sanitize_optimizer_text(&fail_detail, input.redactor));
                break;
            }
            if let SafetyVerdict::Block { rule_id, .. } = input.safety_guard.evaluate(trimmed) {
                all_cmds_ok = false;
                fail_detail = format!("Gate 4 命令被第 0 层安全护栏拦截（{rule_id}）");
                root_cause_excerpt = Some(sanitize_optimizer_text(&fail_detail, input.redactor));
                break;
            }
            let out = input
                .cmd_runner
                .run_verify_command(input.worktree_path, trimmed)
                .await?;
            if out.exit_code != 0 {
                all_cmds_ok = false;
                let excerpt = extract_root_cause_excerpt(&out.combined_log, input.redactor);
                fail_detail = format!(
                    "验证命令 `{}` 失败（exit={}）",
                    sanitize_optimizer_text(trimmed, input.redactor),
                    out.exit_code
                );
                root_cause_excerpt = Some(excerpt);
                break;
            }
        }
        checks.push(SingleGateCheckDto {
            gate_no: 4,
            gate_name: "隔离沙箱定向快测门禁".into(),
            passed: all_cmds_ok,
            detail: if all_cmds_ok {
                format!("全部 {} 条隔离沙箱定向快测命令通过", input.fast_verify_commands.len())
            } else {
                sanitize_optimizer_text(&fail_detail, input.redactor)
            },
        });
        all_cmds_ok
    };

    let all_passed = gate1_passed && gate2_passed && gate3_passed && gate4_passed;
    if !all_passed && root_cause_excerpt.is_none() {
        let reasons: Vec<String> = checks
            .iter()
            .filter(|c| !c.passed)
            .map(|c| format!("Gate {}: {}", c.gate_no, c.detail))
            .collect();
        root_cause_excerpt = Some(sanitize_optimizer_text(&reasons.join(" | "), input.redactor));
    }

    Ok(FourGateEvaluationDto {
        all_passed,
        production_files_changed: prod_files,
        test_files_changed: test_files,
        frontend_prod_files_changed: frontend_prod_files,
        net_prod_loc,
        total_changed_loc,
        checks,
        root_cause_excerpt,
    })
}
