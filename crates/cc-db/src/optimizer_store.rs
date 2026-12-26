//! System 2 Multi-Project Self-Optimization SQLite SSoT persistence helpers (`S-40` / `FD-9`).
//!
//! Runs strictly inside `SqliteHostStore`'s single-writer actor transactions (`tx.savepoint()`)
//! and read-only snapshot pool. Zero synchronous FTS5 triggers on `event_log` (`CS-10`).

use crate::error::{DbError, map_rusqlite_error};
use crate::memory_store::compute_semantic_similarity;
use cc_protocol::{
    DomainEvent, EventEnvelope, FeatureMicroSpecCardDto, OPTIMIZER_FINDING_JACCARD_THRESHOLD,
    OPTIMIZER_MAX_TREE_LEVEL, OPTIMIZER_POISON_PILL_ATTEMPTS, OptimizationFindingDto,
    OptimizationFindingSeverity, OptimizationFindingSource, OptimizationFindingStatus,
    OptimizationRole, OptimizationRunDisposition, OptimizationRunDto, OptimizationSurfaceKind,
    ProjectFeatureNodeDto, ProjectOptimizationConfigDto, RemoteBaselineState,
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

/// Outcome of idempotent `InitOptimizationFeatureTree` (`S-40`).
#[derive(Debug, Clone, PartialEq)]
pub enum ReplaceFeatureTreeOutcome {
    Applied {
        nodes: Vec<ProjectFeatureNodeDto>,
        envelope: Box<EventEnvelope>,
    },
    Duplicate {
        result_seq: u64,
    },
}

/// Outcome of idempotent `UpdateOptimizationConfig` (`S-40`).
#[derive(Debug, Clone, PartialEq)]
pub enum UpdateOptimizationConfigOutcome {
    Applied {
        config: Box<ProjectOptimizationConfigDto>,
        envelope: Box<EventEnvelope>,
    },
    Duplicate {
        result_seq: u64,
    },
}

/// Outcome of idempotent `SubmitOptimizationFeedback` / broad-scan finding upsert (`S-40`).
#[derive(Debug, Clone, PartialEq)]
pub enum UpsertOptimizationFindingOutcome {
    Applied {
        finding: Box<OptimizationFindingDto>,
        deduplicated: bool,
        envelope: Box<EventEnvelope>,
    },
    Duplicate {
        result_seq: u64,
    },
}

/// Outcome of settling claimed findings for an optimization run (`FD-9 §9.2`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettleFindingsOutcome {
    pub resolved_ids: Vec<String>,
    pub released_ids: Vec<String>,
    pub poison_pilled_ids: Vec<String>,
}

/// Outcome of atomically persisting a `project_optimization_runs` transition + `OptimizationRunUpdated` event (`S-41`).
#[derive(Debug, Clone, PartialEq)]
pub enum CommitOptimizationRunOutcome {
    Applied {
        envelope: Box<EventEnvelope>,
    },
    Duplicate {
        result_seq: u64,
    },
    DispositionConflict {
        current_disposition: OptimizationRunDisposition,
    },
}

/// Persisted row model for `project_optimization_runs` (used by `S-40` anti-collision & `S-41` 6-role pipeline).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredOptimizationRunRecord {
    pub run_id: String,
    pub project_id: String,
    pub node_key: String,
    pub parent_l2_key: Option<String>,
    pub parent_l1_key: Option<String>,
    pub surface_kind: OptimizationSurfaceKind,
    pub arch_consolidation: bool,
    pub baseline_state: RemoteBaselineState,
    pub base_commit_sha: Option<String>,
    pub worktree_branch: Option<String>,
    pub worktree_path: Option<String>,
    pub disposition: OptimizationRunDisposition,
    pub current_role: Option<OptimizationRole>,
    pub rework_round: u8,
    pub claimed_finding_ids: Vec<String>,
    pub touched_paths: Vec<String>,
    pub role_receipts_json: String,
    pub gate_eval_json: Option<String>,
    pub diff_snapshot: Option<String>,
    pub merge_commit_sha: Option<String>,
    pub pending_approval_id: Option<String>,
    pub root_cause_excerpt: Option<String>,
    pub last_heartbeat_ms: i64,
    pub started_at_ms: i64,
    pub completed_at_ms: Option<i64>,
}

/// Schedule state update applied to an L3 node after an optimization run settles (`FD-9 §9.2`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeatureNodeScheduleOutcomeUpdate {
    pub project_id: String,
    pub node_key: String,
    pub increment_coverage_runs: bool,
    pub consecutive_local_patches: u32,
    pub consecutive_gate_failures: u32,
    pub failure_blacklist: Vec<String>,
    pub healthy_cooldown_until_ms: Option<i64>,
    pub failure_cooldown_until_ms: Option<i64>,
    pub last_run_at_ms: i64,
    pub updated_at_ms: i64,
}

fn surface_kind_str(s: OptimizationSurfaceKind) -> &'static str {
    match s {
        OptimizationSurfaceKind::UiUx => "ui_ux",
        OptimizationSurfaceKind::BackendState => "backend_state",
        OptimizationSurfaceKind::HostRuntime => "host_runtime",
    }
}

fn parse_surface_kind(s: &str) -> OptimizationSurfaceKind {
    match s {
        "ui_ux" => OptimizationSurfaceKind::UiUx,
        "host_runtime" => OptimizationSurfaceKind::HostRuntime,
        _ => OptimizationSurfaceKind::BackendState,
    }
}

fn baseline_state_str(s: RemoteBaselineState) -> &'static str {
    match s {
        RemoteBaselineState::Synced => "synced",
        RemoteBaselineState::FastForwarded => "fast_forwarded",
        RemoteBaselineState::BranchedFromOrigin => "branched_from_origin",
        RemoteBaselineState::LocalAhead => "local_ahead",
        RemoteBaselineState::Diverged => "diverged",
    }
}

fn parse_baseline_state(s: &str) -> RemoteBaselineState {
    match s {
        "fast_forwarded" => RemoteBaselineState::FastForwarded,
        "branched_from_origin" => RemoteBaselineState::BranchedFromOrigin,
        "local_ahead" => RemoteBaselineState::LocalAhead,
        "diverged" => RemoteBaselineState::Diverged,
        _ => RemoteBaselineState::Synced,
    }
}

fn finding_status_str(s: OptimizationFindingStatus) -> &'static str {
    match s {
        OptimizationFindingStatus::Open => "open",
        OptimizationFindingStatus::Claimed => "claimed",
        OptimizationFindingStatus::Resolved => "resolved",
        OptimizationFindingStatus::SkippedPoisonPill => "skipped_poison_pill",
    }
}

fn parse_finding_status(s: &str) -> OptimizationFindingStatus {
    match s {
        "claimed" => OptimizationFindingStatus::Claimed,
        "resolved" => OptimizationFindingStatus::Resolved,
        "skipped_poison_pill" => OptimizationFindingStatus::SkippedPoisonPill,
        _ => OptimizationFindingStatus::Open,
    }
}

