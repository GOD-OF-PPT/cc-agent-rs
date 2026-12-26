//! System 2 FoundationBridge, Isolated Read-Only Broad Scanner, 5-State Remote Baseline Alignment,
//! and Cold-Zone / 2-Tier Failure Backoff / Anti-Collision Scheduler (`S-40` / `FD-9 §9.2`).
//!
//! Hard invariants enforced here:
//! - `FoundationBridge` reads System 1 `learning_items` & `learning_episodes` read-only without mutating System 1;
//! - Broad scan executes in a detached temporary worktree and ALWAYS removes it (`git worktree remove --force`
//!   + `remove_dir_all`), leaving 0 filesystem or Git worktree residue even on errors;
//! - Remote baseline alignment runs non-destructive `git fetch` + 5-state classification (`Synced`,
//!   `FastForwarded`, `BranchedFromOrigin`, `LocalAhead`, `Diverged`), preserving dirty `main_dir`
//!   100% untouched and NEVER executing `git reset --hard`;
//! - Scheduler enforces cold-zone priority + System 1 friction weighting, `HEALTHY_NOOP` 24h cooldown,
//!   2-tier `gate_failed` backoff (1st retry with `failure_blacklist`, 2nd consecutive failure -> 12h–24h
//!   cooldown returning `ErrorCode::OptimizerNodeInCooldown` on unforced manual picks), `>= 3` patches
//!   `arch_consolidation` upgrade, `attempt_count >= 3` poison-pill skip, and sibling `ReviewReady` anti-collision.

use crate::cron_scheduler::parse_five_field_cron;
use crate::memory_kernel::neutralize_embedded_slash_commands;
use crate::optimizer_catalog::{build_feature_tree_for_project, match_file_to_l3_node};
use cc_crypto::SecretRedactor;
use cc_db::{
    FeatureNodeScheduleOutcomeUpdate, HostStore, ReplaceFeatureTreeOutcome,
    UpdateOptimizationConfigOutcome, UpsertOptimizationFindingOutcome,
};
use cc_protocol::{
    AppError, DomainEvent, ErrorCode, FoundationBridgeSummaryDto, LearningCategory,
    LearningEpisodeSignal, LearningScope, OPTIMIZER_ARCH_CONSOLIDATION_THRESHOLD,
    OPTIMIZER_MAX_FAILURE_COOLDOWN_HOURS, OPTIMIZER_MIN_FAILURE_COOLDOWN_HOURS,
    OPTIMIZER_POISON_PILL_ATTEMPTS, OptimizationFindingDto, OptimizationFindingSeverity,
    OptimizationFindingSource, OptimizationFindingStatus, OptimizationRunDisposition,
    ProjectFeatureNodeDto, ProjectOptimizationConfigDto, RemoteBaselineState,
    ScheduleSelectionDto,
};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;
use uuid::Uuid;

const MS_PER_HOUR: i64 = 3_600_000;
const MAX_FAILURE_BLACKLIST_ENTRIES: usize = 8;
const GIT_CMD_TIMEOUT_SECS: u64 = 30;

/// Raw finding discovered by an isolated read-only broad scanner before sanitization & dedup (`S-40`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawBroadScanFinding {
    pub file_path: String,
    pub severity: OptimizationFindingSeverity,
    pub title: String,
    pub evidence: String,
    pub fingerprint: Option<String>,
}

/// Injectable read-only broad-scan seam for deterministic vertical TDD & future LLM/static scanners (`CS-08`).
pub trait BroadScanObserver: Send + Sync {
    fn scan_worktree<'a>(
        &'a self,
        worktree_path: &'a Path,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<RawBroadScanFinding>, AppError>> + Send + 'a>>;
}

/// Built-in zero-dependency read-only static hotspot scanner (never writes to disk).
#[derive(Debug, Default)]
pub struct DefaultReadonlyStaticScanner;

impl BroadScanObserver for DefaultReadonlyStaticScanner {
    fn scan_worktree<'a>(
        &'a self,
        worktree_path: &'a Path,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<RawBroadScanFinding>, AppError>> + Send + 'a>> {
        let root = worktree_path.to_path_buf();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || scan_static_hotspots_blocking(&root))
                .await
                .map_err(|e| {
                    AppError::from_code(ErrorCode::InternalError, None, None)
                        .with_summary(format!("broad scan task join failed: {e}"))
                })?
        })
    }
}

fn scan_static_hotspots_blocking(root: &Path) -> Result<Vec<RawBroadScanFinding>, AppError> {
    let mut findings = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || matches!(name.as_str(), "target" | "node_modules" | "dist") {
                continue;
            }
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_dir() {
                stack.push(path);
                continue;
            }
            if !ft.is_file() {
                continue;
            }
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            if !matches!(ext, "rs" | "ts" | "tsx" | "py" | "go") {
                continue;
            }
            let Ok(rel) = path.strip_prefix(root) else {
                continue;
            };
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            let Ok(content) = std::fs::read_to_string(&path) else {
                continue;
            };
            for (idx, line) in content.lines().enumerate() {
                let trimmed = line.trim();
                if trimmed.contains("FIXME") || trimmed.contains("TODO(fix)") {
                    findings.push(RawBroadScanFinding {
                        file_path: rel_str.clone(),
                        severity: OptimizationFindingSeverity::Medium,
                        title: format!("待修标记位于 {rel_str}:{}", idx + 1),
                        evidence: trimmed.chars().take(240).collect(),
                        fingerprint: None,
                    });
                    if findings.len() >= 25 {
                        return Ok(findings);
                    }
                }
            }
        }
    }
    Ok(findings)
}

