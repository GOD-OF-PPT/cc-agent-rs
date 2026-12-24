//! Goal Mode 2.0 Autonomous Loop Engine (`S-23` / `UC-12` / `GAS-01` / `domain-spec.md` §4).
//!
//! Deep module encapsulating:
//! - Constitutional `GoalContractDto` validation (`CommandSafetyGuard` on `verify_command`)
//! - Symlink-safe `.agents/task/goal.json` atomic persistence
//! - Monotonic `Acceptance Ratchet` tamper detection & restoration (`GOAL_RATCHET_VIOLATION`)
//! - Host-independent `Verify Gate` subprocess execution with `ProcessTreeGuard` atomic cleanup
//!   and bounded tail-truncated `SecretRedactor` output capture
//! - Deterministic continuation prompt synthesis for autonomous Goal iterations

use cc_adapters::{
    CommandSafetyGuard, SafetyVerdict, configure_tokio_command_process_group,
    create_native_process_tree_guard,
};
use cc_crypto::SecretRedactor;
use cc_protocol::{
    AppError, ErrorCode, GoalAcceptanceCriterion, GoalContractDto, GoalRunStatus,
    GoalStateSnapshot, default_goal_completion_promise,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::process::Command;

pub const GOAL_MIN_MAX_ITERATIONS: u32 = 1;
pub const GOAL_MAX_MAX_ITERATIONS: u32 = 50;
pub const GOAL_MIN_ROTATE_PERCENT: u8 = 50;
pub const GOAL_MAX_ROTATE_PERCENT: u8 = 95;
pub const GOAL_MAX_AC_COUNT: usize = 50;
pub const GOAL_MAX_OBJECTIVE_CHARS: usize = 4_000;
pub const GOAL_DEFAULT_STALL_THRESHOLD: u32 = 3;
pub const GOAL_VERIFY_OUTPUT_MAX_BYTES: usize = 8 * 1024;
pub const GOAL_VERIFY_CAPTURE_CAP_BYTES: usize = 64 * 1024;
pub const GOAL_VERIFY_DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// Result of merging `.agents/task/goal.json` against the authoritative `Acceptance Ratchet`.
#[derive(Debug, Clone)]
pub struct RatchetMergeOutcome {
    pub merged_contract: GoalContractDto,
    pub newly_locked_count: u32,
    pub ratchet_violated: bool,
    pub violation_detail: Option<String>,
}

/// Result of running the host-independent `Verify Gate` command in a task worktree.
#[derive(Debug, Clone)]
pub struct VerifyGateOutcome {
    pub exit_code: i32,
    pub output_excerpt: String,
    pub timed_out: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorkspaceGoalFile {
    pub objective: String,
    #[serde(default)]
    pub acceptance_criteria: Vec<GoalAcceptanceCriterion>,
    #[serde(default)]
    pub verify_command: Option<String>,
    pub max_iterations: u32,
    #[serde(default)]
    pub auto_rotate_context: bool,
    pub context_rotate_percent: u8,
    #[serde(default = "default_goal_completion_promise")]
    pub completion_promise: String,
    #[serde(default)]
    pub status: Option<GoalRunStatus>,
    #[serde(default)]
    pub current_iteration: u32,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum WorkspaceGoalFileFormat {
    Flat(WorkspaceGoalFile),
    Nested { contract: GoalContractDto },
}

fn redact_in_place(target: &mut String, redactor: &SecretRedactor) {
    if let std::borrow::Cow::Owned(cleaned) = redactor.redact_cow(target) {
        *target = cleaned;
    }
}

/// Scrubs all user/agent-supplied text fields inside `GoalContractDto` (`CS-10`).
pub fn redact_goal_contract(contract: &mut GoalContractDto, redactor: &SecretRedactor) {
    redact_in_place(&mut contract.objective, redactor);
    if let Some(cmd) = &mut contract.verify_command {
        redact_in_place(cmd, redactor);
    }
    redact_in_place(&mut contract.completion_promise, redactor);
    for ac in &mut contract.acceptance_criteria {
        redact_in_place(&mut ac.id, redactor);
        redact_in_place(&mut ac.title, redactor);
        redact_in_place(&mut ac.evidence, redactor);
    }
}

/// Scrubs all outbound text fields inside `GoalStateSnapshot` (`S-23` §五 / `CS-10`).
pub fn redact_goal_state(state: &mut GoalStateSnapshot, redactor: &SecretRedactor) {
    redact_goal_contract(&mut state.contract, redactor);
    if let Some(excerpt) = &mut state.last_verify_output_excerpt {
        redact_in_place(excerpt, redactor);
    }
    if let Some(reason) = &mut state.status_reason {
        redact_in_place(reason, redactor);
    }
}

/// Counts `(locked_ac_count, passed_ac_count, total_ac_count)` on a `GoalContractDto`.
pub fn count_goal_criteria(contract: &GoalContractDto) -> (u32, u32, u32) {
    let locked = u32::try_from(
        contract
            .acceptance_criteria
            .iter()
            .filter(|ac| ac.locked)
            .count(),
    )
    .unwrap_or(u32::MAX);
    let passed = u32::try_from(
        contract
            .acceptance_criteria
            .iter()
            .filter(|ac| ac.passes)
            .count(),
    )
    .unwrap_or(u32::MAX);
    let total = u32::try_from(contract.acceptance_criteria.len()).unwrap_or(u32::MAX);
    (locked, passed, total)
}

/// Parses, validates, safety-checks, and redacts a client-supplied `GoalContractDto` JSON payload.
pub fn validate_and_sanitize_goal_contract(
    raw_json: &str,
    safety_guard: &dyn CommandSafetyGuard,
    redactor: &SecretRedactor,
    host_id: Option<&str>,
) -> Result<GoalContractDto, AppError> {
    let mut contract: GoalContractDto = serde_json::from_str(raw_json.trim()).map_err(|_| {
        AppError::from_code(
            ErrorCode::InvalidGoalContract,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("Goal 2.0 契约 JSON 格式无效，请检查字段后重试")
    })?;

    contract.objective = contract.objective.trim().to_owned();
    if contract.objective.is_empty()
        || contract.objective.chars().count() > GOAL_MAX_OBJECTIVE_CHARS
    {
        return Err(AppError::from_code(
            ErrorCode::InvalidGoalContract,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("请填写有效的最终目标（1 至 4,000 字符）"));
    }

    if contract.acceptance_criteria.is_empty()
        || contract.acceptance_criteria.len() > GOAL_MAX_AC_COUNT
    {
        return Err(AppError::from_code(
            ErrorCode::InvalidGoalContract,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("请至少定义 1 条验收标准（最多 50 条）"));
    }

    let mut seen_ids = HashSet::with_capacity(contract.acceptance_criteria.len());
    for (idx, ac) in contract.acceptance_criteria.iter_mut().enumerate() {
        ac.id = ac.id.trim().to_owned();
        if ac.id.is_empty() {
            ac.id = format!("ac-{}", idx + 1);
        }
        if !seen_ids.insert(ac.id.clone()) {
            return Err(AppError::from_code(
                ErrorCode::InvalidGoalContract,
                host_id.map(str::to_owned),
                None,
            )
            .with_summary(format!("验收标准 ID `{}` 重复，请确保每条 AC 标识唯一", ac.id)));
        }
        ac.title = ac.title.trim().to_owned();
        if ac.title.is_empty() {
            return Err(AppError::from_code(
                ErrorCode::InvalidGoalContract,
                host_id.map(str::to_owned),
                None,
            )
            .with_summary("验收标准标题不可为空，请补全全部验收项"));
        }
        ac.evidence = ac.evidence.trim().to_owned();
        if ac.passes {
            ac.locked = true;
        }
    }

    if !(GOAL_MIN_MAX_ITERATIONS..=GOAL_MAX_MAX_ITERATIONS).contains(&contract.max_iterations) {
        return Err(AppError::from_code(
            ErrorCode::InvalidGoalContract,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("最大自主迭代轮次须位于 1 至 50 之间"));
    }

    if !(GOAL_MIN_ROTATE_PERCENT..=GOAL_MAX_ROTATE_PERCENT)
        .contains(&contract.context_rotate_percent)
    {
        return Err(AppError::from_code(
            ErrorCode::InvalidGoalContract,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("上下文自动轮转阈值须位于 50% 至 95% 之间"));
    }

    contract.completion_promise = contract.completion_promise.trim().to_owned();
    if contract.completion_promise.is_empty() {
        contract.completion_promise = default_goal_completion_promise();
    }

    contract.verify_command = contract
        .verify_command
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if let Some(ref cmd) = contract.verify_command
        && matches!(safety_guard.evaluate(cmd), SafetyVerdict::Block { .. })
    {
        return Err(AppError::from_code(
            ErrorCode::InvalidGoalContract,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("验证命令命中系统安全护栏，禁止保存"));
    }

    redact_goal_contract(&mut contract, redactor);
    Ok(contract)
}

/// Enforces `Acceptance Ratchet` immutability on a client `GoalControlAction::Update` request (`S-23` §一/§三).
pub fn enforce_ratchet_on_client_update(
    prev: &GoalContractDto,
    next: &mut GoalContractDto,
    host_id: Option<&str>,
) -> Result<(), AppError> {
    let mut next_index: HashMap<String, usize> = HashMap::with_capacity(next.acceptance_criteria.len());
    for (idx, ac) in next.acceptance_criteria.iter().enumerate() {
        next_index.insert(ac.id.clone(), idx);
    }

    for locked_prev in prev.acceptance_criteria.iter().filter(|ac| ac.locked) {
        let Some(&idx) = next_index.get(&locked_prev.id) else {
            return Err(AppError::from_code(
                ErrorCode::GoalRatchetViolation,
                host_id.map(str::to_owned),
                None,
            ));
        };
        let candidate = &mut next.acceptance_criteria[idx];
        if candidate.title != locked_prev.title || !candidate.locked || !candidate.passes {
            return Err(AppError::from_code(
                ErrorCode::GoalRatchetViolation,
                host_id.map(str::to_owned),
                None,
            ));
        }
        if candidate.evidence.is_empty() && !locked_prev.evidence.is_empty() {
            candidate.evidence = locked_prev.evidence.clone();
        }
    }

    for ac in &mut next.acceptance_criteria {
        if ac.passes {
            ac.locked = true;
        }
    }
    Ok(())
}

fn ensure_safe_agents_task_dir(worktree: &Path, host_id: Option<&str>) -> Result<PathBuf, AppError> {
    let agents_dir = worktree.join(".agents");
    if let Ok(meta) = std::fs::symlink_metadata(&agents_dir) {
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(AppError::from_code(
                ErrorCode::InvalidGoalContract,
                host_id.map(str::to_owned),
                None,
            )
            .with_summary("工作区 .agents 路径存在非法符号链接，已拒绝读写 goal.json"));
        }
    } else {
        std::fs::create_dir(&agents_dir).map_err(|_| {
            AppError::from_code(
                ErrorCode::InvalidGoalContract,
                host_id.map(str::to_owned),
                None,
            )
            .with_summary("无法创建 .agents 目录写入 goal.json")
        })?;
    }

    let task_dir = agents_dir.join("task");
    if let Ok(meta) = std::fs::symlink_metadata(&task_dir) {
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(AppError::from_code(
                ErrorCode::InvalidGoalContract,
                host_id.map(str::to_owned),
                None,
            )
            .with_summary("工作区 .agents/task 路径存在非法符号链接，已拒绝读写 goal.json"));
        }
    } else {
        std::fs::create_dir(&task_dir).map_err(|_| {
            AppError::from_code(
                ErrorCode::InvalidGoalContract,
                host_id.map(str::to_owned),
                None,
            )
            .with_summary("无法创建 .agents/task 目录写入 goal.json")
        })?;
    }

    Ok(task_dir)
}

/// Atomically writes `.agents/task/goal.json` without following symlinks (`CS-10`).
pub fn write_workspace_goal_json(
    worktree: &Path,
    state: &GoalStateSnapshot,
    host_id: Option<&str>,
) -> Result<PathBuf, AppError> {
    let task_dir = ensure_safe_agents_task_dir(worktree, host_id)?;
    let target = task_dir.join("goal.json");
    if let Ok(meta) = std::fs::symlink_metadata(&target)
        && (meta.file_type().is_symlink() || !meta.is_file())
    {
        return Err(AppError::from_code(
            ErrorCode::InvalidGoalContract,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("工作区 .agents/task/goal.json 为符号链接，已拒绝覆盖写入"));
    }
    let tmp = task_dir.join(".goal.json.tmp");
    if let Ok(meta) = std::fs::symlink_metadata(&tmp)
        && meta.file_type().is_symlink()
    {
        return Err(AppError::from_code(
            ErrorCode::InvalidGoalContract,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("工作区临时文件存在符号链接逃逸风险，已中止写入"));
    }

    let payload = WorkspaceGoalFile {
        objective: state.contract.objective.clone(),
        acceptance_criteria: state.contract.acceptance_criteria.clone(),
        verify_command: state.contract.verify_command.clone(),
        max_iterations: state.contract.max_iterations,
        auto_rotate_context: state.contract.auto_rotate_context,
        context_rotate_percent: state.contract.context_rotate_percent,
        completion_promise: state.contract.completion_promise.clone(),
        status: Some(state.status),
        current_iteration: state.current_iteration,
    };
    let bytes = serde_json::to_vec_pretty(&payload).map_err(|_| {
        AppError::from_code(
            ErrorCode::InvalidGoalContract,
            host_id.map(str::to_owned),
            None,
        )
    })?;
    std::fs::write(&tmp, bytes).map_err(|_| {
        AppError::from_code(
            ErrorCode::InvalidGoalContract,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("无法写入 .agents/task/goal.json 临时文件")
    })?;
    std::fs::rename(&tmp, &target).map_err(|_| {
        let _ = std::fs::remove_file(&tmp);
        AppError::from_code(
            ErrorCode::InvalidGoalContract,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("无法原子落盘 .agents/task/goal.json")
    })?;
    Ok(target)
}

/// Merges Agent edits to `.agents/task/goal.json` against the authoritative `Acceptance Ratchet`.
///
/// Any attempt by an Agent to delete, rename, or unlock an already-locked AC (or replace
/// `goal.json` with malformed JSON) is intercepted, restored from `auth_state`, and flagged with
/// `ratchet_violated = true` (`GOAL_RATCHET_VIOLATION`). Symlink escapes fail closed.
pub fn merge_ratchet_from_workspace_goal_file(
    auth_state: &GoalStateSnapshot,
    worktree: &Path,
    redactor: &SecretRedactor,
    host_id: Option<&str>,
) -> Result<RatchetMergeOutcome, AppError> {
    let agents_dir = worktree.join(".agents");
    if let Ok(meta) = std::fs::symlink_metadata(&agents_dir)
        && (meta.file_type().is_symlink() || !meta.is_dir())
    {
        return Err(AppError::from_code(
            ErrorCode::InvalidGoalContract,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("检测到 .agents 符号链接逃逸，已拒绝读取 goal.json"));
    }
    let task_dir = agents_dir.join("task");
    if let Ok(meta) = std::fs::symlink_metadata(&task_dir)
        && (meta.file_type().is_symlink() || !meta.is_dir())
    {
        return Err(AppError::from_code(
            ErrorCode::InvalidGoalContract,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("检测到 .agents/task 符号链接逃逸，已拒绝读取 goal.json"));
    }

    let goal_path = task_dir.join("goal.json");
    let meta = match std::fs::symlink_metadata(&goal_path) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(RatchetMergeOutcome {
                merged_contract: auth_state.contract.clone(),
                newly_locked_count: 0,
                ratchet_violated: false,
                violation_detail: None,
            });
        }
        Err(_) => {
            return Ok(RatchetMergeOutcome {
                merged_contract: auth_state.contract.clone(),
                newly_locked_count: 0,
                ratchet_violated: false,
                violation_detail: None,
            });
        }
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(AppError::from_code(
            ErrorCode::InvalidGoalContract,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("检测到 .agents/task/goal.json 为符号链接，已拦截防逃逸"));
    }
    if meta.len() > 256 * 1024 {
        return Ok(RatchetMergeOutcome {
            merged_contract: auth_state.contract.clone(),
            newly_locked_count: 0,
            ratchet_violated: true,
            violation_detail: Some(
                "检测到 .agents/task/goal.json 超出体积上限，棘轮保护已恢复权威验收清单".to_owned(),
            ),
        });
    }

    let raw = match std::fs::read_to_string(&goal_path) {
        Ok(s) => s,
        Err(_) => {
            return Ok(RatchetMergeOutcome {
                merged_contract: auth_state.contract.clone(),
                newly_locked_count: 0,
                ratchet_violated: false,
                violation_detail: None,
            });
        }
    };

    let parsed_acs = match serde_json::from_str::<WorkspaceGoalFileFormat>(&raw) {
        Ok(WorkspaceGoalFileFormat::Flat(file)) => file.acceptance_criteria,
        Ok(WorkspaceGoalFileFormat::Nested { contract }) => contract.acceptance_criteria,
        Err(_) => {
            return Ok(RatchetMergeOutcome {
                merged_contract: auth_state.contract.clone(),
                newly_locked_count: 0,
                ratchet_violated: true,
                violation_detail: Some(
                    "检测到 .agents/task/goal.json 被破坏为非法 JSON，棘轮保护已恢复权威验收项"
                        .to_owned(),
                ),
            });
        }
    };

    let mut ws_by_id: HashMap<String, GoalAcceptanceCriterion> =
        HashMap::with_capacity(parsed_acs.len());
    for ac in parsed_acs {
        ws_by_id.insert(ac.id.trim().to_owned(), ac);
    }

    let mut merged = auth_state.contract.clone();
    let mut newly_locked_count = 0u32;
    let mut violated_ids: Vec<String> = Vec::new();

    for auth_ac in &mut merged.acceptance_criteria {
        if auth_ac.locked {
            match ws_by_id.get(&auth_ac.id) {
                Some(ws_ac)
                    if ws_ac.title.trim() == auth_ac.title
                        && ws_ac.passes
                        && ws_ac.locked =>
                {
                    let trimmed_ev = ws_ac.evidence.trim();
                    if !trimmed_ev.is_empty() {
                        auth_ac.evidence = redactor.redact_cow(trimmed_ev).into_owned();
                    }
                }
                _ => {
                    // Intercept deletion, title rewrite, or unlock of a locked AC!
                    violated_ids.push(auth_ac.id.clone());
                }
            }
        } else if let Some(ws_ac) = ws_by_id.get(&auth_ac.id) {
            // Preserve authoritative title so unlocked ACs cannot be weakened silently by Agent either.
            let trimmed_ev = ws_ac.evidence.trim();
            if !trimmed_ev.is_empty() {
                auth_ac.evidence = redactor.redact_cow(trimmed_ev).into_owned();
            }
            if ws_ac.passes {
                auth_ac.passes = true;
                auth_ac.locked = true;
                newly_locked_count = newly_locked_count.saturating_add(1);
            }
        }
    }

    redact_goal_contract(&mut merged, redactor);
    let ratchet_violated = !violated_ids.is_empty();
    let violation_detail = if ratchet_violated {
        Some(format!(
            "检测到已锁定 AC（{}）被尝试篡改，棘轮锁已拦截并恢复原验收项",
            violated_ids.join(", ")
        ))
    } else {
        None
    };

    Ok(RatchetMergeOutcome {
        merged_contract: merged,
        newly_locked_count,
        ratchet_violated,
        violation_detail,
    })
}

/// Tail-truncates UTF-8 text to at most `max_bytes` bytes on a valid UTF-8 char boundary.
pub fn tail_truncate_utf8(raw: &str, max_bytes: usize) -> String {
    if raw.len() <= max_bytes {
        return raw.to_owned();
    }
    if max_bytes == 0 {
        return String::new();
    }
    let mut start = raw.len().saturating_sub(max_bytes);
    while start < raw.len() && !raw.is_char_boundary(start) {
        start += 1;
    }
    raw[start..].to_owned()
}

async fn read_bounded_pipe<R: tokio::io::AsyncRead + Unpin>(
    mut reader: R,
    cap: usize,
) -> Vec<u8> {
    let mut out = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let slice = &chunk[..n];
                if out.len() + slice.len() <= cap {
                    out.extend_from_slice(slice);
                } else {
                    // Keep trailing `cap` bytes so tail errors remain visible without OOM.
                    let overflow = (out.len() + slice.len()).saturating_sub(cap);
                    if overflow >= out.len() {
                        out.clear();
                        let keep_from = slice.len().saturating_sub(cap);
                        out.extend_from_slice(&slice[keep_from..]);
                    } else {
                        out.drain(..overflow);
                        out.extend_from_slice(slice);
                    }
                }
            }
        }
    }
    out
}

/// Executes the Host-independent `Verify Gate` command inside `worktree` (`S-23` §一 #2).
///
/// Enforces:
/// 1. Constitutional `CommandSafetyGuard` defense-in-depth;
/// 2. `ProcessTreeGuard` (`killpg` on Unix / Win32 Job Object on Windows) so 0 grandchildren leak;
/// 3. Bounded timeout + bounded memory output capture + `8 KiB` UTF-8 tail truncation + `SecretRedactor`.
pub async fn run_host_verify_gate(
    verify_command: &str,
    worktree: &Path,
    safety_guard: &dyn CommandSafetyGuard,
    redactor: &SecretRedactor,
    timeout: Duration,
    host_id: Option<&str>,
) -> Result<VerifyGateOutcome, AppError> {
    let trimmed = verify_command.trim();
    if trimmed.is_empty() {
        return Ok(VerifyGateOutcome {
            exit_code: 0,
            output_excerpt: String::new(),
            timed_out: false,
        });
    }
    if matches!(safety_guard.evaluate(trimmed), SafetyVerdict::Block { .. }) {
        return Err(AppError::from_code(
            ErrorCode::InvalidGoalContract,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("验证命令命中系统安全护栏，禁止执行"));
    }

    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("cmd.exe");
        c.args(["/C", trimmed]);
        c
    } else {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", trimmed]);
        c
    };
    cmd.current_dir(worktree)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    configure_tokio_command_process_group(&mut cmd);

    let mut child = cmd.spawn().map_err(|_| {
        AppError::from_code(
            ErrorCode::TurnExecutionFailed,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("宿主机无法启动 Verify Gate 验证进程，请检查工作区与命令环境")
    })?;

    let guard = create_native_process_tree_guard(None).ok();
    if let (Some(g), Some(pid)) = (guard.as_deref(), child.id()) {
        let _ = g.attach(pid);
    }

    let stdout_task = child
        .stdout
        .take()
        .map(|s| tokio::spawn(read_bounded_pipe(s, GOAL_VERIFY_CAPTURE_CAP_BYTES)));
    let stderr_task = child
        .stderr
        .take()
        .map(|s| tokio::spawn(read_bounded_pipe(s, GOAL_VERIFY_CAPTURE_CAP_BYTES)));

    let (exit_code, timed_out) = match tokio::time::timeout(timeout, child.wait()).await {
        Ok(Ok(status)) => (status.code().unwrap_or(-1), false),
        Ok(Err(_)) => (-1, false),
        Err(_) => {
            if let Some(g) = guard.as_deref() {
                let _ = g.terminate_tree();
            }
            let _ = child.kill().await;
            let _ = child.wait().await;
            (124, true)
        }
    };
    // Ensure any lingering grandchildren spawned by verify_command are atomically reaped.
    if let Some(g) = guard.as_deref() {
        let _ = g.terminate_tree();
    }

    let stdout_bytes = match stdout_task {
        Some(handle) => handle.await.unwrap_or_default(),
        None => Vec::new(),
    };
    let stderr_bytes = match stderr_task {
        Some(handle) => handle.await.unwrap_or_default(),
        None => Vec::new(),
    };

    let mut combined = String::new();
    let out_str = String::from_utf8_lossy(&stdout_bytes);
    let err_str = String::from_utf8_lossy(&stderr_bytes);
    if !out_str.trim().is_empty() {
        combined.push_str(out_str.trim_end());
    }
    if !err_str.trim().is_empty() {
        if !combined.is_empty() {
            combined.push('\n');
        }
        combined.push_str(err_str.trim_end());
    }
    if timed_out {
        if !combined.is_empty() {
            combined.push('\n');
        }
        combined.push_str(&format!(
            "[Verify Gate 超时：已超过 {}s 并经 ProcessTreeGuard 原子清理进程树]",
            timeout.as_secs()
        ));
    }

    // Redact the full bounded capture BEFORE tail-truncating to 8 KiB so a secret straddling
    // the tail cutoff can never lose its recognizing prefix and leak raw trailing bytes (`CS-10`).
    let redacted_all = redactor.redact_cow(&combined);
    let redacted = tail_truncate_utf8(&redacted_all, GOAL_VERIFY_OUTPUT_MAX_BYTES);

    Ok(VerifyGateOutcome {
        exit_code,
        output_excerpt: redacted,
        timed_out,
    })
}

/// Builds the structured continuation prompt for the next autonomous Goal 2.0 iteration (`S-23` §一).
pub fn build_goal_continuation_prompt(
    state: &GoalStateSnapshot,
    ratchet_violated: bool,
    violation_detail: Option<&str>,
    rotated: bool,
) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "[Goal Mode 2.0 · 第 {}/{} 轮自主迭代]\n",
        state.current_iteration.saturating_add(1),
        state.contract.max_iterations
    ));
    out.push_str(&format!("目标：{}\n", state.contract.objective));

    if rotated {
        out.push_str(
            "提示：上下文已达安全轮转阈值并在安全点完成 /handoff 轮转，请结合 .agents/task/handoff.md 与 .agents/task/goal.json 无缝续跑。\n",
        );
    }

    if ratchet_violated {
        out.push_str(&format!(
            "安全告警（GOAL_RATCHET_VIOLATION）：{}\n严禁删除、修改或解锁任何 locked=true 的验收标准。\n",
            violation_detail.unwrap_or("检测到已锁定 AC 被尝试篡改，棘轮锁已恢复原验收项")
        ));
    }

    out.push_str("\n验收标准状态（.agents/task/goal.json）：\n");
    for ac in &state.contract.acceptance_criteria {
        let marker = if ac.locked {
            "[已锁定·禁删改]"
        } else if ac.passes {
            "[已通过]"
        } else {
            "[待完成]"
        };
        out.push_str(&format!("- {} {}: {}\n", marker, ac.id, ac.title));
    }

    if let Some(exit_code) = state.last_verify_exit_code {
        out.push_str(&format!("\n上一轮宿主机 Verify Gate 退出码：{exit_code}\n"));
    }
    if let Some(excerpt) = state
        .last_verify_output_excerpt
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        out.push_str("Verify Gate 输出摘要：\n");
        out.push_str(excerpt);
        out.push('\n');
    }

    out.push_str(&format!(
        "\n请继续修复未完成项并更新 .agents/task/goal.json；仅当宿主机 Verify Gate 退出码为 0 且全部 AC 通过时才放行完结（哨兵：{}）。",
        state.contract.completion_promise
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_adapters::{ConstitutionalSafetyGuard, encode_powershell_utf16le_base64};

    #[test]
    fn validates_contract_and_blocks_dangerous_verify_commands() {
        let guard = ConstitutionalSafetyGuard::new();
        let redactor = SecretRedactor::default();

        let encoded = encode_powershell_utf16le_base64("Stop-Computer -Force");
        let dangerous_json = serde_json::json!({
            "objective": "部署修复",
            "acceptanceCriteria": [{"id": "ac-1", "title": "测试通过"}],
            "verifyCommand": format!("pwsh -EncodedCommand {encoded}"),
            "maxIterations": 5,
            "autoRotateContext": true,
            "contextRotatePercent": 75,
            "completionPromise": "GOAL_CONTRACT_SATISFIED"
        })
        .to_string();
        let err = validate_and_sanitize_goal_contract(
            &dangerous_json,
            &guard,
            &redactor,
            Some("host-1"),
        )
        .expect_err("dangerous verify_command must be rejected");
        assert_eq!(err.code, ErrorCode::InvalidGoalContract);
        assert!(err.summary.contains("安全护栏"));
    }

    #[test]
    fn ratchet_blocks_deleting_or_renaming_locked_ac() {
        let prev = GoalContractDto {
            objective: "完成闭环".into(),
            acceptance_criteria: vec![
                GoalAcceptanceCriterion {
                    id: "ac-1".into(),
                    title: "单元测试全绿".into(),
                    passes: true,
                    evidence: "ok".into(),
                    locked: true,
                },
                GoalAcceptanceCriterion {
                    id: "ac-2".into(),
                    title: "集成测试全绿".into(),
                    passes: false,
                    evidence: String::new(),
                    locked: false,
                },
            ],
            verify_command: None,
            max_iterations: 10,
            auto_rotate_context: true,
            context_rotate_percent: 75,
            completion_promise: default_goal_completion_promise(),
        };

        let mut deleted = prev.clone();
        deleted.acceptance_criteria.remove(0);
        let err = enforce_ratchet_on_client_update(&prev, &mut deleted, Some("host-1"))
            .expect_err("deleting locked AC must fail");
        assert_eq!(err.code, ErrorCode::GoalRatchetViolation);

        let mut renamed = prev.clone();
        renamed.acceptance_criteria[0].title = "放宽标准".into();
        let err2 = enforce_ratchet_on_client_update(&prev, &mut renamed, Some("host-1"))
            .expect_err("renaming locked AC must fail");
        assert_eq!(err2.code, ErrorCode::GoalRatchetViolation);
    }

    #[test]
    fn tail_truncates_utf8_safely_on_multibyte_boundaries() {
        let text = "中文日志前缀·测试输出结束";
        let cut = tail_truncate_utf8(text, 10);
        assert!(cut.len() <= 10);
        assert!(text.ends_with(&cut));
    }

    #[tokio::test]
    async fn verify_gate_redacts_before_tail_truncation_preventing_boundary_leak() {
        let dir = std::env::temp_dir().join(format!("cc-goal-verify-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let guard = ConstitutionalSafetyGuard::new();
        let redactor = SecretRedactor::default();
        // Construct a synthetic secret straddling the 8 KiB tail cutoff via runtime concatenation
        // (zero intact literal secret prefixes in source).
        let unique_tail = "BoundarySecretTail9876543210XYZ";
        let cmd = format!(
            "python3 -c \"print('A'*100 + 'sk-' + 'ant-' + 'api03-{}' + 'B'*8170)\"",
            unique_tail
        );
        let outcome = run_host_verify_gate(
            &cmd,
            &dir,
            &guard,
            &redactor,
            Duration::from_secs(10),
            Some("host-test"),
        )
        .await
        .expect("verify gate succeeds");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(outcome.exit_code, 0);
        assert!(
            !outcome.output_excerpt.contains(unique_tail),
            "boundary-straddling secret tail leaked: {}",
            outcome.output_excerpt
        );
    }
}