fn severity_str(s: OptimizationFindingSeverity) -> &'static str {
    match s {
        OptimizationFindingSeverity::Low => "low",
        OptimizationFindingSeverity::Medium => "medium",
        OptimizationFindingSeverity::High => "high",
    }
}

fn parse_severity(s: &str) -> OptimizationFindingSeverity {
    match s {
        "high" => OptimizationFindingSeverity::High,
        "medium" => OptimizationFindingSeverity::Medium,
        _ => OptimizationFindingSeverity::Low,
    }
}

fn source_str(s: OptimizationFindingSource) -> &'static str {
    match s {
        OptimizationFindingSource::BroadScan => "broad_scan",
        OptimizationFindingSource::UserFeedback => "user_feedback",
        OptimizationFindingSource::DeferredOrthogonal => "deferred_orthogonal",
    }
}

fn parse_source(s: &str) -> OptimizationFindingSource {
    match s {
        "user_feedback" => OptimizationFindingSource::UserFeedback,
        "deferred_orthogonal" => OptimizationFindingSource::DeferredOrthogonal,
        _ => OptimizationFindingSource::BroadScan,
    }
}

fn disposition_str(d: OptimizationRunDisposition) -> &'static str {
    match d {
        OptimizationRunDisposition::Preparing => "preparing",
        OptimizationRunDisposition::Running => "running",
        OptimizationRunDisposition::HealthyNoop => "healthy_noop",
        OptimizationRunDisposition::AutoMerged => "auto_merged",
        OptimizationRunDisposition::ReviewReady => "review_ready",
        OptimizationRunDisposition::Merged => "merged",
        OptimizationRunDisposition::Discarded => "discarded",
        OptimizationRunDisposition::GateFailed => "gate_failed",
        OptimizationRunDisposition::ReadonlyMutated => "readonly_mutated",
    }
}

fn parse_disposition(s: &str) -> OptimizationRunDisposition {
    match s {
        "preparing" => OptimizationRunDisposition::Preparing,
        "running" => OptimizationRunDisposition::Running,
        "healthy_noop" => OptimizationRunDisposition::HealthyNoop,
        "auto_merged" => OptimizationRunDisposition::AutoMerged,
        "review_ready" => OptimizationRunDisposition::ReviewReady,
        "merged" => OptimizationRunDisposition::Merged,
        "discarded" => OptimizationRunDisposition::Discarded,
        "gate_failed" => OptimizationRunDisposition::GateFailed,
        "readonly_mutated" => OptimizationRunDisposition::ReadonlyMutated,
        _ => OptimizationRunDisposition::Preparing,
    }
}

fn role_str(r: OptimizationRole) -> &'static str {
    match r {
        OptimizationRole::Scanner => "scanner",
        OptimizationRole::Architect => "architect",
        OptimizationRole::Implementer => "implementer",
        OptimizationRole::Reviewer => "reviewer",
        OptimizationRole::Tester => "tester",
        OptimizationRole::Evolver => "evolver",
    }
}

fn parse_role(s: &str) -> Option<OptimizationRole> {
    match s {
        "scanner" => Some(OptimizationRole::Scanner),
        "architect" => Some(OptimizationRole::Architect),
        "implementer" => Some(OptimizationRole::Implementer),
        "reviewer" => Some(OptimizationRole::Reviewer),
        "tester" => Some(OptimizationRole::Tester),
        "evolver" => Some(OptimizationRole::Evolver),
        _ => None,
    }
}

fn append_opt_event_sp(
    sp: &Connection,
    host_id: &str,
    project_id: Option<&str>,
    causality_cmd_id: Option<Uuid>,
    ts_ms: i64,
    event: DomainEvent,
) -> Result<EventEnvelope, DbError> {
    let kind = event.kind_name();
    let payload_rmp = rmp_serde::to_vec_named(&event)
        .map_err(|e| DbError::WriteFailed(format!("serialize opt event: {e}")))?;
    let searchable_text = event.searchable_text();
    sp.execute(
        "INSERT INTO event_log(project_id, task_id, session_id, ts_ms, kind, causality_cmd_id, payload_rmp, searchable_text)
         VALUES (?1, NULL, NULL, ?2, ?3, ?4, ?5, ?6)",
        params![
            project_id,
            ts_ms,
            kind,
            causality_cmd_id.map(|u| u.to_string()),
            payload_rmp,
            searchable_text,
        ],
    )
    .map_err(map_rusqlite_error)?;
    let event_seq = u64::try_from(sp.last_insert_rowid()).unwrap_or(0);
    sp.execute(
        "UPDATE host_meta SET last_event_seq = MAX(last_event_seq, ?1), updated_at_ms = ?2 WHERE host_id = ?3",
        params![event_seq as i64, ts_ms, host_id],
    )
    .map_err(map_rusqlite_error)?;
    Ok(EventEnvelope {
        host_id: host_id.to_owned(),
        event_seq,
        project_id: project_id.map(str::to_owned),
        task_id: None,
        session_id: None,
        ts_ms,
        causality_cmd_id,
        event,
    })
}

fn check_cmd_dedup_sp(conn: &Connection, cmd_id: Uuid) -> Result<Option<u64>, DbError> {
    let existing: Option<Option<i64>> = conn
        .query_row(
            "SELECT result_seq FROM cmd_dedup_log WHERE client_cmd_id = ?1",
            params![cmd_id.to_string()],
            |r| r.get(0),
        )
        .optional()
        .map_err(map_rusqlite_error)?;
    Ok(existing.map(|seq| seq.and_then(|v| u64::try_from(v).ok()).unwrap_or(0)))
}

fn record_cmd_dedup_sp(
    sp: &Connection,
    cmd_id: Uuid,
    client_pubkey: &str,
    result_seq: u64,
    ts_ms: i64,
) -> Result<(), DbError> {
    sp.execute(
        "INSERT INTO cmd_dedup_log(client_cmd_id, client_pubkey_hex, result_seq, applied_at_ms)
         VALUES (?1, ?2, ?3, ?4)",
        params![cmd_id.to_string(), client_pubkey, result_seq as i64, ts_ms],
    )
    .map_err(map_rusqlite_error)?;
    Ok(())
}