/// Validates and normalizes a repository-relative path (rejecting traversal, NUL, absolute & `.git`).
pub fn validate_repo_relative_path(raw: &str, host_id: Option<&str>) -> Result<String, AppError> {
    let trimmed = raw.trim().replace('\\', "/");
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("问题项文件路径不可为空或包含非法空字节"));
    }
    let path = Path::new(&trimmed);
    if path.is_absolute() {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("问题项文件路径必须为仓库相对路径"));
    }
    let mut clean_parts: Vec<String> = Vec::new();
    for comp in path.components() {
        match comp {
            Component::Normal(os) => {
                let seg = os.to_string_lossy();
                if seg.eq_ignore_ascii_case(".git") {
                    return Err(AppError::from_code(
                        ErrorCode::InvalidProjectConfig,
                        host_id.map(str::to_owned),
                        None,
                    )
                    .with_summary("禁止指向 .git 内部元数据目录"));
                }
                clean_parts.push(seg.into_owned());
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(AppError::from_code(
                    ErrorCode::InvalidProjectConfig,
                    host_id.map(str::to_owned),
                    None,
                )
                .with_summary("检测到非法路径穿越（..），已拦截写入问题池"));
            }
        }
    }
    if clean_parts.is_empty() {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("问题项文件路径不可为空"));
    }
    Ok(clean_parts.join("/"))
}

/// Sanitizes any text entering System 2 findings/events using `SecretRedactor` + embedded slash neutralization.
pub fn sanitize_optimizer_text(raw: &str, redactor: &SecretRedactor) -> String {
    neutralize_embedded_slash_commands(&redactor.redact(raw))
}

/// Scrubs all System 2 `DomainEvent` variants in place (`CS-10`).
pub fn redact_optimization_event(event: &mut DomainEvent, redactor: &SecretRedactor) {
    match event {
        DomainEvent::OptimizationFeatureTreeUpdated { project_id, .. } => {
            *project_id = sanitize_optimizer_text(project_id, redactor);
        }
        DomainEvent::OptimizationConfigUpdated { config } => {
            config.project_id = sanitize_optimizer_text(&config.project_id, redactor);
            config.cron_expr = sanitize_optimizer_text(&config.cron_expr, redactor);
            for ro in &mut config.role_overrides {
                ro.triple.model_id = sanitize_optimizer_text(&ro.triple.model_id, redactor);
            }
            for fb in &mut config.fallback_triples {
                fb.model_id = sanitize_optimizer_text(&fb.model_id, redactor);
            }
        }
        DomainEvent::OptimizationFindingUpserted { finding, .. } => {
            finding.finding_id = sanitize_optimizer_text(&finding.finding_id, redactor);
            finding.project_id = sanitize_optimizer_text(&finding.project_id, redactor);
            finding.node_key = sanitize_optimizer_text(&finding.node_key, redactor);
            finding.file_path = sanitize_optimizer_text(&finding.file_path, redactor);
            finding.fingerprint = sanitize_optimizer_text(&finding.fingerprint, redactor);
            finding.title = sanitize_optimizer_text(&finding.title, redactor);
            finding.evidence = sanitize_optimizer_text(&finding.evidence, redactor);
            if let Some(run_id) = &mut finding.claimed_by_run_id {
                *run_id = sanitize_optimizer_text(run_id, redactor);
            }
        }
        DomainEvent::OptimizationRunUpdated { run } => {
            redact_optimization_run_dto(run, redactor);
        }
        _ => {}
    }
}

/// Scrubs every string field on an `OptimizationRunDto` in place (`CS-10`).
pub fn redact_optimization_run_dto(
    run: &mut cc_protocol::OptimizationRunDto,
    redactor: &SecretRedactor,
) {
    run.run_id = sanitize_optimizer_text(&run.run_id, redactor);
    run.project_id = sanitize_optimizer_text(&run.project_id, redactor);
    run.node_key = sanitize_optimizer_text(&run.node_key, redactor);
    if let Some(v) = &mut run.parent_l2_key {
        *v = sanitize_optimizer_text(v, redactor);
    }
    if let Some(v) = &mut run.parent_l1_key {
        *v = sanitize_optimizer_text(v, redactor);
    }
    if let Some(v) = &mut run.base_commit_sha {
        *v = sanitize_optimizer_text(v, redactor);
    }
    if let Some(v) = &mut run.worktree_branch {
        *v = sanitize_optimizer_text(v, redactor);
    }
    for id in &mut run.claimed_finding_ids {
        *id = sanitize_optimizer_text(id, redactor);
    }
    for p in &mut run.touched_paths {
        *p = sanitize_optimizer_text(p, redactor);
    }
    for rc in &mut run.role_receipts {
        rc.triple.model_id = sanitize_optimizer_text(&rc.triple.model_id, redactor);
        if let Some(v) = &mut rc.blake3_before {
            *v = sanitize_optimizer_text(v, redactor);
        }
        if let Some(v) = &mut rc.blake3_after {
            *v = sanitize_optimizer_text(v, redactor);
        }
        rc.summary = sanitize_optimizer_text(&rc.summary, redactor);
    }
    if let Some(ge) = &mut run.gate_evaluation {
        for chk in &mut ge.checks {
            chk.gate_name = sanitize_optimizer_text(&chk.gate_name, redactor);
            chk.detail = sanitize_optimizer_text(&chk.detail, redactor);
        }
        if let Some(v) = &mut ge.root_cause_excerpt {
            *v = sanitize_optimizer_text(v, redactor);
        }
    }
    if let Some(v) = &mut run.merge_commit_sha {
        *v = sanitize_optimizer_text(v, redactor);
    }
    if let Some(v) = &mut run.pending_approval_id {
        *v = sanitize_optimizer_text(v, redactor);
    }
    if let Some(v) = &mut run.root_cause_excerpt {
        *v = sanitize_optimizer_text(v, redactor);
    }
}

