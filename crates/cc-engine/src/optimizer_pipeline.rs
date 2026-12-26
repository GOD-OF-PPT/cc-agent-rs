//! System 2 Single-Worktree 6-Role Self-Optimization Pipeline, Dual-Track Merge,
//! and 3-Tier Offline Diff Snapshot Engine (`S-41` / `FD-9 §9.3`).
//!
//! Architecture & invariants:
//! - One isolated Git worktree (`cc/opt-<short_id>`) per run shared across 6 fresh-context roles:
//!   `① Scanner -> ② Architect -> ③ Implementer <-> ④ Reviewer <-> ⑤ Tester -> ⑥ Evolver`.
//! - Per-role `ExecutorTriple` overrides + 3-tier quota rotation (never mutates persisted config).
//! - Read-only roles (`Scanner`, `Architect`, `Reviewer`) are wrapped with pre/post full-worktree
//!   `BLAKE3` checks; any unauthorized edit immediately aborts with `OPTIMIZER_READONLY_ROLE_MUTATED`
//!   and cleans up the sandbox worktree + branch with 0 residue.
//! - `0`-byte role outputs are rejected and never misclassified as `HEALTHY_NOOP` or `PASS`.
//! - Incremental hunk re-review (`incremental_hunks_only = true`) prevents moving goalposts when
//!   `Reviewer` already passed and rework was caused only by `Tester` or Gate 4; `Tester` `REWORK`
//!   skips redundant Gate 4 and routes straight back to `Implementer` (`max_rework_rounds <= 2`).
//! - Anti-deadlock 4-Gate Verifier + `⑥ Evolver` feedback into System 1 `learning_episodes`.
//! - Dual-track disposal (`AutoMerged` vs `ReviewReady` with automatic dirty-overlap downgrade),
//!   race-safe `ApproveOptimizationMerge` / `DiscardOptimizationRun`, and 3-tier diff lookup
//!   (`LiveWorktree` -> `OfflineSnapshot <= 256 KiB` -> `MergeCommitBackfill`).

use crate::memory_kernel::ingest_learning_episode;
use crate::optimizer_catalog::match_file_to_l3_node;
use crate::optimizer_gates::{
    ChangedFileDiffStat, FourGateInput, GateCommandRunner, HeartbeatTimeoutVerdict,
    compute_worktree_blake3_snapshot, evaluate_four_gates, evaluate_run_timeout,
    evaluate_stage_timeout, extract_tagged_json_lenient, redact_and_cap_diff_snapshot,
    validate_architect_whitelist, validate_non_empty_role_output,
};
use crate::optimizer_scheduler::{
    align_remote_baseline_non_destructive, build_foundation_bridge_summary,
    build_gate_failure_node_update, build_healthy_noop_node_update,
    build_patch_landed_node_update, compute_finding_fingerprint, redact_optimization_run_dto,
    sanitize_optimizer_text, select_next_optimization_node, validate_git_branch_name,
    validate_repo_relative_path,
};
use cc_adapters::CommandSafetyGuard;
use cc_crypto::SecretRedactor;
use cc_db::{CommitOptimizationRunOutcome, HostStore, StoredOptimizationRunRecord};
use cc_protocol::{
    AppError, EffortLevel, ErrorCode, EventEnvelope, ExecutorTriple, FeatureMicroSpecCardDto,
    FoundationBridgeSummaryDto, FourGateEvaluationDto, HarnessKind, LearningEpisodeSignal,
    OPTIMIZER_MAX_PRODUCTION_FILES, OptimizationConsoleSnapshotDto, OptimizationDiffResultDto,
    OptimizationDiffTier, OptimizationFindingDto, OptimizationFindingSeverity,
    OptimizationFindingSource, OptimizationFindingStatus, OptimizationRole,
    OptimizationRoleReceiptDto, OptimizationRoleStatus, OptimizationRunDisposition,
    OptimizationRunDto, OptimizationSurfaceKind, ProjectFeatureNodeDto,
    ProjectOptimizationConfigDto, QuotaHealth, RemoteBaselineState, StartOptimizationRunInput,
};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tokio::process::Command;
use uuid::Uuid;

const PIPELINE_GIT_TIMEOUT_SECS: u64 = 45;
const ROLE_QUOTA_CEILING_PCT: f32 = 95.0;

/// Per-host in-memory single-flight coordinator for System 2 optimization runs & disposal races (`S-41`).
/// Uses synchronous `std::sync::Mutex` + RAII `Drop` guards so Future cancellation can never deadlock,
/// plus `Weak`-referenced per-run async mutexes so completed disposals reclaim map entries automatically.
#[derive(Debug, Default)]
pub struct OptimizerPipelineRuntimeState {
    in_flight_projects: Mutex<HashSet<String>>,
    disposal_locks: Mutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>>,
}