/// Validates hard-capped 3-level Feature Tree invariants (`1 <= level <= 3`, valid parent chain, `FD-9 §9.1`).
pub fn validate_feature_tree_nodes(
    project_id: &str,
    nodes: &[ProjectFeatureNodeDto],
) -> Result<(), DbError> {
    if nodes.is_empty() {
        return Err(DbError::InvalidArgument(
            "feature tree must contain at least one L1->L2->L3 node".into(),
        ));
    }
    let mut level_by_key: HashMap<&str, u8> = HashMap::with_capacity(nodes.len());
    for n in nodes {
        if n.project_id != project_id {
            return Err(DbError::InvalidArgument(format!(
                "feature node '{}' project_id '{}' does not match '{}'",
                n.node_key, n.project_id, project_id
            )));
        }
        if n.node_key.trim().is_empty() {
            return Err(DbError::InvalidArgument(
                "feature node_key must not be empty".into(),
            ));
        }
        if n.level == 0 || n.level > OPTIMIZER_MAX_TREE_LEVEL {
            return Err(DbError::InvalidArgument(format!(
                "feature node '{}' violates hard 3-level cap (level={})",
                n.node_key, n.level
            )));
        }
        if level_by_key.insert(n.node_key.as_str(), n.level).is_some() {
            return Err(DbError::InvalidArgument(format!(
                "duplicate feature node_key '{}'",
                n.node_key
            )));
        }
        if n.level != 2 && !n.micro_specs.is_empty() {
            return Err(DbError::InvalidArgument(format!(
                "L{} node '{}' must not carry batched micro-specs (only L2 modules anchor micro_specs)",
                n.level, n.node_key
            )));
        }
        if n.level == 2 && n.micro_specs.len() > 4 {
            return Err(DbError::InvalidArgument(format!(
                "L2 node '{}' exceeds batched micro-spec cap of 4 (got {})",
                n.node_key,
                n.micro_specs.len()
            )));
        }
        for card in &n.micro_specs {
            for cmd in &card.fast_verify_commands {
                let lower = cmd.to_ascii_lowercase();
                if lower.contains("playwright") || lower.contains("test:e2e") {
                    return Err(DbError::InvalidArgument(format!(
                        "micro-spec '{}' forbids slow Playwright E2E verify command '{}'",
                        card.card_id, cmd
                    )));
                }
            }
        }
    }

    for n in nodes {
        match n.level {
            1 => {
                if n.parent_key.is_some() {
                    return Err(DbError::InvalidArgument(format!(
                        "L1 node '{}' must not have a parent_key",
                        n.node_key
                    )));
                }
            }
            2 | 3 => {
                let Some(ref pk) = n.parent_key else {
                    return Err(DbError::InvalidArgument(format!(
                        "L{} node '{}' requires a parent_key",
                        n.level, n.node_key
                    )));
                };
                match level_by_key.get(pk.as_str()).copied() {
                    Some(parent_lvl) if parent_lvl == n.level - 1 => {}
                    other => {
                        return Err(DbError::InvalidArgument(format!(
                            "L{} node '{}' parent '{}' must be L{} (found {:?})",
                            n.level,
                            n.node_key,
                            pk,
                            n.level - 1,
                            other
                        )));
                    }
                }
            }
            _ => unreachable!("level bounds checked above"),
        }
    }
    Ok(())
}

/// Atomically replaces a project's 3-level Feature Tree inside a savepoint (`S-40 §三/§五`).
/// Preserves existing schedule/cooldown counters for matching `node_key`s on re-init.
#[allow(clippy::too_many_arguments)]
pub(crate) fn replace_project_feature_tree_idempotent_tx(
    tx: &mut Transaction<'_>,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    project_id: &str,
    mut nodes: Vec<ProjectFeatureNodeDto>,
    ts_ms: i64,
) -> Result<ReplaceFeatureTreeOutcome, DbError> {
    if let Some(result_seq) = check_cmd_dedup_sp(tx, cmd_id)? {
        return Ok(ReplaceFeatureTreeOutcome::Duplicate { result_seq });
    }
    validate_feature_tree_nodes(project_id, &nodes)?;

    let proj_exists: bool = tx
        .query_row(
            "SELECT 1 FROM projects WHERE project_id = ?1",
            params![project_id],
            |_| Ok(true),
        )
        .optional()
        .map_err(map_rusqlite_error)?
        .unwrap_or(false);
    if !proj_exists {
        return Err(DbError::InvalidArgument(format!(
            "project '{project_id}' not found"
        )));
    }

    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let existing = list_project_feature_nodes_conn(&sp, project_id)?;
    let existing_by_key: HashMap<String, ProjectFeatureNodeDto> = existing
        .into_iter()
        .map(|n| (n.node_key.clone(), n))
        .collect();

    sp.execute(
        "DELETE FROM project_feature_nodes WHERE project_id = ?1",
        params![project_id],
    )
    .map_err(map_rusqlite_error)?;

    for node in &mut nodes {
        if let Some(prev) = existing_by_key.get(&node.node_key) {
            node.coverage_runs = prev.coverage_runs;
            node.consecutive_local_patches = prev.consecutive_local_patches;
            node.consecutive_gate_failures = prev.consecutive_gate_failures;
            node.failure_blacklist = prev.failure_blacklist.clone();
            node.healthy_cooldown_until_ms = prev.healthy_cooldown_until_ms;
            node.failure_cooldown_until_ms = prev.failure_cooldown_until_ms;
            node.last_run_at_ms = prev.last_run_at_ms;
        }
        node.updated_at_ms = ts_ms;
        let allowed_json = serde_json::to_string(&node.allowed_paths)
            .map_err(|e| DbError::WriteFailed(e.to_string()))?;
        let specs_json = serde_json::to_string(&node.micro_specs)
            .map_err(|e| DbError::WriteFailed(e.to_string()))?;
        let blacklist_json = serde_json::to_string(&node.failure_blacklist)
            .map_err(|e| DbError::WriteFailed(e.to_string()))?;
        sp.execute(
            "INSERT INTO project_feature_nodes(
                project_id, node_key, parent_key, level, title, summary, surface_kind,
                allowed_paths_json, micro_specs_json, coverage_runs, consecutive_local_patches,
                consecutive_gate_failures, failure_blacklist_json, healthy_cooldown_until_ms,
                failure_cooldown_until_ms, last_run_at_ms, updated_at_ms
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
            params![
                node.project_id,
                node.node_key,
                node.parent_key,
                i64::from(node.level),
                node.title,
                node.summary,
                surface_kind_str(node.surface_kind),
                allowed_json,
                specs_json,
                i64::from(node.coverage_runs),
                i64::from(node.consecutive_local_patches),
                i64::from(node.consecutive_gate_failures),
                blacklist_json,
                node.healthy_cooldown_until_ms,
                node.failure_cooldown_until_ms,
                node.last_run_at_ms,
                node.updated_at_ms,
            ],
        )
        .map_err(map_rusqlite_error)?;
    }

    let node_count = u32::try_from(nodes.len()).unwrap_or(u32::MAX);
    let envelope = append_opt_event_sp(
        &sp,
        host_id,
        Some(project_id),
        Some(cmd_id),
        ts_ms,
        DomainEvent::OptimizationFeatureTreeUpdated {
            project_id: project_id.to_owned(),
            node_count,
        },
    )?;
    record_cmd_dedup_sp(&sp, cmd_id, client_pubkey, envelope.event_seq, ts_ms)?;
    sp.commit().map_err(map_rusqlite_error)?;

    Ok(ReplaceFeatureTreeOutcome::Applied {
        nodes,
        envelope: Box::new(envelope),
    })
}