/// Validates a project's `ProjectOptimizationConfigDto` before persistence (`S-40 §三`).
pub fn validate_optimization_config(
    cfg: &ProjectOptimizationConfigDto,
    host_id: Option<&str>,
) -> Result<(), AppError> {
    if cfg.project_id.trim().is_empty() {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("自优化配置缺少有效的 project_id"));
    }
    parse_five_field_cron(&cfg.cron_expr, host_id)?;
    if cfg.healthy_cooldown_hours == 0 || cfg.healthy_cooldown_hours > 168 {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("健康冷静期时长须在 1–168 小时范围内"));
    }
    if cfg.failure_cooldown_hours < OPTIMIZER_MIN_FAILURE_COOLDOWN_HOURS
        || cfg.failure_cooldown_hours > OPTIMIZER_MAX_FAILURE_COOLDOWN_HOURS
    {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("连续失败退避冷却时长须在 12–24 小时范围内"));
    }
    if cfg.max_rework_rounds > 4 {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("最大返工轮次须 <= 4"));
    }
    if cfg.fallback_triples.len() > 5 {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("自优化备选轮转链最多配置 5 个模型槽位"));
    }
    for ro in &cfg.role_overrides {
        if ro.triple.model_id.trim().is_empty() {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                host_id.map(str::to_owned),
                None,
            )
            .with_summary("角色模型覆盖的 model_id 不可为空"));
        }
    }
    for fb in &cfg.fallback_triples {
        if fb.model_id.trim().is_empty() {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                host_id.map(str::to_owned),
                None,
            )
            .with_summary("备选轮转槽的 model_id 不可为空"));
        }
    }
    Ok(())
}

/// Computes a deterministic `BLAKE3` fingerprint for deduplicating findings (`FD-9 §9.2`).
pub fn compute_finding_fingerprint(file_path: &str, title: &str) -> String {
    let normalized = format!(
        "{}::{}",
        file_path.trim().to_ascii_lowercase(),
        title
            .trim()
            .to_ascii_lowercase()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    );
    let hash = blake3::hash(normalized.as_bytes());
    hash.to_hex()[..24].to_owned()
}

/// Read-only `FoundationBridge` connecting System 1 personal memory & friction signals to System 2 (`UC-19`).
pub async fn build_foundation_bridge_summary<S: HostStore>(
    store: &S,
    redactor: &SecretRedactor,
    host_id: &str,
    project_id: &str,
) -> Result<(FoundationBridgeSummaryDto, Vec<(String, u32)>), AppError> {
    let items = store
        .list_learning_items(None, Some(project_id))
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    let episodes = store
        .list_learning_episodes(None, 200)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;

    let mut global_persona_count = 0u32;
    let mut expression_defect_count = 0u32;
    let mut guardrail_count = 0u32;
    let mut project_rule_count = 0u32;
    let mut top_guardrail_hints = Vec::new();

    for it in &items {
        match (it.scope, it.category) {
            (LearningScope::Global, LearningCategory::PersonaStyle) => {
                global_persona_count = global_persona_count.saturating_add(1);
            }
            (LearningScope::Global, LearningCategory::ExpressionDefect) => {
                expression_defect_count = expression_defect_count.saturating_add(1);
            }
            (LearningScope::Global, LearningCategory::DefectGuardrail) => {
                guardrail_count = guardrail_count.saturating_add(1);
                if top_guardrail_hints.len() < 5 {
                    top_guardrail_hints.push(sanitize_optimizer_text(&it.title, redactor));
                }
            }
            (LearningScope::Project, LearningCategory::ProjectRule | LearningCategory::ProjectSkill)
                if it.project_id.as_deref() == Some(project_id) =>
            {
                project_rule_count = project_rule_count.saturating_add(1);
            }
            _ => {}
        }
    }

    let mut project_friction_weight = 0u32;
    let mut friction_signals: Vec<(String, u32)> = Vec::new();
    for ep in &episodes {
        if ep.project_id.as_deref() == Some(project_id)
            && ep.signal != LearningEpisodeSignal::GoldenOneShot
        {
            let w = u32::from(ep.weight);
            project_friction_weight = project_friction_weight.saturating_add(w);
            friction_signals.push((sanitize_optimizer_text(&ep.sanitized_text, redactor), w));
        }
    }

    Ok((
        FoundationBridgeSummaryDto {
            global_persona_count,
            expression_defect_count,
            guardrail_count,
            project_rule_count,
            project_friction_weight,
            top_guardrail_hints,
        },
        friction_signals,
    ))
}

/// Initializes a project's hard-capped 3-level Feature Tree (`InitOptimizationFeatureTree`, `S-40 §三`).
#[allow(clippy::too_many_arguments)]
pub async fn execute_init_optimization_feature_tree<S: HostStore>(
    store: &S,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    project_id: &str,
    ts_ms: i64,
) -> Result<ReplaceFeatureTreeOutcome, AppError> {
    let projects = store
        .list_projects()
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    let Some(project) = projects.into_iter().find(|p| p.project_id == project_id) else {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            Some(host_id.to_owned()),
            None,
        )
        .with_summary(format!("未找到项目 {project_id}")));
    };
    let project_id_owned = project_id.to_owned();
    let repo_path_owned = PathBuf::from(&project.repo_path);
    let nodes = tokio::task::spawn_blocking(move || {
        build_feature_tree_for_project(&project_id_owned, &repo_path_owned, ts_ms)
    })
    .await
    .map_err(|e| {
        AppError::from_code(ErrorCode::InternalError, Some(host_id.to_owned()), None)
            .with_summary(format!("初始化三级功能树后台任务中断：{e}"))
    })?;
    store
        .replace_project_feature_tree_idempotent(cmd_id, client_pubkey, project_id, nodes, ts_ms)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))
}

/// Validates and persists a project's System 2 optimization config (`UpdateOptimizationConfig`, `S-40 §三`).
#[allow(clippy::too_many_arguments)]
pub async fn execute_update_optimization_config<S: HostStore>(
    store: &S,
    redactor: &SecretRedactor,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    mut cfg: ProjectOptimizationConfigDto,
    ts_ms: i64,
) -> Result<UpdateOptimizationConfigOutcome, AppError> {
    cfg.cron_expr = sanitize_optimizer_text(cfg.cron_expr.trim(), redactor);
    for ro in &mut cfg.role_overrides {
        ro.triple.model_id = sanitize_optimizer_text(ro.triple.model_id.trim(), redactor);
    }
    for fb in &mut cfg.fallback_triples {
        fb.model_id = sanitize_optimizer_text(fb.model_id.trim(), redactor);
    }
    validate_optimization_config(&cfg, Some(host_id))?;
    store
        .update_project_optimization_config_idempotent(cmd_id, client_pubkey, cfg, ts_ms)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))
}