impl OptimizerPipelineRuntimeState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` if a 6-role optimization run is currently active for `project_id`.
    pub fn is_project_in_flight(&self, project_id: &str) -> bool {
        self.in_flight_projects
            .lock()
            .map(|g| g.contains(project_id))
            .unwrap_or(false)
    }

    fn try_acquire_project(
        self: &Arc<Self>,
        project_id: &str,
        host_id: &str,
    ) -> Result<ProjectSingleFlightGuard, AppError> {
        let mut guard = self.in_flight_projects.lock().map_err(|_| {
            AppError::from_code(ErrorCode::InternalError, Some(host_id.to_owned()), None)
                .with_summary("自优化单飞锁异常")
        })?;
        if !guard.insert(project_id.to_owned()) {
            return Err(AppError::from_code(
                ErrorCode::WorkspaceMainDirBusy,
                Some(host_id.to_owned()),
                None,
            )
            .with_summary("该项目当前已有活跃的自优化 6 角色流水线在运行，已防重入互斥拦截"));
        }
        Ok(ProjectSingleFlightGuard {
            state: Arc::clone(self),
            project_id: project_id.to_owned(),
        })
    }

    fn disposal_mutex_for_run(
        &self,
        run_id: &str,
        host_id: &str,
    ) -> Result<Arc<tokio::sync::Mutex<()>>, AppError> {
        let mut map = self.disposal_locks.lock().map_err(|_| {
            AppError::from_code(ErrorCode::InternalError, Some(host_id.to_owned()), None)
                .with_summary("自优化处置互斥锁异常")
        })?;
        // Reclaim all idle run locks automatically so long-running daemons never grow unbounded.
        map.retain(|_, w| w.strong_count() > 0);
        if let Some(existing) = map.get(run_id).and_then(Weak::upgrade) {
            return Ok(existing);
        }
        let fresh = Arc::new(tokio::sync::Mutex::new(()));
        map.insert(run_id.to_owned(), Arc::downgrade(&fresh));
        Ok(fresh)
    }
}

struct ProjectSingleFlightGuard {
    state: Arc<OptimizerPipelineRuntimeState>,
    project_id: String,
}

impl Drop for ProjectSingleFlightGuard {
    fn drop(&mut self) {
        if let Ok(mut g) = self.state.in_flight_projects.lock() {
            g.remove(&self.project_id);
        }
    }
}

/// Best-effort RAII guard ensuring an unretained sandbox worktree directory is removed even on Future cancel.
struct SandboxWorktreeDropGuard {
    path: PathBuf,
    armed: bool,
}

impl SandboxWorktreeDropGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for SandboxWorktreeDropGuard {
    fn drop(&mut self) {
        if self.armed && self.path.exists() {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

/// Candidate `ExecutorTriple` slot selected for a single role via 3-tier quota rotation (`FD-9 §9.3`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleTripleCandidate {
    pub triple: ExecutorTriple,
    pub tier_used: u8,
}

/// Context passed into an isolated fresh-session role invocation (`S-41`).
#[derive(Debug, Clone)]
pub struct RoleInvocationContext {
    pub run_id: String,
    pub project_id: String,
    pub role: OptimizationRole,
    pub triple: ExecutorTriple,
    pub tier_used: u8,
    pub worktree_path: PathBuf,
    pub node: ProjectFeatureNodeDto,
    pub micro_spec: Option<FeatureMicroSpecCardDto>,
    pub arch_consolidation: bool,
    pub rework_round: u8,
    pub incremental_hunks_only: bool,
    pub incremental_diff: Option<String>,
    pub claimed_findings: Vec<OptimizationFindingDto>,
    pub failure_blacklist: Vec<String>,
    pub foundation_bridge: FoundationBridgeSummaryDto,
    pub architect_whitelist: Vec<String>,
    pub rework_feedback: Option<String>,
}

/// Raw output emitted by a role runner invocation (`S-41`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleExecutionOutput {
    pub raw_output: String,
    pub last_activity_ms: i64,
    /// Optional completion timestamp (`None` uses `last_activity_ms`, `Some` lets callers/tests
    /// report elapsed silence for `evaluate_stage_timeout` & `evaluate_run_timeout`).
    pub completed_at_ms: Option<i64>,
}

/// Injectable fresh-context 6-role runner seam (`CS-08`).
pub trait OptimizerRoleRunner: Send + Sync {
    fn execute_role<'a>(
        &'a self,
        ctx: &'a RoleInvocationContext,
    ) -> Pin<Box<dyn Future<Output = Result<RoleExecutionOutput, AppError>> + Send + 'a>>;
}

/// Default conservative role runner returning a structured `healthy_noop` scan report when no
/// live AI CLI driver is attached (zero silent stub mutations, zero main_dir side effects).
#[derive(Debug, Default)]
pub struct DefaultConservativeRoleRunner;

impl OptimizerRoleRunner for DefaultConservativeRoleRunner {
    fn execute_role<'a>(
        &'a self,
        ctx: &'a RoleInvocationContext,
    ) -> Pin<Box<dyn Future<Output = Result<RoleExecutionOutput, AppError>> + Send + 'a>> {
        let role = ctx.role;
        let node_key = ctx.node.node_key.clone();
        Box::pin(async move {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            let raw_output = match role {
                OptimizationRole::Scanner => format!(
                    "<SCAN_REPORT_JSON>{{\"healthy_noop\":true,\"summary\":\"切片 {node_key} 静态巡检健康无待修项\",\"focus_files\":[]}}</SCAN_REPORT_JSON>"
                ),
                OptimizationRole::Architect => {
                    "<ARCH_PLAN_JSON>{\"whitelist_files\":[],\"invariants\":[],\"summary\":\"noop\"}</ARCH_PLAN_JSON>".to_owned()
                }
                OptimizationRole::Implementer => "NO_CHANGES".to_owned(),
                OptimizationRole::Reviewer => {
                    "<REVIEW_VERDICT_JSON>{\"verdict\":\"PASS\",\"summary\":\"ok\"}</REVIEW_VERDICT_JSON>".to_owned()
                }
                OptimizationRole::Tester => {
                    "<TESTER_VERDICT_JSON>{\"verdict\":\"PASS\",\"summary\":\"ok\"}</TESTER_VERDICT_JSON>".to_owned()
                }
                OptimizationRole::Evolver => {
                    "<EVOLVER_FEEDBACK_JSON>{\"lesson\":\"\",\"summary\":\"ok\"}</EVOLVER_FEEDBACK_JSON>".to_owned()
                }
            };
            Ok(RoleExecutionOutput {
                raw_output,
                last_activity_ms: now,
                completed_at_ms: Some(now),
            })
        })
    }
}

#[derive(Debug, Deserialize)]
struct ScanReportPayload {
    #[serde(default)]
    healthy_noop: bool,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    #[allow(dead_code)]
    focus_files: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct ArchPlanPayload {
    #[serde(default)]
    whitelist_files: Vec<String>,
    #[serde(default)]
    #[allow(dead_code)]
    invariants: Vec<String>,
    #[serde(default)]
    summary: String,
}

#[derive(Debug, Deserialize)]
struct RoleVerdictPayload {
    verdict: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    feedback: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DeferredFindingPayload {
    file_path: String,
    #[serde(default)]
    severity: Option<OptimizationFindingSeverity>,
    title: String,
    #[serde(default)]
    evidence: String,
}

#[derive(Debug, Deserialize)]
struct EvolverFeedbackPayload {
    #[serde(default)]
    lesson: String,
    #[serde(default)]
    summary: String,
}

/// Outcome returned by `execute_start_optimization_run`, `execute_approve_optimization_merge`,
/// and `execute_discard_optimization_run` (`S-41`).
#[derive(Debug, Clone)]
pub enum OptimizationPipelineOutcome {
    Applied {
        run: Box<OptimizationRunDto>,
        envelope: Box<EventEnvelope>,
    },
    Duplicate {
        result_seq: u64,
    },
    NoEligibleNode,
    AlreadySettled {
        current_disposition: OptimizationRunDisposition,
    },
}

async fn run_git_pipeline(repo_path: &Path, args: &[&str]) -> Result<std::process::Output, AppError> {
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

    tokio::time::timeout(Duration::from_secs(PIPELINE_GIT_TIMEOUT_SECS), cmd.output())
        .await
        .map_err(|_| {
            AppError::from_code(ErrorCode::GitWorktreeCreateFailed, None, None).with_summary(
                format!(
                    "执行 git {} 超时（>{PIPELINE_GIT_TIMEOUT_SECS}s）",
                    args.join(" ")
                ),
            )
        })?
        .map_err(|e| {
            AppError::from_code(ErrorCode::GitWorktreeCreateFailed, None, None)
                .with_summary(format!("执行 git {} 失败：{e}", args.join(" ")))
        })
}

async fn cleanup_sandbox_worktree(
    repo_path: &Path,
    worktree_path: &Path,
    branch_name: Option<&str>,
) {
    let wt_str = worktree_path.to_string_lossy().to_string();
    let _ = run_git_pipeline(repo_path, &["worktree", "remove", "--force", "--", &wt_str]).await;
    let _ = run_git_pipeline(repo_path, &["worktree", "prune"]).await;
    if let Some(branch) = branch_name
        && validate_git_branch_name(branch, None).is_ok()
    {
        let _ = run_git_pipeline(repo_path, &["branch", "-D", "--", branch]).await;
    }
    if tokio::fs::try_exists(worktree_path).await.unwrap_or(false) {
        let _ = tokio::fs::remove_dir_all(worktree_path).await;
    }
}

/// Resolves ordered 3-tier `ExecutorTriple` candidates for a role without ever mutating config (`FD-9 §9.3`).
pub async fn select_role_triple_candidates<S: HostStore>(
    store: &S,
    config: &ProjectOptimizationConfigDto,
    role: OptimizationRole,
    fallback_default: &ExecutorTriple,
) -> Vec<RoleTripleCandidate> {
    let snapshots = store.list_quota_snapshots().await.unwrap_or_default();
    let is_available = |harness: HarnessKind| -> bool {
        let matching: Vec<_> = snapshots.iter().filter(|s| s.harness == harness).collect();
        if matching.is_empty() {
            return true;
        }
        matching
            .iter()
            .any(|s| s.health != QuotaHealth::Exhausted && s.usage_pct < ROLE_QUOTA_CEILING_PCT)
    };

    let mut out = Vec::new();
    let mut seen: HashSet<(HarnessKind, String, EffortLevel)> = HashSet::new();

    // Tier 1: Per-role explicit override (else project/host default)
    let primary = config
        .role_overrides
        .iter()
        .find(|ro| ro.role == role)
        .map(|ro| ro.triple.clone())
        .unwrap_or_else(|| fallback_default.clone());
    if is_available(primary.harness) {
        seen.insert((primary.harness, primary.model_id.clone(), primary.effort));
        out.push(RoleTripleCandidate {
            triple: primary.clone(),
            tier_used: 1,
        });
    }

    // Tier 2: Project fallback rotation chain (up to 5)
    for fb in config.fallback_triples.iter().take(5) {
        let key = (fb.harness, fb.model_id.clone(), fb.effort);
        if seen.contains(&key) {
            continue;
        }
        if is_available(fb.harness) {
            seen.insert(key);
            out.push(RoleTripleCandidate {
                triple: fb.clone(),
                tier_used: 2,
            });
        }
    }

    // Tier 3: Host spare subscription pool sorted by lowest usage_pct
    if config.allow_host_spare_pool {
        let mut spares: Vec<_> = snapshots
            .iter()
            .filter(|s| s.health != QuotaHealth::Exhausted && s.usage_pct < ROLE_QUOTA_CEILING_PCT)
            .collect();
        spares.sort_by(|a, b| a.usage_pct.total_cmp(&b.usage_pct));
        for sp in spares {
            let model_id = match sp.harness {
                HarnessKind::Claude => "claude-sonnet-4-6",
                HarnessKind::Codex => "gpt-5.3-codex",
                HarnessKind::Agy => "gemini-2.5-pro",
                HarnessKind::Droid => "claude-opus-4-6",
            }
            .to_owned();
            let key = (sp.harness, model_id.clone(), EffortLevel::Medium);
            if seen.insert(key) {
                out.push(RoleTripleCandidate {
                    triple: ExecutorTriple {
                        harness: sp.harness,
                        model_id,
                        effort: EffortLevel::Medium,
                    },
                    tier_used: 3,
                });
            }
        }
    }

    // Always include primary as last resort if all quota snapshots reported exhausted so caller gets clean error/rotation
    if out.is_empty() {
        out.push(RoleTripleCandidate {
            triple: primary,
            tier_used: 1,
        });
    }
    out
}

/// Computes incremental diff lines added/changed compared to a prior unified diff snapshot
/// so re-review after `Reviewer PASS` only inspects delta hunks (`FD-9 §9.3`).
pub fn compute_incremental_diff_hunks(prior_diff: &str, current_diff: &str) -> String {
    let prior_lines: HashSet<&str> = prior_diff.lines().collect();
    let mut delta = Vec::new();
    let mut current_file_header: Option<&str> = None;
    let mut emitted_header = false;

    for line in current_diff.lines() {
        if line.starts_with("diff --git ") {
            current_file_header = Some(line);
            emitted_header = false;
            continue;
        }
        if line.starts_with("--- ") || line.starts_with("+++ ") || line.starts_with("@@ ") {
            if !prior_lines.contains(line) {
                if !emitted_header && let Some(hdr) = current_file_header {
                    delta.push(hdr);
                    emitted_header = true;
                }
                delta.push(line);
            }
            continue;
        }
        if (line.starts_with('+') || line.starts_with('-')) && !prior_lines.contains(line) {
            if !emitted_header && let Some(hdr) = current_file_header {
                delta.push(hdr);
                emitted_header = true;
            }
            delta.push(line);
        }
    }
    if delta.is_empty() {
        current_diff.to_owned()
    } else {
        delta.join("\n")
    }
}

async fn collect_worktree_diff_and_stats(
    worktree_path: &Path,
) -> Result<(Vec<ChangedFileDiffStat>, String), AppError> {
    // Stage intent-to-add for untracked files inside the isolated worktree so `git diff HEAD` sees them.
    let _ = run_git_pipeline(worktree_path, &["add", "-N", "--", "."]).await;

    let numstat_out = run_git_pipeline(worktree_path, &["diff", "--numstat", "HEAD"]).await?;
    let mut stats = Vec::new();
    for line in String::from_utf8_lossy(&numstat_out.stdout).lines() {
        let mut parts = line.split('\t');
        let Some(add_s) = parts.next() else { continue };
        let Some(del_s) = parts.next() else { continue };
        let Some(path_s) = parts.next() else { continue };
        let rel = path_s.trim().replace('\\', "/");
        if rel.is_empty() {
            continue;
        }
        stats.push(ChangedFileDiffStat {
            rel_path: rel,
            additions: add_s.parse::<u32>().unwrap_or(0),
            deletions: del_s.parse::<u32>().unwrap_or(0),
        });
    }

    let diff_out = run_git_pipeline(worktree_path, &["diff", "HEAD"]).await?;
    let unified = String::from_utf8_lossy(&diff_out.stdout).into_owned();
    Ok((stats, unified))
}

async fn ingest_deferred_findings<S: HostStore>(
    store: &S,
    redactor: &SecretRedactor,
    host_id: &str,
    project_id: &str,
    nodes: &[ProjectFeatureNodeDto],
    raw_output: &str,
    ts_ms: i64,
) -> Result<(), AppError> {
    let Ok(Some(items)) = extract_tagged_json_lenient::<Vec<DeferredFindingPayload>>(
        raw_output,
        "DEFERRED_FINDINGS_JSON",
        Some(host_id),
    ) else {
        return Ok(());
    };
    for raw in items {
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
        let fingerprint = compute_finding_fingerprint(&safe_path, &clean_title);
        let node_key = match_file_to_l3_node(nodes, &safe_path)
            .unwrap_or_else(|| "l3-unscoped".to_owned());
        let finding = OptimizationFindingDto {
            finding_id: format!("find-{}", Uuid::now_v7()),
            project_id: project_id.to_owned(),
            node_key,
            file_path: safe_path,
            fingerprint,
            severity: raw.severity.unwrap_or(OptimizationFindingSeverity::Medium),
            source: OptimizationFindingSource::DeferredOrthogonal,
            title: clean_title,
            evidence: clean_evidence,
            status: OptimizationFindingStatus::Open,
            claimed_by_run_id: None,
            attempt_count: 0,
            created_at_ms: ts_ms,
            updated_at_ms: ts_ms,
        };
        store
            .upsert_optimization_finding_idempotent(
                Uuid::now_v7(),
                "system-optimizer-deferred",
                finding,
                ts_ms,
            )
            .await
            .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    }
    Ok(())
}

/// Converts a persisted `StoredOptimizationRunRecord` into a wire `OptimizationRunDto` with redaction.
pub fn stored_run_to_dto(
    rec: &StoredOptimizationRunRecord,
    redactor: &SecretRedactor,
) -> OptimizationRunDto {
    let role_receipts: Vec<OptimizationRoleReceiptDto> =
        serde_json::from_str(&rec.role_receipts_json).unwrap_or_default();
    let gate_evaluation: Option<FourGateEvaluationDto> = rec
        .gate_eval_json
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok());
    let error_code = match rec.disposition {
        OptimizationRunDisposition::ReadonlyMutated => Some(ErrorCode::OptimizerReadonlyRoleMutated),
        OptimizationRunDisposition::GateFailed => Some(ErrorCode::OptimizerGateFailed),
        _ => None,
    };
    let mut dto = OptimizationRunDto {
        run_id: rec.run_id.clone(),
        project_id: rec.project_id.clone(),
        node_key: rec.node_key.clone(),
        parent_l2_key: rec.parent_l2_key.clone(),
        parent_l1_key: rec.parent_l1_key.clone(),
        surface_kind: rec.surface_kind,
        arch_consolidation: rec.arch_consolidation,
        baseline_state: rec.baseline_state,
        base_commit_sha: rec.base_commit_sha.clone(),
        worktree_branch: rec.worktree_branch.clone(),
        disposition: rec.disposition,
        current_role: rec.current_role,
        rework_round: rec.rework_round,
        claimed_finding_ids: rec.claimed_finding_ids.clone(),
        touched_paths: rec.touched_paths.clone(),
        role_receipts,
        gate_evaluation,
        has_diff_snapshot: rec.diff_snapshot.as_ref().is_some_and(|s| !s.is_empty()),
        merge_commit_sha: rec.merge_commit_sha.clone(),
        pending_approval_id: rec.pending_approval_id.clone(),
        root_cause_excerpt: rec.root_cause_excerpt.clone(),
        error_code,
        last_heartbeat_ms: rec.last_heartbeat_ms,
        started_at_ms: rec.started_at_ms,
        completed_at_ms: rec.completed_at_ms,
    };
    redact_optimization_run_dto(&mut dto, redactor);
    dto
}

fn build_sanitized_stored_record(
    dto: &OptimizationRunDto,
    worktree_path: Option<String>,
    diff_snapshot: Option<String>,
) -> StoredOptimizationRunRecord {
    let role_receipts_json =
        serde_json::to_string(&dto.role_receipts).unwrap_or_else(|_| "[]".to_owned());
    let gate_eval_json = dto
        .gate_evaluation
        .as_ref()
        .and_then(|g| serde_json::to_string(g).ok());
    StoredOptimizationRunRecord {
        run_id: dto.run_id.clone(),
        project_id: dto.project_id.clone(),
        node_key: dto.node_key.clone(),
        parent_l2_key: dto.parent_l2_key.clone(),
        parent_l1_key: dto.parent_l1_key.clone(),
        surface_kind: dto.surface_kind,
        arch_consolidation: dto.arch_consolidation,
        baseline_state: dto.baseline_state,
        base_commit_sha: dto.base_commit_sha.clone(),
        worktree_branch: dto.worktree_branch.clone(),
        worktree_path,
        disposition: dto.disposition,
        current_role: dto.current_role,
        rework_round: dto.rework_round,
        claimed_finding_ids: dto.claimed_finding_ids.clone(),
        touched_paths: dto.touched_paths.clone(),
        role_receipts_json,
        gate_eval_json,
        diff_snapshot,
        merge_commit_sha: dto.merge_commit_sha.clone(),
        pending_approval_id: dto.pending_approval_id.clone(),
        root_cause_excerpt: dto.root_cause_excerpt.clone(),
        last_heartbeat_ms: dto.last_heartbeat_ms,
        started_at_ms: dto.started_at_ms,
        completed_at_ms: dto.completed_at_ms,
    }
}

#[allow(clippy::too_many_arguments)]
async fn invoke_role_with_rotation<S: HostStore>(
    store: &S,
    config: &ProjectOptimizationConfigDto,
    default_triple: &ExecutorTriple,
    role_runner: &dyn OptimizerRoleRunner,
    base_ctx: &RoleInvocationContext,
    run_started_ms: i64,
    stage_started_ms: i64,
    host_id: &str,
) -> Result<(RoleExecutionOutput, ExecutorTriple, u8, u32), AppError> {
    let candidates = select_role_triple_candidates(store, config, base_ctx.role, default_triple).await;
    let mut last_err: Option<AppError> = None;
    for cand in candidates {
        let mut ctx = base_ctx.clone();
        ctx.triple = cand.triple.clone();
        ctx.tier_used = cand.tier_used;
        match role_runner.execute_role(&ctx).await {
            Ok(out) => {
                let stage_end_ms = out.completed_at_ms.unwrap_or(out.last_activity_ms);
                let stage_verdict =
                    evaluate_stage_timeout(stage_started_ms, out.last_activity_ms, stage_end_ms);
                let run_verdict =
                    evaluate_run_timeout(run_started_ms, out.last_activity_ms, stage_end_ms);
                if stage_verdict != HeartbeatTimeoutVerdict::Active
                    || run_verdict != HeartbeatTimeoutVerdict::Active
                {
                    last_err = Some(
                        AppError::from_code(
                            ErrorCode::TurnSendTimeout,
                            Some(host_id.to_owned()),
                            Some(cand.triple.harness),
                        )
                        .with_summary(format!(
                            "角色 {:?} 触发活动心跳动态超时（stage={stage_verdict:?}, run={run_verdict:?}）",
                            ctx.role
                        )),
                    );
                    continue;
                }
                match validate_non_empty_role_output(ctx.role, &out.raw_output, Some(host_id)) {
                    Ok(bytes) => return Ok((out, cand.triple, cand.tier_used, bytes)),
                    Err(e) => {
                        last_err = Some(e);
                        continue;
                    }
                }
            }
            Err(e) => {
                last_err = Some(e);
                continue;
            }
        }
    }
    Err(last_err.unwrap_or_else(|| {
        AppError::from_code(ErrorCode::TurnExecutionFailed, Some(host_id.to_owned()), None)
            .with_summary(format!("角色 {:?} 全部三层轮转槽位执行失败或返回空输出", base_ctx.role))
    }))
}

async fn check_main_dir_dirty_overlap(
    repo_path: &Path,
    default_branch: &str,
    touched_paths: &[String],
) -> Result<bool, AppError> {
    let current_branch = run_git_pipeline(repo_path, &["symbolic-ref", "--short", "HEAD"])
        .await
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned());
    if current_branch.as_deref() != Some(default_branch) {
        return Ok(true);
    }
    let status_out = run_git_pipeline(repo_path, &["status", "--porcelain"]).await?;
    if !status_out.status.success() {
        return Ok(true);
    }
    let touched_set: HashSet<String> = touched_paths
        .iter()
        .map(|p| p.trim().replace('\\', "/").trim_start_matches("./").to_owned())
        .collect();
    for line in String::from_utf8_lossy(&status_out.stdout).lines() {
        if line.len() < 4 {
            continue;
        }
        let raw_entry = line[3..].trim();
        for segment in raw_entry.split(" -> ") {
            let norm = segment
                .trim()
                .trim_matches('"')
                .replace('\\', "/")
                .trim_start_matches("./")
                .to_owned();
            if touched_set.contains(&norm) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Executes a full single-worktree 6-role System 2 self-optimization run (`StartOptimizationRun`, `S-41` / `FD-9 §9.3`).
#[allow(clippy::too_many_arguments)]
pub async fn execute_start_optimization_run<S: HostStore>(
    store: &S,
    runtime: &Arc<OptimizerPipelineRuntimeState>,
    role_runner: &dyn OptimizerRoleRunner,
    gate_runner: &dyn GateCommandRunner,
    safety_guard: &dyn CommandSafetyGuard,
    redactor: &SecretRedactor,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    input: StartOptimizationRunInput,
    default_triple: &ExecutorTriple,
    now_ms: i64,
) -> Result<OptimizationPipelineOutcome, AppError> {
    if let Some(result_seq) = store
        .find_dedup_seq(cmd_id)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?
    {
        return Ok(OptimizationPipelineOutcome::Duplicate { result_seq });
    }

    let _single_flight = runtime.try_acquire_project(&input.project_id, host_id)?;

    let projects = store
        .list_projects()
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    let Some(project) = projects.into_iter().find(|p| p.project_id == input.project_id) else {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            Some(host_id.to_owned()),
            None,
        )
        .with_summary(format!("未找到项目 {}", input.project_id)));
    };
    let repo_path = PathBuf::from(&project.repo_path);
    let default_branch = validate_git_branch_name(&project.default_branch, Some(host_id))?;

    let baseline = align_remote_baseline_non_destructive(&repo_path, &default_branch).await?;
    let selection = select_next_optimization_node(
        store,
        redactor,
        host_id,
        &input.project_id,
        input.target_node_key.as_deref(),
        input.force,
        Some(baseline.clone()),
        now_ms,
    )
    .await?;
    let Some(selection) = selection else {
        return Ok(OptimizationPipelineOutcome::NoEligibleNode);
    };

    let config = store
        .get_project_optimization_config(&input.project_id)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    let all_nodes = store
        .list_project_feature_nodes(&input.project_id)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    let Some(node) = all_nodes
        .iter()
        .find(|n| n.node_key == selection.node_key && n.level == 3)
        .cloned()
    else {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            Some(host_id.to_owned()),
            None,
        )
        .with_summary(format!("未找到 L3 节点 {}", selection.node_key)));
    };

    let parent_l2_key = node.parent_key.clone();
    let parent_l2_node = parent_l2_key
        .as_deref()
        .and_then(|k| all_nodes.iter().find(|n| n.node_key == k));
    let parent_l1_key = parent_l2_node.and_then(|n| n.parent_key.clone());
    let micro_spec = parent_l2_node.and_then(|l2| {
        l2.micro_specs
            .iter()
            .find(|c| c.l3_node_key == node.node_key)
            .cloned()
    });
    let fast_verify_commands = micro_spec
        .as_ref()
        .map(|c| c.fast_verify_commands.clone())
        .unwrap_or_default();

    let run_uuid = Uuid::now_v7();
    let short_id = &run_uuid.simple().to_string()[..12];
    let run_id = format!("opt-{short_id}");
    let branch_name = format!("cc/opt-{short_id}");
    let worktree_path = std::env::temp_dir().join(format!("cc-opt-wt-{short_id}"));
    let wt_str = worktree_path.to_string_lossy().to_string();
    let base_rev = baseline
        .base_commit_sha
        .as_deref()
        .filter(|s| is_valid_git_hex_sha(s))
        .map(str::to_owned)
        .unwrap_or_else(|| "HEAD".to_owned());

    let mut wt_guard = SandboxWorktreeDropGuard::new(worktree_path.clone());
    let add_out = run_git_pipeline(
        &repo_path,
        &["worktree", "add", "-b", &branch_name, &wt_str, &base_rev],
    )
    .await?;
    if !add_out.status.success() {
        let stderr_redacted = redactor.redact(String::from_utf8_lossy(&add_out.stderr).trim());
        cleanup_sandbox_worktree(&repo_path, &worktree_path, Some(&branch_name)).await;
        wt_guard.disarm();
        return Err(AppError::from_code(
            ErrorCode::GitWorktreeCreateFailed,
            Some(host_id.to_owned()),
            None,
        )
        .with_summary(format!("创建自优化隔离 Worktree 失败：{stderr_redacted}")));
    }

    let run_res = run_six_role_in_worktree(
        store,
        role_runner,
        gate_runner,
        safety_guard,
        redactor,
        host_id,
        cmd_id,
        client_pubkey,
        &input,
        default_triple,
        now_ms,
        &repo_path,
        &default_branch,
        &baseline,
        &selection,
        &config,
        &all_nodes,
        &node,
        parent_l2_key,
        parent_l1_key,
        micro_spec,
        &fast_verify_commands,
        &run_id,
        &branch_name,
        &worktree_path,
        &wt_str,
        &base_rev,
        &mut wt_guard,
    )
    .await;

    // Guaranteed 0-residue cleanup on ANY early `?` error (e.g. 0-byte role output or malformed tag)
    if wt_guard.armed {
        cleanup_sandbox_worktree(&repo_path, &worktree_path, Some(&branch_name)).await;
        wt_guard.disarm();
        let _ = store
            .settle_claimed_findings_for_run(&run_id, vec![], false, now_ms + 1)
            .await;
    }
    run_res
}

#[allow(clippy::too_many_arguments)]
async fn run_six_role_in_worktree<S: HostStore>(
    store: &S,
    role_runner: &dyn OptimizerRoleRunner,
    gate_runner: &dyn GateCommandRunner,
    safety_guard: &dyn CommandSafetyGuard,
    redactor: &SecretRedactor,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    input: &StartOptimizationRunInput,
    default_triple: &ExecutorTriple,
    now_ms: i64,
    repo_path: &Path,
    default_branch: &str,
    baseline: &crate::optimizer_scheduler::RemoteBaselineAlignment,
    selection: &cc_protocol::ScheduleSelectionDto,
    config: &ProjectOptimizationConfigDto,
    all_nodes: &[ProjectFeatureNodeDto],
    node: &ProjectFeatureNodeDto,
    parent_l2_key: Option<String>,
    parent_l1_key: Option<String>,
    micro_spec: Option<FeatureMicroSpecCardDto>,
    fast_verify_commands: &[String],
    run_id: &str,
    branch_name: &str,
    worktree_path: &Path,
    wt_str: &str,
    base_rev: &str,
    wt_guard: &mut SandboxWorktreeDropGuard,
) -> Result<OptimizationPipelineOutcome, AppError> {
    let run_id = run_id.to_owned();
    let branch_name = branch_name.to_owned();
    let worktree_path = worktree_path.to_path_buf();
    let wt_str = wt_str.to_owned();
    let repo_path = repo_path.to_path_buf();
    let default_branch = default_branch.to_owned();
    let fast_verify_commands = fast_verify_commands.to_vec();

    // Claim scoped open non-poison-pill findings for this L3 node
    let claimed_findings = store
        .claim_findings_for_node(&input.project_id, &node.node_key, &run_id, 10, now_ms)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    let claimed_ids: Vec<String> = claimed_findings
        .iter()
        .map(|f| f.finding_id.clone())
        .collect();

    let mut run_dto = OptimizationRunDto {
        run_id: run_id.clone(),
        project_id: input.project_id.clone(),
        node_key: node.node_key.clone(),
        parent_l2_key,
        parent_l1_key,
        surface_kind: node.surface_kind,
        arch_consolidation: selection.arch_consolidation,
        baseline_state: baseline.state,
        base_commit_sha: baseline.base_commit_sha.clone(),
        worktree_branch: Some(branch_name.clone()),
        disposition: OptimizationRunDisposition::Running,
        current_role: Some(OptimizationRole::Scanner),
        rework_round: 0,
        claimed_finding_ids: claimed_ids,
        touched_paths: Vec::new(),
        role_receipts: Vec::new(),
        gate_evaluation: None,
        has_diff_snapshot: false,
        merge_commit_sha: None,
        pending_approval_id: None,
        root_cause_excerpt: None,
        error_code: None,
        last_heartbeat_ms: now_ms,
        started_at_ms: now_ms,
        completed_at_ms: None,
    };

    let persist_terminal = |dto: &mut OptimizationRunDto,
                            wt_path_opt: Option<String>,
                            diff_snap_opt: Option<String>,
                            completed_ms: i64| {
        dto.completed_at_ms = Some(completed_ms);
        dto.last_heartbeat_ms = completed_ms;
        dto.has_diff_snapshot = diff_snap_opt.as_ref().is_some_and(|s| !s.is_empty());
        redact_optimization_run_dto(dto, redactor);
        build_sanitized_stored_record(dto, wt_path_opt, diff_snap_opt)
    };

    let make_base_ctx = |role: OptimizationRole,
                         rework_round: u8,
                         incremental_hunks_only: bool,
                         incremental_diff: Option<String>,
                         whitelist: Vec<String>,
                         rework_feedback: Option<String>| RoleInvocationContext {
        run_id: run_id.clone(),
        project_id: input.project_id.clone(),
        role,
        triple: default_triple.clone(),
        tier_used: 1,
        worktree_path: worktree_path.clone(),
        node: node.clone(),
        micro_spec: micro_spec.clone(),
        arch_consolidation: selection.arch_consolidation,
        rework_round,
        incremental_hunks_only,
        incremental_diff,
        claimed_findings: claimed_findings.clone(),
        failure_blacklist: selection.failure_blacklist.clone(),
        foundation_bridge: selection.foundation_bridge.clone(),
        architect_whitelist: whitelist,
        rework_feedback,
    };

    // =========================================================================
    // Role ①: Scanner (Read-Only BLAKE3 Guarded)
    // =========================================================================
    let b0_scan = compute_worktree_blake3_snapshot(&worktree_path).await?;
    let scan_ctx = make_base_ctx(OptimizationRole::Scanner, 0, false, None, Vec::new(), None);
    let (scan_out, scan_triple, scan_tier, scan_bytes) = invoke_role_with_rotation(
        store,
        config,
        default_triple,
        role_runner,
        &scan_ctx,
        now_ms,
        now_ms,
        host_id,
    )
    .await?;
    let b1_scan = compute_worktree_blake3_snapshot(&worktree_path).await?;
    if b0_scan != b1_scan {
        run_dto.role_receipts.push(OptimizationRoleReceiptDto {
            role: OptimizationRole::Scanner,
            status: OptimizationRoleStatus::MutatedViolation,
            triple: scan_triple,
            tier_used: scan_tier,
            rework_round: 0,
            incremental_hunks_only: false,
            blake3_before: Some(b0_scan),
            blake3_after: Some(b1_scan),
            output_bytes: scan_bytes,
            summary: "只读角色 Scanner 擅自修改沙箱工作区".into(),
            started_at_ms: now_ms,
            completed_at_ms: now_ms + 1,
        });
        run_dto.disposition = OptimizationRunDisposition::ReadonlyMutated;
        run_dto.current_role = Some(OptimizationRole::Scanner);
        run_dto.error_code = Some(ErrorCode::OptimizerReadonlyRoleMutated);
        run_dto.root_cause_excerpt = Some("Scanner 违反只读 BLAKE3 契约修改了沙箱文件".into());
        cleanup_sandbox_worktree(&repo_path, &worktree_path, Some(&branch_name)).await;
        wt_guard.disarm();
        let stored = persist_terminal(&mut run_dto, None, None, now_ms + 1);
        let _ = store
            .settle_claimed_findings_for_run(&run_id, vec![], true, now_ms + 1)
            .await;
        let fail_upd = build_gate_failure_node_update(
            node,
            config,
            "Scanner readonly BLAKE3 violation",
            false,
            redactor,
            now_ms + 1,
        );
        let _ = store.update_feature_node_schedule_outcome(fail_upd).await;
        let _ = store
            .commit_optimization_run_event_idempotent(
                Some(cmd_id),
                client_pubkey,
                stored,
                run_dto,
                None,
                now_ms + 1,
            )
            .await;
        return Err(AppError::from_code(
            ErrorCode::OptimizerReadonlyRoleMutated,
            Some(host_id.to_owned()),
            None,
        ));
    }

    ingest_deferred_findings(
        store,
        redactor,
        host_id,
        &input.project_id,
        all_nodes,
        &scan_out.raw_output,
        now_ms + 1,
    )
    .await?;

    let scan_report = extract_tagged_json_lenient::<ScanReportPayload>(
        &scan_out.raw_output,
        "SCAN_REPORT_JSON",
        Some(host_id),
    )?
    .ok_or_else(|| {
        AppError::from_code(ErrorCode::TurnExecutionFailed, Some(host_id.to_owned()), None)
            .with_summary("Scanner 输出缺少 <SCAN_REPORT_JSON> 标签")
    })?;

    run_dto.role_receipts.push(OptimizationRoleReceiptDto {
        role: OptimizationRole::Scanner,
        status: if scan_report.healthy_noop {
            OptimizationRoleStatus::HealthyNoop
        } else {
            OptimizationRoleStatus::Passed
        },
        triple: scan_triple,
        tier_used: scan_tier,
        rework_round: 0,
        incremental_hunks_only: false,
        blake3_before: Some(b0_scan),
        blake3_after: Some(b1_scan),
        output_bytes: scan_bytes,
        summary: sanitize_optimizer_text(&scan_report.summary, redactor),
        started_at_ms: now_ms,
        completed_at_ms: now_ms + 1,
    });

    if scan_report.healthy_noop {
        run_dto.disposition = OptimizationRunDisposition::HealthyNoop;
        run_dto.current_role = None;
        cleanup_sandbox_worktree(&repo_path, &worktree_path, Some(&branch_name)).await;
        wt_guard.disarm();
        let _ = store
            .settle_claimed_findings_for_run(&run_id, vec![], false, now_ms + 2)
            .await;
        let noop_upd = build_healthy_noop_node_update(node, config, now_ms + 2);
        store
            .update_feature_node_schedule_outcome(noop_upd)
            .await
            .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
        let stored = persist_terminal(&mut run_dto, None, None, now_ms + 2);
        return match store
            .commit_optimization_run_event_idempotent(
                Some(cmd_id),
                client_pubkey,
                stored,
                run_dto.clone(),
                None,
                now_ms + 2,
            )
            .await
            .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?
        {
            CommitOptimizationRunOutcome::Applied { envelope } => {
                Ok(OptimizationPipelineOutcome::Applied {
                    run: Box::new(run_dto),
                    envelope,
                })
            }
            CommitOptimizationRunOutcome::Duplicate { result_seq } => {
                Ok(OptimizationPipelineOutcome::Duplicate { result_seq })
            }
            CommitOptimizationRunOutcome::DispositionConflict { current_disposition } => {
                Ok(OptimizationPipelineOutcome::AlreadySettled { current_disposition })
            }
        };
    }

    // =========================================================================
    // Role ②: Architect (Read-Only BLAKE3 Guarded + `<= 4` Prod File Hard Cap)
    // =========================================================================
    run_dto.current_role = Some(OptimizationRole::Architect);
    let b0_arch = compute_worktree_blake3_snapshot(&worktree_path).await?;
    let arch_ctx = make_base_ctx(OptimizationRole::Architect, 0, false, None, Vec::new(), None);
    let (arch_out, arch_triple, arch_tier, arch_bytes) = invoke_role_with_rotation(
        store,
        config,
        default_triple,
        role_runner,
        &arch_ctx,
        now_ms,
        now_ms + 2,
        host_id,
    )
    .await?;
    let b1_arch = compute_worktree_blake3_snapshot(&worktree_path).await?;
    if b0_arch != b1_arch {
        run_dto.role_receipts.push(OptimizationRoleReceiptDto {
            role: OptimizationRole::Architect,
            status: OptimizationRoleStatus::MutatedViolation,
            triple: arch_triple,
            tier_used: arch_tier,
            rework_round: 0,
            incremental_hunks_only: false,
            blake3_before: Some(b0_arch),
            blake3_after: Some(b1_arch),
            output_bytes: arch_bytes,
            summary: "只读角色 Architect 擅自修改沙箱工作区".into(),
            started_at_ms: now_ms + 2,
            completed_at_ms: now_ms + 3,
        });
        run_dto.disposition = OptimizationRunDisposition::ReadonlyMutated;
        run_dto.error_code = Some(ErrorCode::OptimizerReadonlyRoleMutated);
        run_dto.root_cause_excerpt = Some("Architect 违反只读 BLAKE3 契约修改了沙箱文件".into());
        cleanup_sandbox_worktree(&repo_path, &worktree_path, Some(&branch_name)).await;
        wt_guard.disarm();
        let stored = persist_terminal(&mut run_dto, None, None, now_ms + 3);
        let _ = store
            .settle_claimed_findings_for_run(&run_id, vec![], true, now_ms + 3)
            .await;
        let fail_upd = build_gate_failure_node_update(
            node,
            config,
            "Architect readonly BLAKE3 violation",
            false,
            redactor,
            now_ms + 3,
        );
        let _ = store.update_feature_node_schedule_outcome(fail_upd).await;
        let _ = store
            .commit_optimization_run_event_idempotent(
                Some(cmd_id),
                client_pubkey,
                stored,
                run_dto,
                None,
                now_ms + 3,
            )
            .await;
        return Err(AppError::from_code(
            ErrorCode::OptimizerReadonlyRoleMutated,
            Some(host_id.to_owned()),
            None,
        ));
    }

    ingest_deferred_findings(
        store,
        redactor,
        host_id,
        &input.project_id,
        all_nodes,
        &arch_out.raw_output,
        now_ms + 3,
    )
    .await?;

    let arch_plan = extract_tagged_json_lenient::<ArchPlanPayload>(
        &arch_out.raw_output,
        "ARCH_PLAN_JSON",
        Some(host_id),
    )?
    .ok_or_else(|| {
        AppError::from_code(ErrorCode::TurnExecutionFailed, Some(host_id.to_owned()), None)
            .with_summary("Architect 输出缺少 <ARCH_PLAN_JSON> 标签")
    })?;

    let architect_whitelist = match validate_architect_whitelist(&arch_plan.whitelist_files, Some(host_id)) {
        Ok(wl) => wl,
        Err(err) => {
            run_dto.role_receipts.push(OptimizationRoleReceiptDto {
                role: OptimizationRole::Architect,
                status: OptimizationRoleStatus::Failed,
                triple: arch_triple,
                tier_used: arch_tier,
                rework_round: 0,
                incremental_hunks_only: false,
                blake3_before: Some(b0_arch),
                blake3_after: Some(b1_arch),
                output_bytes: arch_bytes,
                summary: sanitize_optimizer_text(&err.summary, redactor),
                started_at_ms: now_ms + 2,
                completed_at_ms: now_ms + 3,
            });
            run_dto.disposition = OptimizationRunDisposition::GateFailed;
            run_dto.error_code = Some(ErrorCode::OptimizerGateFailed);
            run_dto.root_cause_excerpt = Some(sanitize_optimizer_text(&err.summary, redactor));
            cleanup_sandbox_worktree(&repo_path, &worktree_path, Some(&branch_name)).await;
            wt_guard.disarm();
            let stored = persist_terminal(&mut run_dto, None, None, now_ms + 3);
            let _ = store
                .settle_claimed_findings_for_run(&run_id, vec![], true, now_ms + 3)
                .await;
            let fail_upd = build_gate_failure_node_update(
                node,
                config,
                &err.summary,
                true,
                redactor,
                now_ms + 3,
            );
            let _ = store.update_feature_node_schedule_outcome(fail_upd).await;
            let _ = store
                .commit_optimization_run_event_idempotent(
                    Some(cmd_id),
                    client_pubkey,
                    stored,
                    run_dto,
                    None,
                    now_ms + 3,
                )
                .await;
            return Err(err);
        }
    };

    run_dto.role_receipts.push(OptimizationRoleReceiptDto {
        role: OptimizationRole::Architect,
        status: OptimizationRoleStatus::Passed,
        triple: arch_triple,
        tier_used: arch_tier,
        rework_round: 0,
        incremental_hunks_only: false,
        blake3_before: Some(b0_arch),
        blake3_after: Some(b1_arch),
        output_bytes: arch_bytes,
        summary: sanitize_optimizer_text(
            &format!(
                "{}（白名单 {} 文件 <= {}）",
                arch_plan.summary,
                architect_whitelist.len(),
                OPTIMIZER_MAX_PRODUCTION_FILES
            ),
            redactor,
        ),
        started_at_ms: now_ms + 2,
        completed_at_ms: now_ms + 3,
    });

    // =========================================================================
    // Roles ③ Implementer <-> ④ Reviewer <-> ⑤ Tester + 4-Gate Verifier Loop
    // =========================================================================
    let max_rework = config.max_rework_rounds.min(2);
    let mut rework_round = 0u8;
    let mut prior_reviewer_passed = false;
    let mut prev_reviewed_diff: Option<String> = None;
    let mut rework_feedback: Option<String> = None;
    let final_gate_eval: FourGateEvaluationDto;
    let final_stats: Vec<ChangedFileDiffStat>;
    let mut step_ts = now_ms + 4;

    loop {
        run_dto.rework_round = rework_round;

        // Role ③: Implementer
        run_dto.current_role = Some(OptimizationRole::Implementer);
        let impl_ctx = make_base_ctx(
            OptimizationRole::Implementer,
            rework_round,
            false,
            None,
            architect_whitelist.clone(),
            rework_feedback.clone(),
        );
        let (impl_out, impl_triple, impl_tier, impl_bytes) = invoke_role_with_rotation(
            store,
            config,
            default_triple,
            role_runner,
            &impl_ctx,
            now_ms,
            step_ts,
            host_id,
        )
        .await?;
        step_ts += 1;
        let impl_clean = sanitize_optimizer_text(&impl_out.raw_output, redactor);
        run_dto.role_receipts.push(OptimizationRoleReceiptDto {
            role: OptimizationRole::Implementer,
            status: OptimizationRoleStatus::Passed,
            triple: impl_triple,
            tier_used: impl_tier,
            rework_round,
            incremental_hunks_only: false,
            blake3_before: None,
            blake3_after: None,
            output_bytes: impl_bytes,
            summary: impl_clean.chars().take(160).collect(),
            started_at_ms: step_ts - 1,
            completed_at_ms: step_ts,
        });

        let (_impl_stats, impl_diff) = collect_worktree_diff_and_stats(&worktree_path).await?;
        let incremental_hunks_only = prior_reviewer_passed;
        let incremental_diff = if incremental_hunks_only {
            prev_reviewed_diff
                .as_deref()
                .map(|prev| compute_incremental_diff_hunks(prev, &impl_diff))
                .or_else(|| Some(impl_diff.clone()))
        } else {
            Some(impl_diff.clone())
        };

        // Role ④: Reviewer (Read-Only BLAKE3 Guarded + Incremental Hunk Anti-Moving-Goalposts)
        run_dto.current_role = Some(OptimizationRole::Reviewer);
        let b0_rev = compute_worktree_blake3_snapshot(&worktree_path).await?;
        let rev_ctx = make_base_ctx(
            OptimizationRole::Reviewer,
            rework_round,
            incremental_hunks_only,
            incremental_diff,
            architect_whitelist.clone(),
            rework_feedback.clone(),
        );
        let (rev_out, rev_triple, rev_tier, rev_bytes) = invoke_role_with_rotation(
            store,
            config,
            default_triple,
            role_runner,
            &rev_ctx,
            now_ms,
            step_ts,
            host_id,
        )
        .await?;
        let b1_rev = compute_worktree_blake3_snapshot(&worktree_path).await?;
        step_ts += 1;
        if b0_rev != b1_rev {
            run_dto.role_receipts.push(OptimizationRoleReceiptDto {
                role: OptimizationRole::Reviewer,
                status: OptimizationRoleStatus::MutatedViolation,
                triple: rev_triple,
                tier_used: rev_tier,
                rework_round,
                incremental_hunks_only,
                blake3_before: Some(b0_rev),
                blake3_after: Some(b1_rev),
                output_bytes: rev_bytes,
                summary: "只读角色 Reviewer 擅自修改沙箱工作区".into(),
                started_at_ms: step_ts - 1,
                completed_at_ms: step_ts,
            });
            run_dto.disposition = OptimizationRunDisposition::ReadonlyMutated;
            run_dto.error_code = Some(ErrorCode::OptimizerReadonlyRoleMutated);
            run_dto.root_cause_excerpt = Some("Reviewer 违反只读 BLAKE3 契约修改了沙箱文件".into());
            cleanup_sandbox_worktree(&repo_path, &worktree_path, Some(&branch_name)).await;
            wt_guard.disarm();
            let stored = persist_terminal(&mut run_dto, None, None, step_ts);
            let _ = store
                .settle_claimed_findings_for_run(&run_id, vec![], true, step_ts)
                .await;
            let fail_upd = build_gate_failure_node_update(
                node,
                config,
                "Reviewer readonly BLAKE3 violation",
                false,
                redactor,
                step_ts,
            );
            let _ = store.update_feature_node_schedule_outcome(fail_upd).await;
            let _ = store
                .commit_optimization_run_event_idempotent(
                    Some(cmd_id),
                    client_pubkey,
                    stored,
                    run_dto,
                    None,
                    step_ts,
                )
                .await;
            return Err(AppError::from_code(
                ErrorCode::OptimizerReadonlyRoleMutated,
                Some(host_id.to_owned()),
                None,
            ));
        }

        ingest_deferred_findings(
            store,
            redactor,
            host_id,
            &input.project_id,
            all_nodes,
            &rev_out.raw_output,
            step_ts,
        )
        .await?;

        let rev_verdict = extract_tagged_json_lenient::<RoleVerdictPayload>(
            &rev_out.raw_output,
            "REVIEW_VERDICT_JSON",
            Some(host_id),
        )?
        .ok_or_else(|| {
            AppError::from_code(ErrorCode::TurnExecutionFailed, Some(host_id.to_owned()), None)
                .with_summary("Reviewer 输出缺少 <REVIEW_VERDICT_JSON> 标签")
        })?;
        let rev_passed = rev_verdict.verdict.eq_ignore_ascii_case("PASS");
        run_dto.role_receipts.push(OptimizationRoleReceiptDto {
            role: OptimizationRole::Reviewer,
            status: if rev_passed {
                OptimizationRoleStatus::Passed
            } else {
                OptimizationRoleStatus::ReworkRequested
            },
            triple: rev_triple,
            tier_used: rev_tier,
            rework_round,
            incremental_hunks_only,
            blake3_before: Some(b0_rev),
            blake3_after: Some(b1_rev),
            output_bytes: rev_bytes,
            summary: sanitize_optimizer_text(&rev_verdict.summary, redactor),
            started_at_ms: step_ts - 1,
            completed_at_ms: step_ts,
        });

        if !rev_passed {
            prior_reviewer_passed = false;
            rework_feedback = rev_verdict
                .feedback
                .or(Some(rev_verdict.summary.clone()));
            if rework_round < max_rework {
                rework_round += 1;
                continue;
            }
            let (diff_snap, _) = redact_and_cap_diff_snapshot(&impl_diff, redactor);
            run_dto.disposition = OptimizationRunDisposition::GateFailed;
            run_dto.error_code = Some(ErrorCode::OptimizerGateFailed);
            run_dto.root_cause_excerpt = rework_feedback
                .as_deref()
                .map(|s| sanitize_optimizer_text(s, redactor));
            cleanup_sandbox_worktree(&repo_path, &worktree_path, Some(&branch_name)).await;
            wt_guard.disarm();
            let stored = persist_terminal(&mut run_dto, None, Some(diff_snap), step_ts);
            let _ = store
                .settle_claimed_findings_for_run(&run_id, vec![], true, step_ts)
                .await;
            let fail_upd = build_gate_failure_node_update(
                node,
                config,
                run_dto.root_cause_excerpt.as_deref().unwrap_or("Reviewer rework exhausted"),
                false,
                redactor,
                step_ts,
            );
            let _ = store.update_feature_node_schedule_outcome(fail_upd).await;
            let _ = store
                .commit_optimization_run_event_idempotent(
                    Some(cmd_id),
                    client_pubkey,
                    stored,
                    run_dto,
                    None,
                    step_ts,
                )
                .await;
            return Err(AppError::from_code(
                ErrorCode::OptimizerGateFailed,
                Some(host_id.to_owned()),
                None,
            ));
        }

        prior_reviewer_passed = true;
        prev_reviewed_diff = Some(impl_diff.clone());

        // Role ⑤: Tester (REWORK skips redundant Gate 4 and loops straight back to Implementer!)
        run_dto.current_role = Some(OptimizationRole::Tester);
        let tester_ctx = make_base_ctx(
            OptimizationRole::Tester,
            rework_round,
            false,
            None,
            architect_whitelist.clone(),
            rework_feedback.clone(),
        );
        let (test_out, test_triple, test_tier, test_bytes) = invoke_role_with_rotation(
            store,
            config,
            default_triple,
            role_runner,
            &tester_ctx,
            now_ms,
            step_ts,
            host_id,
        )
        .await?;
        step_ts += 1;

        let tester_verdict = extract_tagged_json_lenient::<RoleVerdictPayload>(
            &test_out.raw_output,
            "TESTER_VERDICT_JSON",
            Some(host_id),
        )?
        .ok_or_else(|| {
            AppError::from_code(ErrorCode::TurnExecutionFailed, Some(host_id.to_owned()), None)
                .with_summary("Tester 输出缺少 <TESTER_VERDICT_JSON> 标签")
        })?;
        let tester_passed = tester_verdict.verdict.eq_ignore_ascii_case("PASS");
        run_dto.role_receipts.push(OptimizationRoleReceiptDto {
            role: OptimizationRole::Tester,
            status: if tester_passed {
                OptimizationRoleStatus::Passed
            } else {
                OptimizationRoleStatus::ReworkRequested
            },
            triple: test_triple,
            tier_used: test_tier,
            rework_round,
            incremental_hunks_only: false,
            blake3_before: None,
            blake3_after: None,
            output_bytes: test_bytes,
            summary: sanitize_optimizer_text(&tester_verdict.summary, redactor),
            started_at_ms: step_ts - 1,
            completed_at_ms: step_ts,
        });

        let (current_stats, current_diff) = collect_worktree_diff_and_stats(&worktree_path).await?;
        if !tester_passed {
            rework_feedback = tester_verdict
                .feedback
                .or(Some(tester_verdict.summary.clone()));
            if rework_round < max_rework {
                // Skip redundant Gate 4 and route straight back to Implementer!
                rework_round += 1;
                continue;
            }
            let gate_eval = evaluate_four_gates(FourGateInput {
                worktree_path: &worktree_path,
                surface_kind: node.surface_kind,
                arch_consolidation: selection.arch_consolidation,
                architect_whitelist: &architect_whitelist,
                slice_allowed_paths: &node.allowed_paths,
                fast_verify_commands: &fast_verify_commands,
                changed_files: &current_stats,
                unified_diff: &current_diff,
                safety_guard,
                cmd_runner: gate_runner,
                redactor,
                run_gate4: false,
            })
            .await?;
            let (diff_snap, _) = redact_and_cap_diff_snapshot(&current_diff, redactor);
            run_dto.gate_evaluation = Some(gate_eval);
            run_dto.disposition = OptimizationRunDisposition::GateFailed;
            run_dto.error_code = Some(ErrorCode::OptimizerGateFailed);
            run_dto.root_cause_excerpt = rework_feedback
                .as_deref()
                .map(|s| sanitize_optimizer_text(s, redactor));
            cleanup_sandbox_worktree(&repo_path, &worktree_path, Some(&branch_name)).await;
            wt_guard.disarm();
            let stored = persist_terminal(&mut run_dto, None, Some(diff_snap), step_ts);
            let _ = store
                .settle_claimed_findings_for_run(&run_id, vec![], true, step_ts)
                .await;
            let fail_upd = build_gate_failure_node_update(
                node,
                config,
                run_dto.root_cause_excerpt.as_deref().unwrap_or("Tester rework exhausted"),
                false,
                redactor,
                step_ts,
            );
            let _ = store.update_feature_node_schedule_outcome(fail_upd).await;
            let _ = store
                .commit_optimization_run_event_idempotent(
                    Some(cmd_id),
                    client_pubkey,
                    stored,
                    run_dto,
                    None,
                    step_ts,
                )
                .await;
            return Err(AppError::from_code(
                ErrorCode::OptimizerGateFailed,
                Some(host_id.to_owned()),
                None,
            ));
        }

        // Anti-Deadlock 4-Gate Verifier
        let gate_eval = evaluate_four_gates(FourGateInput {
            worktree_path: &worktree_path,
            surface_kind: node.surface_kind,
            arch_consolidation: selection.arch_consolidation,
            architect_whitelist: &architect_whitelist,
            slice_allowed_paths: &node.allowed_paths,
            fast_verify_commands: &fast_verify_commands,
            changed_files: &current_stats,
            unified_diff: &current_diff,
            safety_guard,
            cmd_runner: gate_runner,
            redactor,
            run_gate4: true,
        })
        .await?;

        if gate_eval.all_passed {
            final_gate_eval = gate_eval;
            final_stats = current_stats;
            break;
        }

        if rework_round < max_rework {
            rework_feedback = gate_eval.root_cause_excerpt.clone();
            rework_round += 1;
            continue;
        }

        // Gates exhausted -> discard sandbox (0 residue!), persist redacted snapshot & root-cause excerpt
        let (diff_snap, _) = redact_and_cap_diff_snapshot(&current_diff, redactor);
        let root_cause = gate_eval.root_cause_excerpt.clone();
        run_dto.gate_evaluation = Some(gate_eval);
        run_dto.disposition = OptimizationRunDisposition::GateFailed;
        run_dto.error_code = Some(ErrorCode::OptimizerGateFailed);
        run_dto.root_cause_excerpt = root_cause.clone();
        run_dto.touched_paths = current_stats.iter().map(|s| s.rel_path.clone()).collect();
        cleanup_sandbox_worktree(&repo_path, &worktree_path, Some(&branch_name)).await;
        wt_guard.disarm();
        let stored = persist_terminal(&mut run_dto, None, Some(diff_snap), step_ts);
        let _ = store
            .settle_claimed_findings_for_run(&run_id, vec![], true, step_ts)
            .await;
        let fail_upd = build_gate_failure_node_update(
            node,
            config,
            root_cause.as_deref().unwrap_or("4-Gate check failed"),
            false,
            redactor,
            step_ts,
        );
        let _ = store.update_feature_node_schedule_outcome(fail_upd).await;
        let _ = store
            .commit_optimization_run_event_idempotent(
                Some(cmd_id),
                client_pubkey,
                stored,
                run_dto,
                None,
                step_ts,
            )
            .await;
        return Err(AppError::from_code(
            ErrorCode::OptimizerGateFailed,
            Some(host_id.to_owned()),
            None,
        ));
    }

    run_dto.gate_evaluation = Some(final_gate_eval);
    run_dto.touched_paths = final_stats.iter().map(|s| s.rel_path.clone()).collect();

    // Commit verified 4-Gate patch inside the isolated worktree BEFORE Role ⑥ Evolver runs so
    // ONLY the exact verified bytes are committed onto `cc/opt-<id>`!
    let _ = run_git_pipeline(&worktree_path, &["add", "-A"]).await?;
    let commit_msg = format!("chore(optimizer): {} ({})", node.node_key, run_id);
    let commit_out = run_git_pipeline(
        &worktree_path,
        &[
            "-c",
            "user.name=CC-AGENT-Optimizer",
            "-c",
            "user.email=optimizer@cc-agent.local",
            "commit",
            "-m",
            &commit_msg,
        ],
    )
    .await?;
    if !commit_out.status.success() {
        let stderr_redacted = redactor.redact(String::from_utf8_lossy(&commit_out.stderr).trim());
        cleanup_sandbox_worktree(&repo_path, &worktree_path, Some(&branch_name)).await;
        wt_guard.disarm();
        let _ = store
            .settle_claimed_findings_for_run(&run_id, vec![], false, step_ts)
            .await;
        return Err(AppError::from_code(
            ErrorCode::OptimizerGateFailed,
            Some(host_id.to_owned()),
            None,
        )
        .with_summary(format!("隔离沙箱提交补丁失败：{stderr_redacted}")));
    }

    let diff_range = format!("{base_rev}..HEAD");
    let committed_diff_out = run_git_pipeline(&worktree_path, &["diff", &diff_range]).await?;
    let raw_committed_diff = String::from_utf8_lossy(&committed_diff_out.stdout).into_owned();
    let (diff_snapshot, _) = redact_and_cap_diff_snapshot(&raw_committed_diff, redactor);

    // =========================================================================
    // Role ⑥: Evolver (Distills lessons back into System 1 `learning_episodes`)
    // =========================================================================
    run_dto.current_role = Some(OptimizationRole::Evolver);
    let evolver_ctx = make_base_ctx(
        OptimizationRole::Evolver,
        rework_round,
        false,
        None,
        architect_whitelist.clone(),
        None,
    );
    let (evolver_out, evolver_triple, evolver_tier, evolver_bytes) = invoke_role_with_rotation(
        store,
        config,
        default_triple,
        role_runner,
        &evolver_ctx,
        now_ms,
        step_ts,
        host_id,
    )
    .await?;
    step_ts += 1;
    let evolver_summary = if let Ok(Some(fb)) = extract_tagged_json_lenient::<EvolverFeedbackPayload>(
        &evolver_out.raw_output,
        "EVOLVER_FEEDBACK_JSON",
        Some(host_id),
    ) {
        if !fb.lesson.trim().is_empty() {
            let _ = ingest_learning_episode(
                store,
                redactor,
                host_id,
                Some(input.project_id.clone()),
                None,
                LearningEpisodeSignal::GoldenOneShot,
                &format!("[System2 Evolver · {}] {}", node.node_key, fb.lesson.trim()),
                step_ts,
            )
            .await;
        }
        sanitize_optimizer_text(&fb.summary, redactor)
    } else {
        sanitize_optimizer_text(&evolver_out.raw_output, redactor)
            .chars()
            .take(160)
            .collect()
    };
    run_dto.role_receipts.push(OptimizationRoleReceiptDto {
        role: OptimizationRole::Evolver,
        status: OptimizationRoleStatus::Passed,
        triple: evolver_triple,
        tier_used: evolver_tier,
        rework_round,
        incremental_hunks_only: false,
        blake3_before: None,
        blake3_after: None,
        output_bytes: evolver_bytes,
        summary: evolver_summary,
        started_at_ms: step_ts - 1,
        completed_at_ms: step_ts,
    });

    // =========================================================================
    // Dual-Track Disposal: AutoMerged vs ReviewReady (with Dirty-Overlap Downgrade)
    // =========================================================================
    let eligible_for_auto_merge = config.auto_merge_low_risk
        && matches!(
            node.surface_kind,
            OptimizationSurfaceKind::BackendState | OptimizationSurfaceKind::HostRuntime
        )
        && !selection.arch_consolidation
        && baseline.state != RemoteBaselineState::Diverged;

    let mut auto_merged_sha: Option<String> = None;
    if eligible_for_auto_merge {
        let dirty_overlap =
            check_main_dir_dirty_overlap(&repo_path, &default_branch, &run_dto.touched_paths)
                .await
                .unwrap_or(true);
        if !dirty_overlap {
            let merge_msg = format!("merge(optimizer): auto-merge {} ({})", node.node_key, run_id);
            let merge_out = run_git_pipeline(
                &repo_path,
                &[
                    "-c",
                    "user.name=CC-AGENT-Optimizer",
                    "-c",
                    "user.email=optimizer@cc-agent.local",
                    "merge",
                    "--no-ff",
                    "-m",
                    &merge_msg,
                    &branch_name,
                ],
            )
            .await?;
            if merge_out.status.success() {
                let sha_out = run_git_pipeline(&repo_path, &["rev-parse", "HEAD"]).await?;
                let sha = String::from_utf8_lossy(&sha_out.stdout).trim().to_owned();
                if !sha.is_empty() {
                    auto_merged_sha = Some(sha);
                }
            } else {
                // Conflict or dirty workspace -> abort merge immediately & auto-downgrade to ReviewReady!
                let _ = run_git_pipeline(&repo_path, &["merge", "--abort"]).await;
            }
        }
    }

    run_dto.current_role = None;
    let stored = if let Some(merge_sha) = auto_merged_sha {
        run_dto.disposition = OptimizationRunDisposition::AutoMerged;
        run_dto.merge_commit_sha = Some(merge_sha);
        cleanup_sandbox_worktree(&repo_path, &worktree_path, Some(&branch_name)).await;
        wt_guard.disarm();
        let _ = store
            .settle_claimed_findings_for_run(
                &run_id,
                run_dto.touched_paths.clone(),
                false,
                step_ts + 1,
            )
            .await;
        let landed_upd =
            build_patch_landed_node_update(node, selection.arch_consolidation, step_ts + 1);
        store
            .update_feature_node_schedule_outcome(landed_upd)
            .await
            .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
        persist_terminal(&mut run_dto, None, Some(diff_snapshot), step_ts + 1)
    } else {
        run_dto.disposition = OptimizationRunDisposition::ReviewReady;
        // Retain isolated worktree for Tier-1 live diff & human ApproveOptimizationMerge!
        wt_guard.disarm();
        persist_terminal(
            &mut run_dto,
            Some(wt_str),
            Some(diff_snapshot),
            step_ts + 1,
        )
    };

    match store
        .commit_optimization_run_event_idempotent(
            Some(cmd_id),
            client_pubkey,
            stored,
            run_dto.clone(),
            None,
            step_ts + 1,
        )
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?
    {
        CommitOptimizationRunOutcome::Applied { envelope } => {
            Ok(OptimizationPipelineOutcome::Applied {
                run: Box::new(run_dto),
                envelope,
            })
        }
        CommitOptimizationRunOutcome::Duplicate { result_seq } => {
            Ok(OptimizationPipelineOutcome::Duplicate { result_seq })
        }
        CommitOptimizationRunOutcome::DispositionConflict { current_disposition } => {
            Ok(OptimizationPipelineOutcome::AlreadySettled { current_disposition })
        }
    }
}

/// Approves and merges a `ReviewReady` optimization branch into the project's default branch,
/// settling touched findings, recording `merge_commit_sha`, and cleaning up the sandbox (`S-41 §三/§4.2`).
///
/// On merge conflict: immediately runs `git merge --abort` and returns `ErrorCode::DisposalMergeConflict`
/// keeping `main_dir` 100% clean. Serializes against concurrent `DiscardOptimizationRun`.
#[allow(clippy::too_many_arguments)]
pub async fn execute_approve_optimization_merge<S: HostStore>(
    store: &S,
    runtime: &Arc<OptimizerPipelineRuntimeState>,
    redactor: &SecretRedactor,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    project_id: &str,
    run_id: &str,
    now_ms: i64,
) -> Result<OptimizationPipelineOutcome, AppError> {
    if let Some(result_seq) = store
        .find_dedup_seq(cmd_id)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?
    {
        return Ok(OptimizationPipelineOutcome::Duplicate { result_seq });
    }

    let _disposal_mutex = runtime.disposal_mutex_for_run(run_id, host_id)?;
    let _disposal_lock = _disposal_mutex.lock().await;
    let Some(mut stored) = store
        .get_optimization_run(run_id)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?
    else {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            Some(host_id.to_owned()),
            None,
        )
        .with_summary(format!("未找到自优化轮次 {run_id}")));
    };
    if stored.project_id != project_id {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            Some(host_id.to_owned()),
            None,
        )
        .with_summary("自优化轮次与目标项目不匹配"));
    }
    if stored.disposition != OptimizationRunDisposition::ReviewReady {
        return Ok(OptimizationPipelineOutcome::AlreadySettled {
            current_disposition: stored.disposition,
        });
    }

    let Some(branch_name) = stored.worktree_branch.clone() else {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            Some(host_id.to_owned()),
            None,
        )
        .with_summary("该自优化提案缺少隔离分支信息"));
    };
    validate_git_branch_name(&branch_name, Some(host_id))?;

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
    let repo_path = PathBuf::from(&project.repo_path);
    let default_branch = validate_git_branch_name(&project.default_branch, Some(host_id))?;

    // Check current branch matches default_branch before merging
    let current_branch = run_git_pipeline(&repo_path, &["symbolic-ref", "--short", "HEAD"])
        .await
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned());
    if current_branch.as_deref() != Some(default_branch.as_str()) {
        return Err(AppError::from_code(
            ErrorCode::DisposalMergeConflict,
            Some(host_id.to_owned()),
            None,
        )
        .with_summary(format!(
            "主工作区当前检出分支不是默认分支 {default_branch}，请切回后再合入"
        )));
    }

    let merge_msg = format!("merge(optimizer): approve {} ({})", stored.node_key, run_id);
    let merge_out = run_git_pipeline(
        &repo_path,
        &[
            "-c",
            "user.name=CC-AGENT-Optimizer",
            "-c",
            "user.email=optimizer@cc-agent.local",
            "merge",
            "--no-ff",
            "-m",
            &merge_msg,
            &branch_name,
        ],
    )
    .await?;

    if !merge_out.status.success() {
        let conflicts_out = run_git_pipeline(&repo_path, &["diff", "--name-only", "--diff-filter=U"])
            .await
            .ok();
        let conflict_files: Vec<String> = conflicts_out
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .map(|l| l.trim().to_owned())
                    .filter(|l| !l.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let _ = run_git_pipeline(&repo_path, &["merge", "--abort"]).await;
        return Err(AppError::from_code(
            ErrorCode::DisposalMergeConflict,
            Some(host_id.to_owned()),
            None,
        )
        .with_conflict_files(conflict_files));
    }

    let sha_out = run_git_pipeline(&repo_path, &["rev-parse", "HEAD"]).await?;
    let merge_sha = String::from_utf8_lossy(&sha_out.stdout).trim().to_owned();

    if let Some(wt_path) = stored.worktree_path.as_deref() {
        cleanup_sandbox_worktree(&repo_path, Path::new(wt_path), Some(&branch_name)).await;
    } else {
        let _ = run_git_pipeline(&repo_path, &["branch", "-D", &branch_name]).await;
    }

    stored.disposition = OptimizationRunDisposition::Merged;
    stored.merge_commit_sha = Some(merge_sha);
    stored.worktree_path = None;
    stored.last_heartbeat_ms = now_ms;
    stored.completed_at_ms = Some(now_ms);
    let dto = stored_run_to_dto(&stored, redactor);

    let outcome = store
        .commit_optimization_run_event_idempotent(
            Some(cmd_id),
            client_pubkey,
            stored.clone(),
            dto.clone(),
            Some(vec![OptimizationRunDisposition::ReviewReady]),
            now_ms,
        )
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;

    match outcome {
        CommitOptimizationRunOutcome::Applied { envelope } => {
            let _ = store
                .settle_claimed_findings_for_run(
                    &stored.run_id,
                    stored.touched_paths.clone(),
                    false,
                    now_ms,
                )
                .await;
            if let Ok(nodes) = store.list_project_feature_nodes(project_id).await
                && let Some(node) = nodes.iter().find(|n| n.node_key == stored.node_key)
            {
                let landed_upd =
                    build_patch_landed_node_update(node, stored.arch_consolidation, now_ms);
                let _ = store.update_feature_node_schedule_outcome(landed_upd).await;
            }
            Ok(OptimizationPipelineOutcome::Applied {
                run: Box::new(dto),
                envelope,
            })
        }
        CommitOptimizationRunOutcome::Duplicate { result_seq } => {
            Ok(OptimizationPipelineOutcome::Duplicate { result_seq })
        }
        CommitOptimizationRunOutcome::DispositionConflict { current_disposition } => {
            Ok(OptimizationPipelineOutcome::AlreadySettled { current_disposition })
        }
    }
}

/// Discards an unmerged optimization run, removes its sandbox worktree & branch (0 residue),
/// releases claimed findings back to `open`, and optionally records negative feedback into
/// System 1 `learning_episodes` (`S-41 §三/§4.2`).
#[allow(clippy::too_many_arguments)]
pub async fn execute_discard_optimization_run<S: HostStore>(
    store: &S,
    runtime: &Arc<OptimizerPipelineRuntimeState>,
    redactor: &SecretRedactor,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    project_id: &str,
    run_id: &str,
    reason: Option<&str>,
    now_ms: i64,
) -> Result<OptimizationPipelineOutcome, AppError> {
    if let Some(result_seq) = store
        .find_dedup_seq(cmd_id)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?
    {
        return Ok(OptimizationPipelineOutcome::Duplicate { result_seq });
    }

    let _disposal_mutex = runtime.disposal_mutex_for_run(run_id, host_id)?;
    let _disposal_lock = _disposal_mutex.lock().await;
    let Some(mut stored) = store
        .get_optimization_run(run_id)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?
    else {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            Some(host_id.to_owned()),
            None,
        )
        .with_summary(format!("未找到自优化轮次 {run_id}")));
    };
    if stored.project_id != project_id {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            Some(host_id.to_owned()),
            None,
        )
        .with_summary("自优化轮次与目标项目不匹配"));
    }
    if matches!(
        stored.disposition,
        OptimizationRunDisposition::Merged
            | OptimizationRunDisposition::AutoMerged
            | OptimizationRunDisposition::Discarded
    ) {
        return Ok(OptimizationPipelineOutcome::AlreadySettled {
            current_disposition: stored.disposition,
        });
    }

    let allowed_prior = vec![
        OptimizationRunDisposition::ReviewReady,
        OptimizationRunDisposition::Preparing,
        OptimizationRunDisposition::Running,
        OptimizationRunDisposition::GateFailed,
        OptimizationRunDisposition::ReadonlyMutated,
        OptimizationRunDisposition::HealthyNoop,
    ];

    let projects = store
        .list_projects()
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    if let Some(project) = projects.into_iter().find(|p| p.project_id == project_id) {
        let repo_path = PathBuf::from(&project.repo_path);
        if let Some(wt_path) = stored.worktree_path.as_deref() {
            cleanup_sandbox_worktree(
                &repo_path,
                Path::new(wt_path),
                stored.worktree_branch.as_deref(),
            )
            .await;
        } else if let Some(branch) = stored.worktree_branch.as_deref()
            && validate_git_branch_name(branch, None).is_ok()
        {
            let _ = run_git_pipeline(&repo_path, &["branch", "-D", branch]).await;
        }
    }

    let clean_reason = reason
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| sanitize_optimizer_text(s, redactor));

    stored.disposition = OptimizationRunDisposition::Discarded;
    stored.worktree_path = None;
    if let Some(ref r) = clean_reason {
        stored.root_cause_excerpt = Some(r.clone());
    }
    stored.last_heartbeat_ms = now_ms;
    stored.completed_at_ms = Some(now_ms);
    let dto = stored_run_to_dto(&stored, redactor);

    let outcome = store
        .commit_optimization_run_event_idempotent(
            Some(cmd_id),
            client_pubkey,
            stored.clone(),
            dto.clone(),
            Some(allowed_prior),
            now_ms,
        )
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;

    match outcome {
        CommitOptimizationRunOutcome::Applied { envelope } => {
            let _ = store
                .settle_claimed_findings_for_run(&stored.run_id, vec![], false, now_ms)
                .await;
            if let Some(ref r) = clean_reason {
                let _ = ingest_learning_episode(
                    store,
                    redactor,
                    host_id,
                    Some(project_id.to_owned()),
                    None,
                    LearningEpisodeSignal::UserCorrection,
                    &format!("[System2 Discarded · {}] {r}", stored.node_key),
                    now_ms,
                )
                .await;
            }
            Ok(OptimizationPipelineOutcome::Applied {
                run: Box::new(dto),
                envelope,
            })
        }
        CommitOptimizationRunOutcome::Duplicate { result_seq } => {
            Ok(OptimizationPipelineOutcome::Duplicate { result_seq })
        }
        CommitOptimizationRunOutcome::DispositionConflict { current_disposition } => {
            Ok(OptimizationPipelineOutcome::AlreadySettled { current_disposition })
        }
    }
}

fn is_valid_git_hex_sha(sha: &str) -> bool {
    let trimmed = sha.trim();
    (7..=64).contains(&trimmed.len()) && trimmed.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Resolves an optimization run's unified diff via the 3-tier zero-loss fallback chain (`FD-9 §9.3`):
/// - **Tier 1 (`LiveWorktree`)**: live diff from an active retained sandbox worktree;
/// - **Tier 2 (`OfflineSnapshot`)**: instant `< 5 ms` read from persisted redacted `<= 256 KiB` `diff_snapshot`;
/// - **Tier 3 (`MergeCommitBackfill`)**: `git log -n 1 -m --first-parent -p <merge_commit_sha>` + SQLite cache backfill.
pub async fn get_optimization_diff<S: HostStore>(
    store: &S,
    redactor: &SecretRedactor,
    host_id: &str,
    run_id: &str,
) -> Result<OptimizationDiffResultDto, AppError> {
    let Some(run) = store
        .get_optimization_run(run_id)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?
    else {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            Some(host_id.to_owned()),
            None,
        )
        .with_summary(format!("未找到自优化轮次 {run_id}")));
    };

    // Tier 1: Live retained sandbox worktree
    if let Some(ref wt_str) = run.worktree_path {
        let wt_path = PathBuf::from(wt_str);
        if tokio::fs::try_exists(&wt_path).await.unwrap_or(false) {
            let range = run
                .base_commit_sha
                .as_deref()
                .filter(|s| is_valid_git_hex_sha(s))
                .map(|s| format!("{s}..HEAD"))
                .unwrap_or_else(|| "HEAD~1..HEAD".to_owned());
            let out = run_git_pipeline(&wt_path, &["diff", &range]).await;
            let raw = match out {
                Ok(o) if o.status.success() && !o.stdout.is_empty() => {
                    String::from_utf8_lossy(&o.stdout).into_owned()
                }
                _ => {
                    let wt_diff = run_git_pipeline(&wt_path, &["diff", "HEAD"]).await?;
                    String::from_utf8_lossy(&wt_diff.stdout).into_owned()
                }
            };
            if !raw.trim().is_empty() {
                let (unified_diff, truncated) = redact_and_cap_diff_snapshot(&raw, redactor);
                let byte_len = u32::try_from(unified_diff.len()).unwrap_or(u32::MAX);
                return Ok(OptimizationDiffResultDto {
                    run_id: run.run_id,
                    project_id: run.project_id,
                    tier: OptimizationDiffTier::LiveWorktree,
                    truncated,
                    byte_len,
                    unified_diff,
                });
            }
        }
    }

    // Tier 2: Persisted redacted offline snapshot (`<= 256 KiB`)
    if let Some(ref snap) = run.diff_snapshot
        && !snap.is_empty()
    {
        let (unified_diff, truncated) = redact_and_cap_diff_snapshot(snap, redactor);
        let byte_len = u32::try_from(unified_diff.len()).unwrap_or(u32::MAX);
        return Ok(OptimizationDiffResultDto {
            run_id: run.run_id,
            project_id: run.project_id,
            tier: OptimizationDiffTier::OfflineSnapshot,
            truncated,
            byte_len,
            unified_diff,
        });
    }

    // Tier 3: Merge commit backfill via `git log -n 1 -m --first-parent -p <merge_sha>` + cache writeback
    if let Some(ref merge_sha) = run.merge_commit_sha
        && is_valid_git_hex_sha(merge_sha)
    {
        let projects = store
            .list_projects()
            .await
            .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
        if let Some(project) = projects.into_iter().find(|p| p.project_id == run.project_id) {
            let repo_path = PathBuf::from(&project.repo_path);
            let out = run_git_pipeline(
                &repo_path,
                &["log", "-n", "1", "-m", "--first-parent", "-p", merge_sha],
            )
            .await?;
            if out.status.success() {
                let raw = String::from_utf8_lossy(&out.stdout).into_owned();
                let (unified_diff, truncated) = redact_and_cap_diff_snapshot(&raw, redactor);
                let _ = store
                    .backfill_optimization_run_diff_snapshot(&run.run_id, unified_diff.clone())
                    .await;
                let byte_len = u32::try_from(unified_diff.len()).unwrap_or(u32::MAX);
                return Ok(OptimizationDiffResultDto {
                    run_id: run.run_id,
                    project_id: run.project_id,
                    tier: OptimizationDiffTier::MergeCommitBackfill,
                    truncated,
                    byte_len,
                    unified_diff,
                });
            }
        }
    }

    Ok(OptimizationDiffResultDto {
        run_id: run.run_id,
        project_id: run.project_id,
        tier: OptimizationDiffTier::OfflineSnapshot,
        truncated: false,
        byte_len: 0,
        unified_diff: String::new(),
    })
}

/// Builds the complete project-scoped System 2 console snapshot pre-exported for `S-42` dual-viewport UI.
pub async fn build_optimization_console_snapshot<S: HostStore>(
    store: &S,
    runtime: &OptimizerPipelineRuntimeState,
    redactor: &SecretRedactor,
    host_id: &str,
    project_id: &str,
    now_ms: i64,
) -> Result<OptimizationConsoleSnapshotDto, AppError> {
    let config = store
        .get_project_optimization_config(project_id)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    let (foundation_bridge, _) =
        build_foundation_bridge_summary(store, redactor, host_id, project_id).await?;
    let feature_nodes = store
        .list_project_feature_nodes(project_id)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    let findings = store
        .list_optimization_findings(project_id, None, None)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    let stored_runs = store
        .list_optimization_runs(project_id, 32)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    let recent_runs: Vec<OptimizationRunDto> = stored_runs
        .iter()
        .map(|r| stored_run_to_dto(r, redactor))
        .collect();
    let next_candidate = select_next_optimization_node(
        store,
        redactor,
        host_id,
        project_id,
        None,
        false,
        None,
        now_ms,
    )
    .await
    .ok()
    .flatten();

    Ok(OptimizationConsoleSnapshotDto {
        project_id: project_id.to_owned(),
        config,
        foundation_bridge,
        feature_nodes,
        findings,
        recent_runs,
        next_candidate,
        run_in_flight: runtime.is_project_in_flight(project_id),
    })
}