pub(crate) fn list_project_feature_nodes_conn(
    conn: &Connection,
    project_id: &str,
) -> Result<Vec<ProjectFeatureNodeDto>, DbError> {
    let mut stmt = conn
        .prepare_cached(
            "SELECT project_id, node_key, parent_key, level, title, summary, surface_kind,
                    allowed_paths_json, micro_specs_json, coverage_runs, consecutive_local_patches,
                    consecutive_gate_failures, failure_blacklist_json, healthy_cooldown_until_ms,
                    failure_cooldown_until_ms, last_run_at_ms, updated_at_ms
             FROM project_feature_nodes
             WHERE project_id = ?1
             ORDER BY level ASC, node_key ASC",
        )
        .map_err(map_rusqlite_error)?;
    let rows = stmt
        .query_map(params![project_id], |r| {
            let level_i64: i64 = r.get(3)?;
            let surface_s: String = r.get(6)?;
            let allowed_raw: String = r.get(7)?;
            let specs_raw: String = r.get(8)?;
            let coverage_i64: i64 = r.get(9)?;
            let patches_i64: i64 = r.get(10)?;
            let fails_i64: i64 = r.get(11)?;
            let blacklist_raw: String = r.get(12)?;
            Ok(ProjectFeatureNodeDto {
                project_id: r.get(0)?,
                node_key: r.get(1)?,
                parent_key: r.get(2)?,
                level: u8::try_from(level_i64).unwrap_or(1),
                title: r.get(4)?,
                summary: r.get(5)?,
                surface_kind: parse_surface_kind(&surface_s),
                allowed_paths: serde_json::from_str::<Vec<String>>(&allowed_raw)
                    .unwrap_or_default(),
                micro_specs: serde_json::from_str::<Vec<FeatureMicroSpecCardDto>>(&specs_raw)
                    .unwrap_or_default(),
                coverage_runs: u32::try_from(coverage_i64.max(0)).unwrap_or(0),
                consecutive_local_patches: u32::try_from(patches_i64.max(0)).unwrap_or(0),
                consecutive_gate_failures: u32::try_from(fails_i64.max(0)).unwrap_or(0),
                failure_blacklist: serde_json::from_str::<Vec<String>>(&blacklist_raw)
                    .unwrap_or_default(),
                healthy_cooldown_until_ms: r.get(13)?,
                failure_cooldown_until_ms: r.get(14)?,
                last_run_at_ms: r.get(15)?,
                updated_at_ms: r.get(16)?,
            })
        })
        .map_err(map_rusqlite_error)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(map_rusqlite_error)?);
    }
    Ok(out)
}

pub(crate) fn update_feature_node_schedule_outcome_tx(
    tx: &mut Transaction<'_>,
    upd: &FeatureNodeScheduleOutcomeUpdate,
) -> Result<(), DbError> {
    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let blacklist_json = serde_json::to_string(&upd.failure_blacklist)
        .map_err(|e| DbError::WriteFailed(e.to_string()))?;
    let inc = if upd.increment_coverage_runs { 1i64 } else { 0i64 };
    let changed = sp
        .execute(
            "UPDATE project_feature_nodes
             SET coverage_runs = coverage_runs + ?1,
                 consecutive_local_patches = ?2,
                 consecutive_gate_failures = ?3,
                 failure_blacklist_json = ?4,
                 healthy_cooldown_until_ms = ?5,
                 failure_cooldown_until_ms = ?6,
                 last_run_at_ms = ?7,
                 updated_at_ms = ?8
             WHERE project_id = ?9 AND node_key = ?10",
            params![
                inc,
                i64::from(upd.consecutive_local_patches),
                i64::from(upd.consecutive_gate_failures),
                blacklist_json,
                upd.healthy_cooldown_until_ms,
                upd.failure_cooldown_until_ms,
                upd.last_run_at_ms,
                upd.updated_at_ms,
                upd.project_id,
                upd.node_key,
            ],
        )
        .map_err(map_rusqlite_error)?;
    if changed == 0 {
        return Err(DbError::InvalidArgument(format!(
            "feature node '{}:{}' not found",
            upd.project_id, upd.node_key
        )));
    }
    sp.commit().map_err(map_rusqlite_error)?;
    Ok(())
}

pub(crate) fn get_project_optimization_config_conn(
    conn: &Connection,
    project_id: &str,
) -> Result<ProjectOptimizationConfigDto, DbError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT config_json FROM project_optimization_configs WHERE project_id = ?1",
            params![project_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(map_rusqlite_error)?;
    match raw {
        Some(json) => serde_json::from_str::<ProjectOptimizationConfigDto>(&json)
            .map_err(|e| DbError::WriteFailed(format!("parse optimization config: {e}"))),
        None => Ok(ProjectOptimizationConfigDto::default_for_project(project_id)),
    }
}

pub(crate) fn update_project_optimization_config_idempotent_tx(
    tx: &mut Transaction<'_>,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    mut config: ProjectOptimizationConfigDto,
    ts_ms: i64,
) -> Result<UpdateOptimizationConfigOutcome, DbError> {
    if let Some(result_seq) = check_cmd_dedup_sp(tx, cmd_id)? {
        return Ok(UpdateOptimizationConfigOutcome::Duplicate { result_seq });
    }
    let proj_exists: bool = tx
        .query_row(
            "SELECT 1 FROM projects WHERE project_id = ?1",
            params![config.project_id],
            |_| Ok(true),
        )
        .optional()
        .map_err(map_rusqlite_error)?
        .unwrap_or(false);
    if !proj_exists {
        return Err(DbError::InvalidArgument(format!(
            "project '{}' not found",
            config.project_id
        )));
    }
    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    config.updated_at_ms = ts_ms;
    let json = serde_json::to_string(&config)
        .map_err(|e| DbError::WriteFailed(format!("serialize optimization config: {e}")))?;
    sp.execute(
        "INSERT INTO project_optimization_configs(project_id, config_json, updated_at_ms)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(project_id) DO UPDATE
         SET config_json = excluded.config_json, updated_at_ms = excluded.updated_at_ms",
        params![config.project_id, json, ts_ms],
    )
    .map_err(map_rusqlite_error)?;

    let project_id_ref = config.project_id.clone();
    let envelope = append_opt_event_sp(
        &sp,
        host_id,
        Some(&project_id_ref),
        Some(cmd_id),
        ts_ms,
        DomainEvent::OptimizationConfigUpdated {
            config: Box::new(config.clone()),
        },
    )?;
    record_cmd_dedup_sp(&sp, cmd_id, client_pubkey, envelope.event_seq, ts_ms)?;
    sp.commit().map_err(map_rusqlite_error)?;

    Ok(UpdateOptimizationConfigOutcome::Applied {
        config: Box::new(config),
        envelope: Box::new(envelope),
    })
}