/// Submits user `/feedback` into a project's System 2 `Findings Backlog` with redaction,
/// slash neutralization, path safety validation, and Jaccard `>= 0.62` dedup (`S-40 §三`).
#[allow(clippy::too_many_arguments)]
pub async fn execute_submit_optimization_feedback<S: HostStore>(
    store: &S,
    redactor: &SecretRedactor,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    project_id: &str,
    node_key: Option<&str>,
    file_path: Option<&str>,
    severity: Option<OptimizationFindingSeverity>,
    body: &str,
    ts_ms: i64,
) -> Result<UpsertOptimizationFindingOutcome, AppError> {
    let clean_body = sanitize_optimizer_text(body.trim(), redactor);
    if clean_body.is_empty() {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            Some(host_id.to_owned()),
            None,
        )
        .with_summary("反馈内容不可为空"));
    }

    let safe_path = match file_path.map(str::trim).filter(|s| !s.is_empty()) {
        Some(p) => {
            let normalized = validate_repo_relative_path(p, Some(host_id))?;
            let redacted = redactor.redact(&normalized);
            validate_repo_relative_path(&redacted, Some(host_id))?
        }
        None => "general".to_owned(),
    };

    let nodes = store
        .list_project_feature_nodes(project_id)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    let sanitized_node_key = node_key.and_then(|raw| {
        let stripped: String = raw
            .trim()
            .chars()
            .filter(|c| !c.is_control() && *c != '\0')
            .collect();
        let clean = sanitize_optimizer_text(&stripped, redactor);
        if clean.trim().is_empty() {
            None
        } else {
            Some(clean)
        }
    });
    let resolved_node_key = sanitized_node_key
        .or_else(|| match_file_to_l3_node(&nodes, &safe_path))
        .unwrap_or_else(|| "l3-unscoped".to_owned());

    let title: String = clean_body.chars().take(72).collect();
    let fingerprint = compute_finding_fingerprint(&safe_path, &title);
    let finding = OptimizationFindingDto {
        finding_id: format!("find-{}", Uuid::now_v7()),
        project_id: project_id.to_owned(),
        node_key: resolved_node_key,
        file_path: safe_path,
        fingerprint,
        severity: severity.unwrap_or(OptimizationFindingSeverity::High),
        source: OptimizationFindingSource::UserFeedback,
        title,
        evidence: clean_body,
        status: OptimizationFindingStatus::Open,
        claimed_by_run_id: None,
        attempt_count: 0,
        created_at_ms: ts_ms,
        updated_at_ms: ts_ms,
    };

    store
        .upsert_optimization_finding_idempotent(cmd_id, client_pubkey, finding, ts_ms)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))
}

/// Summary returned by an isolated read-only broad scan (`S-40`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BroadScanSummary {
    pub scanned_count: usize,
    pub inserted_count: usize,
    pub deduplicated_count: usize,
    pub temp_worktree_path: PathBuf,
}

/// Validates a Git branch name against flag injection, traversal, and control bytes (`CS-10`).
pub fn validate_git_branch_name(branch: &str, host_id: Option<&str>) -> Result<String, AppError> {
    let trimmed = branch.trim();
    if trimmed.is_empty()
        || trimmed.len() > 128
        || trimmed.starts_with('-')
        || trimmed.contains("..")
        || trimmed.contains('\0')
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("非法默认分支名称，已拦截防 Git 选项注入"));
    }
    Ok(trimmed.to_owned())
}

async fn run_git_cmd(repo_path: &Path, args: &[&str]) -> Result<std::process::Output, AppError> {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(repo_path)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .kill_on_drop(true);

    tokio::time::timeout(Duration::from_secs(GIT_CMD_TIMEOUT_SECS), cmd.output())
        .await
        .map_err(|_| {
            AppError::from_code(ErrorCode::GitWorktreeCreateFailed, None, None)
                .with_summary(format!("执行 git {} 超时（>{GIT_CMD_TIMEOUT_SECS}s）", args.join(" ")))
        })?
        .map_err(|e| {
            AppError::from_code(ErrorCode::GitWorktreeCreateFailed, None, None)
                .with_summary(format!("执行 git {} 失败：{e}", args.join(" ")))
        })
}

/// Best-effort RAII guard ensuring temporary scan worktree directory is removed even on Future cancel.
struct TempWorktreeDropGuard {
    path: PathBuf,
    armed: bool,
}