/// Atomically inserts or deduplicates a System 2 Findings Backlog item (`FD-9 §9.2`):
/// matches existing `open`/`claimed` findings on `(project_id, fingerprint)` OR same
/// `(project_id, file_path)` with token+bigram Jaccard `>= 0.62`, merging higher severity and evidence.
pub(crate) fn upsert_optimization_finding_idempotent_tx(
    tx: &mut Transaction<'_>,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    mut incoming: OptimizationFindingDto,
    ts_ms: i64,
) -> Result<UpsertOptimizationFindingOutcome, DbError> {
    if let Some(result_seq) = check_cmd_dedup_sp(tx, cmd_id)? {
        return Ok(UpsertOptimizationFindingOutcome::Duplicate { result_seq });
    }
    let proj_exists: bool = tx
        .query_row(
            "SELECT 1 FROM projects WHERE project_id = ?1",
            params![incoming.project_id],
            |_| Ok(true),
        )
        .optional()
        .map_err(map_rusqlite_error)?
        .unwrap_or(false);
    if !proj_exists {
        return Err(DbError::InvalidArgument(format!(
            "project '{}' not found",
            incoming.project_id
        )));
    }

    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let candidates = list_active_findings_for_dedup_conn(
        &sp,
        &incoming.project_id,
        &incoming.file_path,
        &incoming.fingerprint,
    )?;
    let incoming_text = format!("{} {}", incoming.title, incoming.evidence);

    let matched = candidates.into_iter().find(|existing| {
        if !incoming.fingerprint.trim().is_empty() && existing.fingerprint == incoming.fingerprint {
            return true;
        }
        if existing.file_path != incoming.file_path {
            return false;
        }
        let existing_text = format!("{} {}", existing.title, existing.evidence);
        let sim_combined = compute_semantic_similarity(&existing_text, &incoming_text);
        let sim_title = compute_semantic_similarity(&existing.title, &incoming.title);
        sim_combined.max(sim_title) >= OPTIMIZER_FINDING_JACCARD_THRESHOLD
    });

    let (final_finding, deduplicated) = if let Some(mut existing) = matched {
        if incoming.severity > existing.severity {
            existing.severity = incoming.severity;
        }
        if !incoming.evidence.trim().is_empty()
            && !existing.evidence.contains(incoming.evidence.trim())
        {
            let combined = format!("{}\n{}", existing.evidence.trim(), incoming.evidence.trim());
            existing.evidence = combined.chars().take(2048).collect();
        }
        if existing.attempt_count >= OPTIMIZER_POISON_PILL_ATTEMPTS {
            existing.status = OptimizationFindingStatus::SkippedPoisonPill;
        }
        existing.updated_at_ms = ts_ms;
        sp.execute(
            "UPDATE project_optimization_findings
             SET severity = ?1, evidence = ?2, status = ?3, updated_at_ms = ?4
             WHERE finding_id = ?5",
            params![
                severity_str(existing.severity),
                existing.evidence,
                finding_status_str(existing.status),
                existing.updated_at_ms,
                existing.finding_id,
            ],
        )
        .map_err(map_rusqlite_error)?;
        (existing, true)
    } else {
        if incoming.finding_id.trim().is_empty() {
            incoming.finding_id = format!("find-{}", Uuid::now_v7());
        }
        if incoming.attempt_count >= OPTIMIZER_POISON_PILL_ATTEMPTS {
            incoming.status = OptimizationFindingStatus::SkippedPoisonPill;
        }
        if incoming.created_at_ms <= 0 {
            incoming.created_at_ms = ts_ms;
        }
        incoming.updated_at_ms = ts_ms;
        sp.execute(
            "INSERT INTO project_optimization_findings(
                finding_id, project_id, node_key, file_path, fingerprint, severity, source,
                title, evidence, status, claimed_by_run_id, attempt_count, created_at_ms, updated_at_ms
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                incoming.finding_id,
                incoming.project_id,
                incoming.node_key,
                incoming.file_path,
                incoming.fingerprint,
                severity_str(incoming.severity),
                source_str(incoming.source),
                incoming.title,
                incoming.evidence,
                finding_status_str(incoming.status),
                incoming.claimed_by_run_id,
                i64::from(incoming.attempt_count),
                incoming.created_at_ms,
                incoming.updated_at_ms,
            ],
        )
        .map_err(map_rusqlite_error)?;
        (incoming, false)
    };

    let proj_id = final_finding.project_id.clone();
    let envelope = append_opt_event_sp(
        &sp,
        host_id,
        Some(&proj_id),
        Some(cmd_id),
        ts_ms,
        DomainEvent::OptimizationFindingUpserted {
            finding: Box::new(final_finding.clone()),
            deduplicated,
        },
    )?;
    record_cmd_dedup_sp(&sp, cmd_id, client_pubkey, envelope.event_seq, ts_ms)?;
    sp.commit().map_err(map_rusqlite_error)?;

    Ok(UpsertOptimizationFindingOutcome::Applied {
        finding: Box::new(final_finding),
        deduplicated,
        envelope: Box::new(envelope),
    })
}

fn parse_finding_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<OptimizationFindingDto> {
    let sev_s: String = r.get(5)?;
    let src_s: String = r.get(6)?;
    let status_s: String = r.get(9)?;
    let attempt_i64: i64 = r.get(11)?;
    Ok(OptimizationFindingDto {
        finding_id: r.get(0)?,
        project_id: r.get(1)?,
        node_key: r.get(2)?,
        file_path: r.get(3)?,
        fingerprint: r.get(4)?,
        severity: parse_severity(&sev_s),
        source: parse_source(&src_s),
        title: r.get(7)?,
        evidence: r.get(8)?,
        status: parse_finding_status(&status_s),
        claimed_by_run_id: r.get(10)?,
        attempt_count: u32::try_from(attempt_i64.max(0)).unwrap_or(0),
        created_at_ms: r.get(12)?,
        updated_at_ms: r.get(13)?,
    })
}

fn list_active_findings_for_dedup_conn(
    conn: &Connection,
    project_id: &str,
    file_path: &str,
    fingerprint: &str,
) -> Result<Vec<OptimizationFindingDto>, DbError> {
    let mut stmt = conn
        .prepare_cached(
            "SELECT finding_id, project_id, node_key, file_path, fingerprint, severity, source,
                    title, evidence, status, claimed_by_run_id, attempt_count, created_at_ms, updated_at_ms
             FROM project_optimization_findings
             WHERE project_id = ?1
               AND status IN ('open', 'claimed', 'skipped_poison_pill')
               AND (file_path = ?2 OR (?3 != '' AND fingerprint = ?3))",
        )
        .map_err(map_rusqlite_error)?;
    let rows = stmt
        .query_map(params![project_id, file_path, fingerprint], parse_finding_row)
        .map_err(map_rusqlite_error)?;
    let mut out = Vec::new();
    for row in rows {
        let item = row.map_err(map_rusqlite_error)?;
        out.push(item);
    }
    Ok(out)
}