impl TempWorktreeDropGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TempWorktreeDropGuard {
    fn drop(&mut self) {
        if self.armed && self.path.exists() {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

/// Runs an isolated read-only broad scan in a detached temporary Git worktree, persists redacted
/// and Jaccard-deduplicated findings into `project_optimization_findings`, and ALWAYS discards
/// the temporary worktree with **0 filesystem or Git worktree residue** (`FD-9 §9.2`).
#[allow(clippy::too_many_arguments)]
pub async fn run_isolated_readonly_broad_scan<S: HostStore>(
    store: &S,
    observer: &dyn BroadScanObserver,
    redactor: &SecretRedactor,
    host_id: &str,
    project_id: &str,
    repo_path: &Path,
    ts_ms: i64,
) -> Result<BroadScanSummary, AppError> {
    let tmp_wt = std::env::temp_dir().join(format!("cc-opt-scan-{}", Uuid::now_v7().simple()));
    let tmp_wt_str = tmp_wt.to_string_lossy().to_string();
    let mut guard = TempWorktreeDropGuard::new(tmp_wt.clone());

    let add_out =
        run_git_cmd(repo_path, &["worktree", "add", "--detach", &tmp_wt_str, "HEAD"]).await?;
    if !add_out.status.success() {
        let stderr_redacted = redactor.redact(String::from_utf8_lossy(&add_out.stderr).trim());
        let _ = tokio::fs::remove_dir_all(&tmp_wt).await;
        guard.disarm();
        return Err(AppError::from_code(
            ErrorCode::GitWorktreeCreateFailed,
            Some(host_id.to_owned()),
            None,
        )
        .with_summary(format!("创建广度扫描临时只读 Worktree 失败：{stderr_redacted}")));
    }

    // Execute scan & guarantee unconditional cleanup of the detached worktree on both Ok and Err!
    let scan_res = observer.scan_worktree(&tmp_wt).await;
    let _ = run_git_cmd(repo_path, &["worktree", "remove", "--force", &tmp_wt_str]).await;
    let _ = run_git_cmd(repo_path, &["worktree", "prune"]).await;
    if tokio::fs::try_exists(&tmp_wt).await.unwrap_or(false) {
        let _ = tokio::fs::remove_dir_all(&tmp_wt).await;
    }
    guard.disarm();

    let raw_findings = scan_res?;
    let nodes = store
        .list_project_feature_nodes(project_id)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;

    let mut inserted_count = 0usize;
    let mut deduplicated_count = 0usize;

    for raw in &raw_findings {
        let Ok(validated_path) = validate_repo_relative_path(&raw.file_path, Some(host_id)) else {
            continue;
        };
        let redacted_path = redactor.redact(&validated_path);
        let Ok(safe_path) = validate_repo_relative_path(&redacted_path, Some(host_id)) else {
            continue;
        };
        let clean_title = sanitize_optimizer_text(raw.title.trim(), redactor);
        let clean_evidence = sanitize_optimizer_text(raw.evidence.trim(), redactor);
        if clean_title.is_empty() {
            continue;
        }
        let fingerprint = raw
            .fingerprint
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|fp| sanitize_optimizer_text(fp, redactor))
            .unwrap_or_else(|| compute_finding_fingerprint(&safe_path, &clean_title));
        let node_key = match_file_to_l3_node(&nodes, &safe_path)
            .unwrap_or_else(|| "l3-unscoped".to_owned());

        let finding = OptimizationFindingDto {
            finding_id: format!("find-{}", Uuid::now_v7()),
            project_id: project_id.to_owned(),
            node_key,
            file_path: safe_path,
            fingerprint,
            severity: raw.severity,
            source: OptimizationFindingSource::BroadScan,
            title: clean_title,
            evidence: clean_evidence,
            status: OptimizationFindingStatus::Open,
            claimed_by_run_id: None,
            attempt_count: 0,
            created_at_ms: ts_ms,
            updated_at_ms: ts_ms,
        };

        let outcome = store
            .upsert_optimization_finding_idempotent(
                Uuid::now_v7(),
                "system-optimizer-scanner",
                finding,
                ts_ms,
            )
            .await
            .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
        if let UpsertOptimizationFindingOutcome::Applied { deduplicated, .. } = outcome {
            if deduplicated {
                deduplicated_count += 1;
            } else {
                inserted_count += 1;
            }
        }
    }

    Ok(BroadScanSummary {
        scanned_count: raw_findings.len(),
        inserted_count,
        deduplicated_count,
        temp_worktree_path: tmp_wt,
    })
}

/// Result of non-destructive 5-state remote Git baseline alignment (`FD-9 §9.3` / `S-40`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteBaselineAlignment {
    pub state: RemoteBaselineState,
    pub base_commit_sha: Option<String>,
    pub main_dir_dirty: bool,
    pub ahead_count: u32,
    pub behind_count: u32,
}

async fn rev_parse_sha(repo_path: &Path, rev: &str) -> Option<String> {
    let out = run_git_cmd(repo_path, &["rev-parse", "--verify", rev]).await.ok()?;
    if !out.status.success() {
        return None;
    }
    let sha = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if sha.is_empty() { None } else { Some(sha) }
}

/// Aligns a repository's remote baseline non-destructively into one of 5 explicit states:
/// `Synced | FastForwarded | BranchedFromOrigin | LocalAhead | Diverged` (`FD-9 §9.3` / `S-40`).
///
/// Hard invariant: NEVER runs `git reset --hard` or `git clean`; if `main_dir` has dirty edits
/// while behind `origin/<default_branch>`, returns `BranchedFromOrigin` with `origin/<default_branch>`'s
/// SHA leaving the user's dirty working tree 100% untouched.
pub async fn align_remote_baseline_non_destructive(
    repo_path: &Path,
    default_branch: &str,
) -> Result<RemoteBaselineAlignment, AppError> {
    let branch = validate_git_branch_name(default_branch, None)?;
    let status_out = run_git_cmd(repo_path, &["status", "--porcelain"]).await?;
    let main_dir_dirty = !String::from_utf8_lossy(&status_out.stdout).trim().is_empty();
    let head_sha = rev_parse_sha(repo_path, "HEAD").await;

    let remote_out = run_git_cmd(repo_path, &["remote", "get-url", "origin"]).await?;
    if !remote_out.status.success() {
        return Ok(RemoteBaselineAlignment {
            state: RemoteBaselineState::Synced,
            base_commit_sha: head_sha,
            main_dir_dirty,
            ahead_count: 0,
            behind_count: 0,
        });
    }

    let _ = run_git_cmd(repo_path, &["fetch", "--quiet", "--", "origin", &branch]).await;
    let origin_ref = format!("origin/{branch}");
    let Some(origin_sha) = rev_parse_sha(repo_path, &origin_ref).await else {
        return Ok(RemoteBaselineAlignment {
            state: RemoteBaselineState::LocalAhead,
            base_commit_sha: head_sha,
            main_dir_dirty,
            ahead_count: 0,
            behind_count: 0,
        });
    };

    let range = format!("HEAD...{origin_ref}");
    let lr_out = run_git_cmd(repo_path, &["rev-list", "--left-right", "--count", &range]).await?;
    if !lr_out.status.success() {
        return Err(
            AppError::from_code(ErrorCode::GitWorktreeCreateFailed, None, None).with_summary(
                "无法计算本地 HEAD 与远端基准分支的提交偏差（git rev-list 失败）",
            ),
        );
    }
    let lr_str = String::from_utf8_lossy(&lr_out.stdout);
    let mut parts = lr_str.split_whitespace();
    let ahead: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let behind: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);

    let current_branch = run_git_cmd(repo_path, &["symbolic-ref", "--short", "HEAD"])
        .await
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned());

    match (ahead, behind) {
        (0, 0) => Ok(RemoteBaselineAlignment {
            state: RemoteBaselineState::Synced,
            base_commit_sha: head_sha,
            main_dir_dirty,
            ahead_count: 0,
            behind_count: 0,
        }),
        (0, b) if b > 0 => {
            if !main_dir_dirty && current_branch.as_deref() == Some(branch.as_str()) {
                let ff = run_git_cmd(repo_path, &["merge", "--ff-only", &origin_ref]).await?;
                if ff.status.success() {
                    let new_head = rev_parse_sha(repo_path, "HEAD").await;
                    return Ok(RemoteBaselineAlignment {
                        state: RemoteBaselineState::FastForwarded,
                        base_commit_sha: new_head.or(Some(origin_sha)),
                        main_dir_dirty: false,
                        ahead_count: 0,
                        behind_count: b,
                    });
                }
            }
            // Dirty working tree or non-default branch checked out: NEVER mutate main_dir; branch off origin SHA!
            Ok(RemoteBaselineAlignment {
                state: RemoteBaselineState::BranchedFromOrigin,
                base_commit_sha: Some(origin_sha),
                main_dir_dirty,
                ahead_count: 0,
                behind_count: b,
            })
        }
        (a, 0) if a > 0 => Ok(RemoteBaselineAlignment {
            state: RemoteBaselineState::LocalAhead,
            base_commit_sha: head_sha,
            main_dir_dirty,
            ahead_count: a,
            behind_count: 0,
        }),
        (a, b) => Ok(RemoteBaselineAlignment {
            state: RemoteBaselineState::Diverged,
            base_commit_sha: head_sha,
            main_dir_dirty,
            ahead_count: a,
            behind_count: b,
        }),
    }
}

/// Returns `true` when `node` is inside either its 24h healthy cooldown or 12h–24h failure cooldown.
pub fn is_node_in_cooldown(node: &ProjectFeatureNodeDto, now_ms: i64) -> bool {
    node.healthy_cooldown_until_ms.is_some_and(|t| t > now_ms)
        || node.failure_cooldown_until_ms.is_some_and(|t| t > now_ms)
}

/// Computes the next node state after a `HEALTHY_NOOP` run (writes `24 h` healthy cooldown, `FD-9 §9.2`).
pub fn build_healthy_noop_node_update(
    node: &ProjectFeatureNodeDto,
    cfg: &ProjectOptimizationConfigDto,
    now_ms: i64,
) -> FeatureNodeScheduleOutcomeUpdate {
    let cooldown_hours = i64::from(cfg.healthy_cooldown_hours.max(1));
    FeatureNodeScheduleOutcomeUpdate {
        project_id: node.project_id.clone(),
        node_key: node.node_key.clone(),
        increment_coverage_runs: true,
        consecutive_local_patches: node.consecutive_local_patches,
        consecutive_gate_failures: 0,
        failure_blacklist: Vec::new(),
        healthy_cooldown_until_ms: Some(now_ms.saturating_add(cooldown_hours * MS_PER_HOUR)),
        failure_cooldown_until_ms: None,
        last_run_at_ms: now_ms,
        updated_at_ms: now_ms,
    }
}

/// Computes the next node state after a `gate_failed` run implementing two-tier failure backoff (`FD-9 §9.2`):
/// - Tier 1 (1st failure without config conflict): appends `failure_reason` to `failure_blacklist` and allows
///   1 retry (`failure_cooldown_until_ms = None`);
/// - Tier 2 (`>= 2` consecutive failures OR `config_conflict == true`): writes `12 h ~ 24 h`
///   `failure_cooldown_until_ms` so unattended scheduling skips it without burning tokens.
pub fn build_gate_failure_node_update(
    node: &ProjectFeatureNodeDto,
    cfg: &ProjectOptimizationConfigDto,
    failure_reason: &str,
    config_conflict: bool,
    redactor: &SecretRedactor,
    now_ms: i64,
) -> FeatureNodeScheduleOutcomeUpdate {
    let next_failures = node.consecutive_gate_failures.saturating_add(1);
    let mut blacklist = node.failure_blacklist.clone();
    let clean_reason = sanitize_optimizer_text(failure_reason.trim(), redactor);
    if !clean_reason.is_empty() && !blacklist.iter().any(|b| b == &clean_reason) {
        blacklist.push(clean_reason);
        if blacklist.len() > MAX_FAILURE_BLACKLIST_ENTRIES {
            let drain_n = blacklist.len() - MAX_FAILURE_BLACKLIST_ENTRIES;
            blacklist.drain(0..drain_n);
        }
    }
    let clamped_hours = i64::from(
        cfg.failure_cooldown_hours
            .clamp(OPTIMIZER_MIN_FAILURE_COOLDOWN_HOURS, OPTIMIZER_MAX_FAILURE_COOLDOWN_HOURS),
    );
    let failure_cooldown_until_ms = if next_failures >= 2 || config_conflict {
        Some(now_ms.saturating_add(clamped_hours * MS_PER_HOUR))
    } else {
        None
    };

    FeatureNodeScheduleOutcomeUpdate {
        project_id: node.project_id.clone(),
        node_key: node.node_key.clone(),
        increment_coverage_runs: true,
        consecutive_local_patches: node.consecutive_local_patches,
        consecutive_gate_failures: next_failures,
        failure_blacklist: blacklist,
        healthy_cooldown_until_ms: node.healthy_cooldown_until_ms,
        failure_cooldown_until_ms,
        last_run_at_ms: now_ms,
        updated_at_ms: now_ms,
    }
}