pub(crate) fn list_optimization_findings_conn(
    conn: &Connection,
    project_id: &str,
    status: Option<OptimizationFindingStatus>,
    node_key: Option<&str>,
) -> Result<Vec<OptimizationFindingDto>, DbError> {
    let mut sql = String::from(
        "SELECT finding_id, project_id, node_key, file_path, fingerprint, severity, source,
                title, evidence, status, claimed_by_run_id, attempt_count, created_at_ms, updated_at_ms
         FROM project_optimization_findings
         WHERE project_id = ?1",
    );
    if status.is_some() {
        sql.push_str(" AND status = ?2");
    }
    if node_key.is_some() {
        let idx = if status.is_some() { 3 } else { 2 };
        sql.push_str(&format!(" AND node_key = ?{idx}"));
    }
    sql.push_str(" ORDER BY CASE severity WHEN 'high' THEN 0 WHEN 'medium' THEN 1 ELSE 2 END ASC, created_at_ms ASC");

    let mut stmt = conn.prepare(&sql).map_err(map_rusqlite_error)?;
    let mut out = Vec::new();
    match (status, node_key) {
        (Some(st), Some(nk)) => {
            let rows = stmt
                .query_map(params![project_id, finding_status_str(st), nk], parse_finding_row)
                .map_err(map_rusqlite_error)?;
            for row in rows {
                out.push(row.map_err(map_rusqlite_error)?);
            }
        }
        (Some(st), None) => {
            let rows = stmt
                .query_map(params![project_id, finding_status_str(st)], parse_finding_row)
                .map_err(map_rusqlite_error)?;
            for row in rows {
                out.push(row.map_err(map_rusqlite_error)?);
            }
        }
        (None, Some(nk)) => {
            let rows = stmt
                .query_map(params![project_id, nk], parse_finding_row)
                .map_err(map_rusqlite_error)?;
            for row in rows {
                out.push(row.map_err(map_rusqlite_error)?);
            }
        }
        (None, None) => {
            let rows = stmt
                .query_map(params![project_id], parse_finding_row)
                .map_err(map_rusqlite_error)?;
            for row in rows {
                out.push(row.map_err(map_rusqlite_error)?);
            }
        }
    }
    Ok(out)
}

/// Atomically claims open non-poison-pill findings (`attempt_count < 3`) scoped to `node_key` (`FD-9 §9.2`).
pub(crate) fn claim_findings_for_node_tx(
    tx: &mut Transaction<'_>,
    project_id: &str,
    node_key: &str,
    run_id: &str,
    limit: usize,
    ts_ms: i64,
) -> Result<Vec<OptimizationFindingDto>, DbError> {
    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let mut candidates =
        list_optimization_findings_conn(&sp, project_id, Some(OptimizationFindingStatus::Open), Some(node_key))?;
    let mut claimed = Vec::new();
    for mut item in candidates.drain(..) {
        if item.attempt_count >= OPTIMIZER_POISON_PILL_ATTEMPTS {
            sp.execute(
                "UPDATE project_optimization_findings
                 SET status = 'skipped_poison_pill', updated_at_ms = ?1
                 WHERE finding_id = ?2",
                params![ts_ms, item.finding_id],
            )
            .map_err(map_rusqlite_error)?;
            continue;
        }
        if claimed.len() >= limit {
            break;
        }
        item.status = OptimizationFindingStatus::Claimed;
        item.claimed_by_run_id = Some(run_id.to_owned());
        item.updated_at_ms = ts_ms;
        sp.execute(
            "UPDATE project_optimization_findings
             SET status = 'claimed', claimed_by_run_id = ?1, updated_at_ms = ?2
             WHERE finding_id = ?3 AND status = 'open'",
            params![run_id, ts_ms, item.finding_id],
        )
        .map_err(map_rusqlite_error)?;
        claimed.push(item);
    }
    sp.commit().map_err(map_rusqlite_error)?;
    Ok(claimed)
}

/// Settles claimed findings for a finished run (`FD-9 §9.2`):
/// - On merge/success (`failed_increment_attempt == false`): ONLY findings whose `file_path`
///   intersects `touched_paths` are closed as `resolved`; all untouched findings are released back to `open`.
/// - On gate failure / discard (`failed_increment_attempt == true`): increments `attempt_count`,
///   marks findings with `attempt_count >= 3` as `skipped_poison_pill`, and releases others back to `open`.
pub(crate) fn settle_claimed_findings_for_run_tx(
    tx: &mut Transaction<'_>,
    run_id: &str,
    touched_paths: &[String],
    failed_increment_attempt: bool,
    ts_ms: i64,
) -> Result<SettleFindingsOutcome, DbError> {
    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let mut stmt = sp
        .prepare_cached(
            "SELECT finding_id, project_id, node_key, file_path, fingerprint, severity, source,
                    title, evidence, status, claimed_by_run_id, attempt_count, created_at_ms, updated_at_ms
             FROM project_optimization_findings
             WHERE claimed_by_run_id = ?1 AND status = 'claimed'",
        )
        .map_err(map_rusqlite_error)?;
    let rows = stmt
        .query_map(params![run_id], parse_finding_row)
        .map_err(map_rusqlite_error)?;
    let mut claimed = Vec::new();
    for r in rows {
        claimed.push(r.map_err(map_rusqlite_error)?);
    }
    drop(stmt);

    let normalized_touched: HashSet<String> = touched_paths
        .iter()
        .map(|p| normalize_rel_path(p))
        .filter(|p| !p.is_empty())
        .collect();

    let mut outcome = SettleFindingsOutcome::default();
    for item in claimed {
        if failed_increment_attempt {
            let next_attempts = item.attempt_count.saturating_add(1);
            if next_attempts >= OPTIMIZER_POISON_PILL_ATTEMPTS {
                sp.execute(
                    "UPDATE project_optimization_findings
                     SET status = 'skipped_poison_pill', claimed_by_run_id = NULL, attempt_count = ?1, updated_at_ms = ?2
                     WHERE finding_id = ?3",
                    params![i64::from(next_attempts), ts_ms, item.finding_id],
                )
                .map_err(map_rusqlite_error)?;
                outcome.poison_pilled_ids.push(item.finding_id);
            } else {
                sp.execute(
                    "UPDATE project_optimization_findings
                     SET status = 'open', claimed_by_run_id = NULL, attempt_count = ?1, updated_at_ms = ?2
                     WHERE finding_id = ?3",
                    params![i64::from(next_attempts), ts_ms, item.finding_id],
                )
                .map_err(map_rusqlite_error)?;
                outcome.released_ids.push(item.finding_id);
            }
        } else {
            let norm_item_path = normalize_rel_path(&item.file_path);
            let intersected = !norm_item_path.is_empty() && normalized_touched.contains(&norm_item_path);
            if intersected {
                sp.execute(
                    "UPDATE project_optimization_findings
                     SET status = 'resolved', claimed_by_run_id = NULL, updated_at_ms = ?1
                     WHERE finding_id = ?2",
                    params![ts_ms, item.finding_id],
                )
                .map_err(map_rusqlite_error)?;
                outcome.resolved_ids.push(item.finding_id);
            } else {
                sp.execute(
                    "UPDATE project_optimization_findings
                     SET status = 'open', claimed_by_run_id = NULL, updated_at_ms = ?1
                     WHERE finding_id = ?2",
                    params![ts_ms, item.finding_id],
                )
                .map_err(map_rusqlite_error)?;
                outcome.released_ids.push(item.finding_id);
            }
        }
    }
    sp.commit().map_err(map_rusqlite_error)?;
    Ok(outcome)
}