/// Computes the next node state after a patch lands (`AutoMerged` or `Merged`, `FD-9 §9.2`).
/// Resets consecutive failure counters & cooldowns; increments `consecutive_local_patches`
/// (or resets to `0` after an `arch_consolidation` run completes).
pub fn build_patch_landed_node_update(
    node: &ProjectFeatureNodeDto,
    was_arch_consolidation: bool,
    now_ms: i64,
) -> FeatureNodeScheduleOutcomeUpdate {
    let next_patches = if was_arch_consolidation {
        0
    } else {
        node.consecutive_local_patches.saturating_add(1)
    };
    FeatureNodeScheduleOutcomeUpdate {
        project_id: node.project_id.clone(),
        node_key: node.node_key.clone(),
        increment_coverage_runs: true,
        consecutive_local_patches: next_patches,
        consecutive_gate_failures: 0,
        failure_blacklist: Vec::new(),
        healthy_cooldown_until_ms: None,
        failure_cooldown_until_ms: None,
        last_run_at_ms: now_ms,
        updated_at_ms: now_ms,
    }
}

fn contains_whole_segment(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let nlen = needle.len();
    let mut start = 0usize;
    while let Some(pos) = haystack[start..].find(needle) {
        let abs = start + pos;
        let before_ok = abs == 0 || {
            let b = bytes[abs - 1];
            !(b.is_ascii_alphanumeric() || b == b'_')
        };
        let after = abs + nlen;
        let after_ok = after >= bytes.len() || {
            let b = bytes[after];
            !(b.is_ascii_alphanumeric() || b == b'_')
        };
        if before_ok && after_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}

fn compute_node_friction_weight(
    node: &ProjectFeatureNodeDto,
    friction_signals: &[(String, u32)],
) -> u32 {
    let mut sum = 0u32;
    let node_key_lower = node.node_key.to_ascii_lowercase();
    let title_lower = node.title.to_ascii_lowercase();
    for (text, w) in friction_signals {
        let lower = text.to_ascii_lowercase();
        let path_hit = node.allowed_paths.iter().any(|p| {
            let is_dir = p.ends_with('/');
            let trimmed = p.trim_end_matches('/').to_ascii_lowercase();
            let base = trimmed.rsplit('/').next().unwrap_or(&trimmed);
            if !trimmed.is_empty() && lower.contains(&trimmed) {
                return true;
            }
            if base.len() < 4 {
                return false;
            }
            if is_dir {
                lower.contains(&format!("{base}/")) || contains_whole_segment(&lower, base)
            } else {
                lower.contains(base)
            }
        });
        let name_hit = lower.contains(&node_key_lower)
            || (!title_lower.is_empty() && lower.contains(&title_lower));
        if path_hit || name_hit {
            sum = sum.saturating_add(*w);
        }
    }
    sum
}

/// Selects the next L3 feature slice to optimize using Cold-Zone priority, System 1 `FoundationBridge`
/// friction weighting, open non-poison-pill Findings Backlog weight, two-tier failure cooldowns,
/// `>= 3` patches `arch_consolidation` escalation, and sibling `ReviewReady` anti-collision (`FD-9 §9.2`).
///
/// - When `target_node_key` is `Some(k)` and that node is in cooldown with `force == false`,
///   returns `Err(AppError::from_code(ErrorCode::OptimizerNodeInCooldown, ...))`.
/// - When automatic (`target_node_key == None`) and all L3 nodes are in cooldown, returns `Ok(None)`.
#[allow(clippy::too_many_arguments)]
pub async fn select_next_optimization_node<S: HostStore>(
    store: &S,
    redactor: &SecretRedactor,
    host_id: &str,
    project_id: &str,
    target_node_key: Option<&str>,
    force: bool,
    baseline_override: Option<RemoteBaselineAlignment>,
    now_ms: i64,
) -> Result<Option<ScheduleSelectionDto>, AppError> {
    let cfg = store
        .get_project_optimization_config(project_id)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    if !cfg.enabled && target_node_key.is_none() && !force {
        return Ok(None);
    }

    let nodes = store
        .list_project_feature_nodes(project_id)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    let l3_nodes: Vec<&ProjectFeatureNodeDto> = nodes.iter().filter(|n| n.level == 3).collect();
    if l3_nodes.is_empty() {
        return Ok(None);
    }

    let parent_by_key: HashMap<&str, Option<&str>> = nodes
        .iter()
        .map(|n| (n.node_key.as_str(), n.parent_key.as_deref()))
        .collect();
    let l1_of_l3 = |l3: &ProjectFeatureNodeDto| -> Option<String> {
        let l2 = l3.parent_key.as_deref()?;
        parent_by_key.get(l2).copied().flatten().map(str::to_owned)
    };

    let (foundation_bridge, friction_signals) =
        build_foundation_bridge_summary(store, redactor, host_id, project_id).await?;
    let open_findings = store
        .list_optimization_findings(project_id, Some(OptimizationFindingStatus::Open), None)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    let runs = store
        .list_optimization_runs(project_id, 64)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;

    // Collect L1 & L2 scopes with active `review_ready` proposals for anti-collision rotation (`FD-9 §9.2`).
    let mut busy_l2: HashSet<String> = HashSet::new();
    let mut busy_l1: HashSet<String> = HashSet::new();
    for run in &runs {
        if run.disposition == OptimizationRunDisposition::ReviewReady {
            if let Some(ref l2) = run.parent_l2_key {
                busy_l2.insert(l2.clone());
            }
            if let Some(ref l1) = run.parent_l1_key {
                busy_l1.insert(l1.clone());
            }
            // Fallback lookup via node tree if run didn't populate parent keys
            if let Some(Some(l2)) = parent_by_key.get(run.node_key.as_str()) {
                busy_l2.insert((*l2).to_owned());
                if let Some(Some(l1)) = parent_by_key.get(*l2) {
                    busy_l1.insert((*l1).to_owned());
                }
            }
        }
    }

    let baseline = match baseline_override {
        Some(b) => b,
        None => {
            let projects = store
                .list_projects()
                .await
                .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
            if let Some(proj) = projects.into_iter().find(|p| p.project_id == project_id) {
                let path = PathBuf::from(&proj.repo_path);
                if path.join(".git").exists() {
                    align_remote_baseline_non_destructive(&path, &proj.default_branch).await?
                } else {
                    RemoteBaselineAlignment {
                        state: RemoteBaselineState::Synced,
                        base_commit_sha: None,
                        main_dir_dirty: false,
                        ahead_count: 0,
                        behind_count: 0,
                    }
                }
            } else {
                RemoteBaselineAlignment {
                    state: RemoteBaselineState::Synced,
                    base_commit_sha: None,
                    main_dir_dirty: false,
                    ahead_count: 0,
                    behind_count: 0,
                }
            }
        }
    };

    let findings_for_node = |nk: &str| -> Vec<&OptimizationFindingDto> {
        open_findings
            .iter()
            .filter(|f| f.node_key == nk && f.attempt_count < OPTIMIZER_POISON_PILL_ATTEMPTS)
            .collect()
    };

    // Manual explicit slice selection (`target_node_key = Some(...)`)
    if let Some(target_key) = target_node_key {
        let Some(node) = l3_nodes.iter().copied().find(|n| n.node_key == target_key) else {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(host_id.to_owned()),
                None,
            )
            .with_summary(format!("未找到指定的 L3 功能切片：{target_key}")));
        };
        if is_node_in_cooldown(node, now_ms) && !force {
            return Err(AppError::from_code(
                ErrorCode::OptimizerNodeInCooldown,
                Some(host_id.to_owned()),
                None,
            ));
        }
        let matching = findings_for_node(&node.node_key);
        let arch = node.consecutive_local_patches >= OPTIMIZER_ARCH_CONSOLIDATION_THRESHOLD;
        return Ok(Some(ScheduleSelectionDto {
            project_id: project_id.to_owned(),
            node_key: node.node_key.clone(),
            surface_kind: node.surface_kind,
            baseline_state: baseline.state,
            base_commit_sha: baseline.base_commit_sha,
            arch_consolidation: arch,
            score: 100.0,
            rationale: if force && is_node_in_cooldown(node, now_ms) {
                format!("用户强制触发冷却中切片 {}", node.node_key)
            } else {
                format!("用户指定巡检切片 {}", node.node_key)
            },
            claimed_finding_ids: matching.iter().map(|f| f.finding_id.clone()).collect(),
            failure_blacklist: if node.consecutive_gate_failures == 1 {
                node.failure_blacklist.clone()
            } else {
                Vec::new()
            },
            foundation_bridge,
        }));
    }

    // Automatic Cold-Zone + System 1 Friction + Open Findings + Anti-Collision scoring
    let mut scored: Vec<(&ProjectFeatureNodeDto, f64, Vec<String>, String)> = Vec::new();
    for &node in &l3_nodes {
        if is_node_in_cooldown(node, now_ms) {
            continue;
        }
        let cold_score = if node.coverage_runs == 0 {
            100.0
        } else {
            40.0 / f64::from(node.coverage_runs.saturating_add(1))
        };
        let node_findings = findings_for_node(&node.node_key);
        let findings_score: f64 = node_findings
            .iter()
            .map(|f| match f.severity {
                OptimizationFindingSeverity::High => 18.0,
                OptimizationFindingSeverity::Medium => 10.0,
                OptimizationFindingSeverity::Low => 5.0,
            })
            .sum();
        let friction_w = compute_node_friction_weight(node, &friction_signals);
        let friction_score = f64::from(friction_w) * 3.0;

        let same_l2_busy = node
            .parent_key
            .as_deref()
            .is_some_and(|l2| busy_l2.contains(l2));
        let same_l1_busy = l1_of_l3(node).as_deref().is_some_and(|l1| busy_l1.contains(l1));
        let collision_penalty = if same_l2_busy {
            85.0
        } else if same_l1_busy {
            50.0
        } else {
            0.0
        };

        let total = cold_score + findings_score + friction_score - collision_penalty;
        let rationale = format!(
            "冷区分 {:.1} + 问题池 {:.1}（{}项） + System1 摩擦 {:.1} - 同域防碰撞 {:.1}",
            cold_score,
            findings_score,
            node_findings.len(),
            friction_score,
            collision_penalty
        );
        let ids: Vec<String> = node_findings.iter().map(|f| f.finding_id.clone()).collect();
        scored.push((node, total, ids, rationale));
    }

    if scored.is_empty() {
        return Ok(None);
    }

    scored.sort_by(|a, b| {
        b.1.total_cmp(&a.1)
            .then_with(|| a.0.coverage_runs.cmp(&b.0.coverage_runs))
            .then_with(|| a.0.last_run_at_ms.cmp(&b.0.last_run_at_ms))
            .then_with(|| a.0.node_key.cmp(&b.0.node_key))
    });

    let Some((best, score, claimed_finding_ids, rationale)) = scored.into_iter().next() else {
        return Ok(None);
    };
    let arch_consolidation =
        best.consecutive_local_patches >= OPTIMIZER_ARCH_CONSOLIDATION_THRESHOLD;

    Ok(Some(ScheduleSelectionDto {
        project_id: project_id.to_owned(),
        node_key: best.node_key.clone(),
        surface_kind: best.surface_kind,
        baseline_state: baseline.state,
        base_commit_sha: baseline.base_commit_sha,
        arch_consolidation,
        score,
        rationale,
        claimed_finding_ids,
        failure_blacklist: if best.consecutive_gate_failures == 1 {
            best.failure_blacklist.clone()
        } else {
            Vec::new()
        },
        foundation_bridge,
    }))
}