fn normalize_rel_path(path: &str) -> String {
    path.trim()
        .replace('\\', "/")
        .trim_start_matches("./")
        .trim_start_matches('/')
        .to_owned()
}

fn upsert_optimization_run_conn(
    conn: &Connection,
    run: &StoredOptimizationRunRecord,
) -> Result<(), DbError> {
    let claimed_json = serde_json::to_string(&run.claimed_finding_ids)
        .map_err(|e| DbError::WriteFailed(e.to_string()))?;
    let touched_json = serde_json::to_string(&run.touched_paths)
        .map_err(|e| DbError::WriteFailed(e.to_string()))?;
    conn.execute(
        "INSERT INTO project_optimization_runs(
            run_id, project_id, node_key, parent_l2_key, parent_l1_key, surface_kind,
            arch_consolidation, baseline_state, base_commit_sha, worktree_branch, worktree_path,
            disposition, current_role, rework_round, claimed_finding_ids_json, touched_paths_json,
            role_receipts_json, gate_eval_json, diff_snapshot, merge_commit_sha,
            pending_approval_id, root_cause_excerpt, last_heartbeat_ms, started_at_ms, completed_at_ms
         ) VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6,
            ?7, ?8, ?9, ?10, ?11,
            ?12, ?13, ?14, ?15, ?16,
            ?17, ?18, ?19, ?20,
            ?21, ?22, ?23, ?24, ?25
         )
         ON CONFLICT(run_id) DO UPDATE SET
            base_commit_sha = excluded.base_commit_sha,
            worktree_branch = excluded.worktree_branch,
            worktree_path = excluded.worktree_path,
            disposition = excluded.disposition,
            current_role = excluded.current_role,
            rework_round = excluded.rework_round,
            claimed_finding_ids_json = excluded.claimed_finding_ids_json,
            touched_paths_json = excluded.touched_paths_json,
            role_receipts_json = excluded.role_receipts_json,
            gate_eval_json = excluded.gate_eval_json,
            diff_snapshot = excluded.diff_snapshot,
            merge_commit_sha = excluded.merge_commit_sha,
            pending_approval_id = excluded.pending_approval_id,
            root_cause_excerpt = excluded.root_cause_excerpt,
            last_heartbeat_ms = excluded.last_heartbeat_ms,
            completed_at_ms = excluded.completed_at_ms",
        params![
            run.run_id,
            run.project_id,
            run.node_key,
            run.parent_l2_key,
            run.parent_l1_key,
            surface_kind_str(run.surface_kind),
            i32::from(run.arch_consolidation),
            baseline_state_str(run.baseline_state),
            run.base_commit_sha,
            run.worktree_branch,
            run.worktree_path,
            disposition_str(run.disposition),
            run.current_role.map(role_str),
            i64::from(run.rework_round),
            claimed_json,
            touched_json,
            run.role_receipts_json,
            run.gate_eval_json,
            run.diff_snapshot,
            run.merge_commit_sha,
            run.pending_approval_id,
            run.root_cause_excerpt,
            run.last_heartbeat_ms,
            run.started_at_ms,
            run.completed_at_ms,
        ],
    )
    .map_err(map_rusqlite_error)?;
    Ok(())
}

pub(crate) fn upsert_optimization_run_tx(
    tx: &mut Transaction<'_>,
    run: &StoredOptimizationRunRecord,
) -> Result<(), DbError> {
    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    upsert_optimization_run_conn(&sp, run)?;
    sp.commit().map_err(map_rusqlite_error)?;
    Ok(())
}

/// Atomically upserts an optimization run row, checks optional expected prior dispositions (for
/// race-safe `ApproveOptimizationMerge` vs `DiscardOptimizationRun`), appends `OptimizationRunUpdated`
/// to `event_log`, and optionally records `cmd_dedup_log` idempotency (`S-41 §4.2`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn commit_optimization_run_event_idempotent_tx(
    tx: &mut Transaction<'_>,
    host_id: &str,
    cmd_id: Option<Uuid>,
    client_pubkey: &str,
    run: &StoredOptimizationRunRecord,
    dto: OptimizationRunDto,
    expected_prior_dispositions: Option<&[OptimizationRunDisposition]>,
    ts_ms: i64,
) -> Result<CommitOptimizationRunOutcome, DbError> {
    if let Some(cid) = cmd_id
        && let Some(result_seq) = check_cmd_dedup_sp(tx, cid)?
    {
        return Ok(CommitOptimizationRunOutcome::Duplicate { result_seq });
    }

    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    if let Some(allowed) = expected_prior_dispositions {
        let existing_disp_str: Option<String> = sp
            .query_row(
                "SELECT disposition FROM project_optimization_runs WHERE run_id = ?1",
                params![run.run_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(map_rusqlite_error)?;
        let Some(disp_str) = existing_disp_str else {
            return Err(DbError::InvalidArgument(format!(
                "optimization run '{}' not found",
                run.run_id
            )));
        };
        let current = parse_disposition(&disp_str);
        if !allowed.contains(&current) {
            return Ok(CommitOptimizationRunOutcome::DispositionConflict {
                current_disposition: current,
            });
        }
    }

    upsert_optimization_run_conn(&sp, run)?;
    let envelope = append_opt_event_sp(
        &sp,
        host_id,
        Some(&run.project_id),
        cmd_id,
        ts_ms,
        DomainEvent::OptimizationRunUpdated { run: Box::new(dto) },
    )?;
    if let Some(cid) = cmd_id {
        record_cmd_dedup_sp(&sp, cid, client_pubkey, envelope.event_seq, ts_ms)?;
    }
    sp.commit().map_err(map_rusqlite_error)?;
    Ok(CommitOptimizationRunOutcome::Applied {
        envelope: Box::new(envelope),
    })
}

/// Caches a Tier-3 backfilled unified diff snapshot onto a completed run row (`FD-9 §9.3`).
pub(crate) fn backfill_optimization_run_diff_snapshot_tx(
    tx: &mut Transaction<'_>,
    run_id: &str,
    diff_snapshot: &str,
) -> Result<bool, DbError> {
    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let changed = sp
        .execute(
            "UPDATE project_optimization_runs SET diff_snapshot = ?1 WHERE run_id = ?2",
            params![diff_snapshot, run_id],
        )
        .map_err(map_rusqlite_error)?;
    sp.commit().map_err(map_rusqlite_error)?;
    Ok(changed > 0)
}

fn parse_optimization_run_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<StoredOptimizationRunRecord> {
    let surface_s: String = r.get(5)?;
    let arch_i: i32 = r.get(6)?;
    let base_s: String = r.get(7)?;
    let disp_s: String = r.get(11)?;
    let role_opt: Option<String> = r.get(12)?;
    let rework_i: i64 = r.get(13)?;
    let claimed_raw: String = r.get(14)?;
    let touched_raw: String = r.get(15)?;
    Ok(StoredOptimizationRunRecord {
        run_id: r.get(0)?,
        project_id: r.get(1)?,
        node_key: r.get(2)?,
        parent_l2_key: r.get(3)?,
        parent_l1_key: r.get(4)?,
        surface_kind: parse_surface_kind(&surface_s),
        arch_consolidation: arch_i != 0,
        baseline_state: parse_baseline_state(&base_s),
        base_commit_sha: r.get(8)?,
        worktree_branch: r.get(9)?,
        worktree_path: r.get(10)?,
        disposition: parse_disposition(&disp_s),
        current_role: role_opt.as_deref().and_then(parse_role),
        rework_round: u8::try_from(rework_i.max(0)).unwrap_or(0),
        claimed_finding_ids: serde_json::from_str::<Vec<String>>(&claimed_raw).unwrap_or_default(),
        touched_paths: serde_json::from_str::<Vec<String>>(&touched_raw).unwrap_or_default(),
        role_receipts_json: r.get(16)?,
        gate_eval_json: r.get(17)?,
        diff_snapshot: r.get(18)?,
        merge_commit_sha: r.get(19)?,
        pending_approval_id: r.get(20)?,
        root_cause_excerpt: r.get(21)?,
        last_heartbeat_ms: r.get(22)?,
        started_at_ms: r.get(23)?,
        completed_at_ms: r.get(24)?,
    })
}

pub(crate) fn get_optimization_run_conn(
    conn: &Connection,
    run_id: &str,
) -> Result<Option<StoredOptimizationRunRecord>, DbError> {
    conn.query_row(
        "SELECT run_id, project_id, node_key, parent_l2_key, parent_l1_key, surface_kind,
                arch_consolidation, baseline_state, base_commit_sha, worktree_branch, worktree_path,
                disposition, current_role, rework_round, claimed_finding_ids_json, touched_paths_json,
                role_receipts_json, gate_eval_json, diff_snapshot, merge_commit_sha,
                pending_approval_id, root_cause_excerpt, last_heartbeat_ms, started_at_ms, completed_at_ms
         FROM project_optimization_runs
         WHERE run_id = ?1",
        params![run_id],
        parse_optimization_run_row,
    )
    .optional()
    .map_err(map_rusqlite_error)
}

pub(crate) fn list_optimization_runs_conn(
    conn: &Connection,
    project_id: &str,
    limit: usize,
) -> Result<Vec<StoredOptimizationRunRecord>, DbError> {
    let mut stmt = conn
        .prepare_cached(
            "SELECT run_id, project_id, node_key, parent_l2_key, parent_l1_key, surface_kind,
                    arch_consolidation, baseline_state, base_commit_sha, worktree_branch, worktree_path,
                    disposition, current_role, rework_round, claimed_finding_ids_json, touched_paths_json,
                    role_receipts_json, gate_eval_json, diff_snapshot, merge_commit_sha,
                    pending_approval_id, root_cause_excerpt, last_heartbeat_ms, started_at_ms, completed_at_ms
             FROM project_optimization_runs
             WHERE project_id = ?1
             ORDER BY started_at_ms DESC, run_id DESC
             LIMIT ?2",
        )
        .map_err(map_rusqlite_error)?;
    let clamped_limit = i64::try_from(limit).unwrap_or(i64::MAX).min(1000);
    let rows = stmt
        .query_map(params![project_id, clamped_limit], parse_optimization_run_row)
        .map_err(map_rusqlite_error)?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(map_rusqlite_error)?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host_store::SqliteHostStore;
    use rusqlite::Connection;

    #[tokio::test]
    async fn pre_s40_v2_host_db_upgrades_additively_with_system2_tables() {
        let dir = std::env::temp_dir().join(format!("cc-s40-upgrade-{}", Uuid::now_v7().simple()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let db_path = dir.join("host.db");

        // Seed a pre-S-40 v2.0 database without the 4 System 2 tables.
        {
            let conn = Connection::open(&db_path).expect("open seed");
            conn.execute_batch(
                "PRAGMA user_version = 2;
                 CREATE TABLE host_meta (
                     host_id TEXT PRIMARY KEY,
                     alias TEXT NOT NULL,
                     os_kind TEXT NOT NULL,
                     managed_clone_root TEXT NOT NULL,
                     last_event_seq INTEGER NOT NULL DEFAULT 0,
                     updated_at_ms INTEGER NOT NULL
                 );
                 CREATE TABLE projects (
                     project_id TEXT PRIMARY KEY,
                     name TEXT NOT NULL,
                     repo_path TEXT NOT NULL UNIQUE,
                     default_branch TEXT NOT NULL,
                     default_triple_json TEXT NOT NULL,
                     disposal_policy TEXT NOT NULL DEFAULT 'create_pr',
                     safe_commands_json TEXT NOT NULL DEFAULT '[]',
                     deploy_command TEXT,
                     max_concurrent INTEGER NOT NULL DEFAULT 3,
                     fallback_chain_json TEXT NOT NULL DEFAULT '[]',
                     created_at_ms INTEGER NOT NULL
                 );
                 CREATE TABLE tasks (
                     task_id TEXT PRIMARY KEY,
                     project_id TEXT NOT NULL REFERENCES projects(project_id),
                     title TEXT NOT NULL,
                     work_mode TEXT NOT NULL,
                     branch_name TEXT,
                     base_branch TEXT,
                     worktree_path TEXT,
                     status TEXT NOT NULL,
                     last_turn_seq INTEGER NOT NULL DEFAULT 0,
                     permission_level TEXT NOT NULL DEFAULT 'supervised',
                     session_trust_rules_json TEXT NOT NULL DEFAULT '[]',
                     team_template_json TEXT,
                     default_triple_json TEXT NOT NULL,
                     goal_contract_json TEXT,
                     disposal_policy TEXT NOT NULL DEFAULT 'create_pr',
                     muted_until_ms INTEGER,
                     archived_at_ms INTEGER,
                     system_hidden INTEGER NOT NULL DEFAULT 0,
                     created_at_ms INTEGER NOT NULL,
                     updated_at_ms INTEGER NOT NULL
                 );",
            )
            .expect("seed old tables");
        }

        let store =
            SqliteHostStore::open_file(&db_path, "host-s40-upgrade").expect("reopen upgraded");
        let nodes = crate::HostStore::list_project_feature_nodes(&store, "proj-missing")
            .await
            .expect("list feature nodes");
        assert!(nodes.is_empty());
        let cfg = crate::HostStore::get_project_optimization_config(&store, "proj-missing")
            .await
            .expect("default config");
        assert_eq!(cfg.healthy_cooldown_hours, 24);
        assert_eq!(cfg.failure_cooldown_hours, 18);
        let findings =
            crate::HostStore::list_optimization_findings(&store, "proj-missing", None, None)
                .await
                .expect("list findings");
        assert!(findings.is_empty());
        let runs = crate::HostStore::list_optimization_runs(&store, "proj-missing", 16)
            .await
            .expect("list runs");
        assert!(runs.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
