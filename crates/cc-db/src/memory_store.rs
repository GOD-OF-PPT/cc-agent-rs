//! System 1 Personal Self-Evolution Memory SQLite SSoT persistence helpers (`S-38` / `FD-8`).
//!
//! Runs strictly inside `SqliteHostStore`'s single-writer actor transactions and read-only
//! snapshot pool. Zero synchronous FTS5 triggers on `event_log` (`CS-10`).

use crate::error::{DbError, map_rusqlite_error};
use cc_protocol::{
    DomainEvent, EventEnvelope, HarnessKind, HarnessRoutingPriorDto,
    LEARNING_PROMOTION_MIN_PROJECTS, LEARNING_SEMANTIC_MERGE_THRESHOLD, LearningCategory,
    LearningEpisodeDto, LearningEpisodeSignal, LearningEpisodeStatus, LearningItemDto,
    LearningItemUpsertInput, LearningMountTier, LearningRevisionDto, LearningRevisionOp,
    LearningScope, SelfEvolutionConfigDto, SessionLearningAttributionDto,
    compute_bayesian_learning_utility,
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use std::collections::HashSet;
use uuid::Uuid;

/// Outcome of an idempotent `UpsertLearningItem` transaction (`S-38`).
#[derive(Debug, Clone, PartialEq)]
pub enum UpsertLearningItemOutcome {
    Applied {
        item: Box<LearningItemDto>,
        op: LearningRevisionOp,
        promoted_global_item: Option<Box<LearningItemDto>>,
        envelopes: Vec<EventEnvelope>,
    },
    Duplicate {
        result_seq: u64,
    },
}

/// Outcome of an idempotent `RollbackLearningRevision` transaction (`S-38`).
#[derive(Debug, Clone, PartialEq)]
pub enum RollbackLearningRevisionOutcome {
    Applied {
        item: LearningItemDto,
        envelope: Box<EventEnvelope>,
    },
    Duplicate {
        result_seq: u64,
    },
}

/// Outcome of an idempotent `DeleteLearningItem` transaction (`S-38`).
#[derive(Debug, Clone, PartialEq)]
pub enum DeleteLearningItemOutcome {
    Applied {
        item_id: String,
        scope: LearningScope,
        category: LearningCategory,
        slug: String,
        envelope: Box<EventEnvelope>,
    },
    Duplicate {
        result_seq: u64,
    },
}

/// Outcome of an idempotent `SyncGlobalMemoryBundle` transaction (`S-38` / `FD-8 §8.1`).
#[derive(Debug, Clone, PartialEq)]
pub enum SyncGlobalMemoryBundleOutcome {
    Applied {
        merged_items: Vec<LearningItemDto>,
        envelopes: Vec<EventEnvelope>,
    },
    Duplicate {
        result_seq: u64,
    },
}

/// Ensures pre-existing v2.0 `host.db` files gain additive `tasks.system_hidden` cleanly.
pub(crate) fn ensure_tasks_system_hidden_column(conn: &Connection) -> Result<(), DbError> {
    let mut stmt = conn
        .prepare("PRAGMA table_info(tasks)")
        .map_err(map_rusqlite_error)?;
    let has_col = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(map_rusqlite_error)?
        .filter_map(Result::ok)
        .any(|name| name == "system_hidden");
    if !has_col {
        conn.execute(
            "ALTER TABLE tasks ADD COLUMN system_hidden INTEGER NOT NULL DEFAULT 0",
            [],
        )
        .map_err(map_rusqlite_error)?;
    }
    Ok(())
}

/// Computes normalized token + CJK bigram Jaccard similarity in `[0.0, 1.0]` for `FD-8 §8.3`
/// `>= 0.52` semantic merge deduplication across both English and Chinese memory entries.
pub fn compute_semantic_similarity(a: &str, b: &str) -> f64 {
    let sa = extract_semantic_shingles(a);
    let sb = extract_semantic_shingles(b);
    if sa.is_empty() && sb.is_empty() {
        return 1.0;
    }
    if sa.is_empty() || sb.is_empty() {
        return 0.0;
    }
    let intersection = sa.intersection(&sb).count();
    let union = sa.union(&sb).count();
    if union == 0 {
        0.0
    } else {
        (intersection as f64) / (union as f64)
    }
}

fn extract_semantic_shingles(text: &str) -> HashSet<String> {
    let mut shingles = HashSet::new();
    let mut ascii_word = String::new();
    let mut cjk_run: Vec<char> = Vec::new();

    let flush_ascii = |buf: &mut String, out: &mut HashSet<String>| {
        if buf.len() >= 2 {
            out.insert(buf.to_ascii_lowercase());
        }
        buf.clear();
    };
    let flush_cjk = |run: &mut Vec<char>, out: &mut HashSet<String>| {
        if run.len() == 1 {
            out.insert(run[0].to_string());
        } else if run.len() >= 2 {
            for win in run.windows(2) {
                let mut s = String::with_capacity(8);
                s.push(win[0]);
                s.push(win[1]);
                out.insert(s);
            }
        }
        run.clear();
    };

    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            flush_cjk(&mut cjk_run, &mut shingles);
            ascii_word.push(ch);
        } else if is_cjk_char(ch) {
            flush_ascii(&mut ascii_word, &mut shingles);
            cjk_run.push(ch);
        } else {
            flush_ascii(&mut ascii_word, &mut shingles);
            flush_cjk(&mut cjk_run, &mut shingles);
        }
    }
    flush_ascii(&mut ascii_word, &mut shingles);
    flush_cjk(&mut cjk_run, &mut shingles);
    shingles
}

fn is_cjk_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x3040..=0x30FF | 0xAC00..=0xD7AF
    )
}

/// Strips project-specific absolute/relative file path prefixes before promoting a rule to `Global` (`FD-8 §8.3`).
pub fn strip_project_specific_paths(content: &str) -> String {
    let mut out_words = Vec::new();
    for token in content.split_whitespace() {
        let trimmed = token.trim_matches(|c: char| matches!(c, '`' | '\'' | '"' | ',' | '.' | ';'));
        let is_abs_unix = trimmed.starts_with("/Users/")
            || trimmed.starts_with("/home/")
            || trimmed.starts_with("/var/")
            || trimmed.starts_with("/tmp/");
        let is_abs_win = trimmed.len() >= 3
            && trimmed.as_bytes()[0].is_ascii_alphabetic()
            && trimmed.as_bytes()[1] == b':'
            && (trimmed.as_bytes()[2] == b'\\' || trimmed.as_bytes()[2] == b'/');
        if is_abs_unix || is_abs_win {
            out_words.push("<project-path>");
        } else {
            out_words.push(token);
        }
    }
    out_words.join(" ")
}

fn scope_to_str(s: LearningScope) -> &'static str {
    match s {
        LearningScope::Global => "global",
        LearningScope::Project => "project",
    }
}

fn parse_scope(s: &str) -> LearningScope {
    match s {
        "project" => LearningScope::Project,
        _ => LearningScope::Global,
    }
}

fn category_to_str(c: LearningCategory) -> &'static str {
    match c {
        LearningCategory::PersonaStyle => "persona_style",
        LearningCategory::ExpressionDefect => "expression_defect",
        LearningCategory::DefectGuardrail => "defect_guardrail",
        LearningCategory::PortableSkill => "portable_skill",
        LearningCategory::ProjectRule => "project_rule",
        LearningCategory::ProjectSkill => "project_skill",
    }
}

fn parse_category(s: &str) -> LearningCategory {
    match s {
        "persona_style" => LearningCategory::PersonaStyle,
        "expression_defect" => LearningCategory::ExpressionDefect,
        "defect_guardrail" => LearningCategory::DefectGuardrail,
        "portable_skill" => LearningCategory::PortableSkill,
        "project_skill" => LearningCategory::ProjectSkill,
        _ => LearningCategory::ProjectRule,
    }
}

fn mount_tier_to_str(t: LearningMountTier) -> &'static str {
    match t {
        LearningMountTier::CoreTurn1 => "core_turn1",
        LearningMountTier::DomainTriggered => "domain_triggered",
        LearningMountTier::OnDemandSkill => "on_demand_skill",
        LearningMountTier::Archived => "archived",
    }
}

fn parse_mount_tier(s: &str) -> LearningMountTier {
    match s {
        "domain_triggered" => LearningMountTier::DomainTriggered,
        "on_demand_skill" => LearningMountTier::OnDemandSkill,
        "archived" => LearningMountTier::Archived,
        _ => LearningMountTier::CoreTurn1,
    }
}

fn signal_to_str(s: LearningEpisodeSignal) -> &'static str {
    match s {
        LearningEpisodeSignal::TurnRollback => "turn_rollback",
        LearningEpisodeSignal::InterruptRedirect => "interrupt_redirect",
        LearningEpisodeSignal::MidTurnSteer => "mid_turn_steer",
        LearningEpisodeSignal::PlanRejected => "plan_rejected",
        LearningEpisodeSignal::ApprovalDeniedWithNote => "approval_denied_with_note",
        LearningEpisodeSignal::DiffBatchRework => "diff_batch_rework",
        LearningEpisodeSignal::GoldenOneShot => "golden_one_shot",
        LearningEpisodeSignal::ManualExecutorOverride => "manual_executor_override",
        LearningEpisodeSignal::UserCorrection => "user_correction",
    }
}

fn parse_signal(s: &str) -> LearningEpisodeSignal {
    match s {
        "turn_rollback" => LearningEpisodeSignal::TurnRollback,
        "interrupt_redirect" => LearningEpisodeSignal::InterruptRedirect,
        "mid_turn_steer" => LearningEpisodeSignal::MidTurnSteer,
        "plan_rejected" => LearningEpisodeSignal::PlanRejected,
        "approval_denied_with_note" => LearningEpisodeSignal::ApprovalDeniedWithNote,
        "diff_batch_rework" => LearningEpisodeSignal::DiffBatchRework,
        "golden_one_shot" => LearningEpisodeSignal::GoldenOneShot,
        "manual_executor_override" => LearningEpisodeSignal::ManualExecutorOverride,
        _ => LearningEpisodeSignal::UserCorrection,
    }
}

fn status_to_str(s: LearningEpisodeStatus) -> &'static str {
    match s {
        LearningEpisodeStatus::Pending => "pending",
        LearningEpisodeStatus::Distilled => "distilled",
        LearningEpisodeStatus::SkippedNoise => "skipped_noise",
    }
}

fn parse_status(s: &str) -> LearningEpisodeStatus {
    match s {
        "distilled" => LearningEpisodeStatus::Distilled,
        "skipped_noise" => LearningEpisodeStatus::SkippedNoise,
        _ => LearningEpisodeStatus::Pending,
    }
}

fn rev_op_to_str(op: LearningRevisionOp) -> &'static str {
    match op {
        LearningRevisionOp::Create => "create",
        LearningRevisionOp::Revise => "revise",
        LearningRevisionOp::Merge => "merge",
        LearningRevisionOp::Promote => "promote",
        LearningRevisionOp::Rollback => "rollback",
    }
}

fn parse_rev_op(s: &str) -> LearningRevisionOp {
    match s {
        "revise" => LearningRevisionOp::Revise,
        "merge" => LearningRevisionOp::Merge,
        "promote" => LearningRevisionOp::Promote,
        "rollback" => LearningRevisionOp::Rollback,
        _ => LearningRevisionOp::Create,
    }
}

fn harness_to_str(h: HarnessKind) -> &'static str {
    match h {
        HarnessKind::Claude => "claude",
        HarnessKind::Codex => "codex",
        HarnessKind::Agy => "agy",
        HarnessKind::Droid => "droid",
    }
}

fn parse_harness(s: &str) -> HarnessKind {
    match s {
        "codex" => HarnessKind::Codex,
        "agy" => HarnessKind::Agy,
        "droid" => HarnessKind::Droid,
        _ => HarnessKind::Claude,
    }
}

fn default_mount_tier_for_category(category: LearningCategory) -> LearningMountTier {
    match category {
        LearningCategory::PersonaStyle
        | LearningCategory::ExpressionDefect
        | LearningCategory::DefectGuardrail => LearningMountTier::CoreTurn1,
        LearningCategory::PortableSkill | LearningCategory::ProjectSkill => {
            LearningMountTier::OnDemandSkill
        }
        LearningCategory::ProjectRule => LearningMountTier::DomainTriggered,
    }
}

fn parse_item_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<LearningItemDto> {
    let scope_s: String = row.get(1)?;
    let cat_s: String = row.get(3)?;
    let globs_json: String = row.get(7)?;
    let tier_s: String = row.get(8)?;
    let pos_i: i64 = row.get(9)?;
    let neg_i: i64 = row.get(10)?;
    let utility: f64 = row.get(11)?;
    let rev_i: i64 = row.get(12)?;
    let src_json: String = row.get(13)?;

    Ok(LearningItemDto {
        item_id: row.get(0)?,
        scope: parse_scope(&scope_s),
        project_id: row.get(2)?,
        category: parse_category(&cat_s),
        slug: row.get(4)?,
        title: row.get(5)?,
        content: row.get(6)?,
        trigger_globs: serde_json::from_str(&globs_json).unwrap_or_default(),
        mount_tier: parse_mount_tier(&tier_s),
        positive_count: u32::try_from(pos_i.max(0)).unwrap_or(0),
        negative_count: u32::try_from(neg_i.max(0)).unwrap_or(0),
        bayesian_utility: utility,
        current_revision: u32::try_from(rev_i.max(1)).unwrap_or(1),
        source_project_ids: serde_json::from_str(&src_json).unwrap_or_default(),
        updated_at_ms: row.get(14)?,
    })
}

fn parse_episode_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<LearningEpisodeDto> {
    let sig_s: String = row.get(3)?;
    let weight_i: i64 = row.get(4)?;
    let status_s: String = row.get(6)?;
    Ok(LearningEpisodeDto {
        episode_id: row.get(0)?,
        project_id: row.get(1)?,
        task_id: row.get(2)?,
        signal: parse_signal(&sig_s),
        weight: u8::try_from(weight_i.clamp(0, 255)).unwrap_or(1),
        sanitized_text: row.get(5)?,
        status: parse_status(&status_s),
        created_at_ms: row.get(7)?,
    })
}

fn parse_revision_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<LearningRevisionDto> {
    let rev_i: i64 = row.get(2)?;
    let op_s: String = row.get(3)?;
    Ok(LearningRevisionDto {
        revision_id: row.get(0)?,
        item_id: row.get(1)?,
        revision_no: u32::try_from(rev_i.max(1)).unwrap_or(1),
        op: parse_rev_op(&op_s),
        prev_content: row.get(4)?,
        next_content: row.get(5)?,
        reason: row.get(6)?,
        created_at_ms: row.get(7)?,
    })
}

#[allow(clippy::too_many_arguments)]
fn append_event_log_in_tx(
    tx: &Connection,
    host_id: &str,
    project_id: Option<String>,
    task_id: Option<String>,
    session_id: Option<String>,
    ts_ms: i64,
    causality_cmd_id: Option<Uuid>,
    event: DomainEvent,
) -> Result<EventEnvelope, DbError> {
    let kind = event.kind_name();
    let searchable = event.searchable_text();
    let payload_rmp = rmp_serde::to_vec_named(&event)
        .map_err(|e| DbError::WriteFailed(format!("serialize learning event: {e}")))?;
    let causality_str = causality_cmd_id.map(|id| id.to_string());
    tx.execute(
        "INSERT INTO event_log(project_id, task_id, session_id, ts_ms, kind, causality_cmd_id, payload_rmp, searchable_text)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            project_id,
            task_id,
            session_id,
            ts_ms,
            kind,
            causality_str,
            payload_rmp,
            searchable
        ],
    )
    .map_err(map_rusqlite_error)?;
    let seq = tx.last_insert_rowid() as u64;
    tx.execute(
        "UPDATE host_meta SET last_event_seq = MAX(last_event_seq, ?1), updated_at_ms = ?2 WHERE host_id = ?3",
        params![seq as i64, ts_ms, host_id],
    )
    .map_err(map_rusqlite_error)?;
    Ok(EventEnvelope {
        host_id: host_id.to_owned(),
        event_seq: seq,
        project_id,
        task_id,
        session_id,
        ts_ms,
        causality_cmd_id,
        event,
    })
}

fn check_cmd_dedup_tx(tx: &Connection, cmd_id: Uuid) -> Result<Option<u64>, DbError> {
    let existing: Option<i64> = tx
        .query_row(
            "SELECT result_seq FROM cmd_dedup_log WHERE client_cmd_id = ?1",
            params![cmd_id.to_string()],
            |r| r.get(0),
        )
        .optional()
        .map_err(map_rusqlite_error)?;
    Ok(existing.map(|s| s.max(0) as u64))
}

fn record_cmd_dedup_tx(
    tx: &Connection,
    cmd_id: Uuid,
    client_pubkey: &str,
    result_seq: u64,
    applied_at_ms: i64,
) -> Result<(), DbError> {
    tx.execute(
        "INSERT INTO cmd_dedup_log(client_cmd_id, client_pubkey_hex, result_seq, applied_at_ms)
         VALUES (?1, ?2, ?3, ?4)",
        params![
            cmd_id.to_string(),
            client_pubkey,
            result_seq as i64,
            applied_at_ms
        ],
    )
    .map_err(map_rusqlite_error)?;
    Ok(())
}

pub(crate) fn append_learning_episode_tx(
    tx: &mut Transaction<'_>,
    host_id: &str,
    episode: LearningEpisodeDto,
) -> Result<(LearningEpisodeDto, EventEnvelope), DbError> {
    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    sp.execute(
        "INSERT INTO learning_episodes(episode_id, project_id, task_id, signal, weight, sanitized_text, status, created_at_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            episode.episode_id,
            episode.project_id,
            episode.task_id,
            signal_to_str(episode.signal),
            i64::from(episode.weight),
            episode.sanitized_text,
            status_to_str(episode.status),
            episode.created_at_ms,
        ],
    )
    .map_err(map_rusqlite_error)?;
    let env = append_event_log_in_tx(
        &sp,
        host_id,
        episode.project_id.clone(),
        episode.task_id.clone(),
        None,
        episode.created_at_ms,
        None,
        DomainEvent::LearningEpisodeCaptured {
            episode: Box::new(episode.clone()),
        },
    )?;
    sp.commit().map_err(map_rusqlite_error)?;
    Ok((episode, env))
}

fn load_item_by_id_tx(
    tx: &Connection,
    item_id: &str,
) -> Result<Option<LearningItemDto>, DbError> {
    tx.query_row(
        "SELECT item_id, scope, project_id, category, slug, title, content, trigger_globs_json, mount_tier, positive_count, negative_count, bayesian_utility, current_revision, source_project_ids_json, updated_at_ms
         FROM learning_items WHERE item_id = ?1",
        params![item_id],
        parse_item_row,
    )
    .optional()
    .map_err(map_rusqlite_error)
}

fn load_item_by_scope_slug_tx(
    tx: &Connection,
    scope: LearningScope,
    project_id: Option<&str>,
    slug: &str,
) -> Result<Option<LearningItemDto>, DbError> {
    tx.query_row(
        "SELECT item_id, scope, project_id, category, slug, title, content, trigger_globs_json, mount_tier, positive_count, negative_count, bayesian_utility, current_revision, source_project_ids_json, updated_at_ms
         FROM learning_items
         WHERE scope = ?1 AND COALESCE(project_id, '') = ?2 AND slug = ?3",
        params![scope_to_str(scope), project_id.unwrap_or(""), slug],
        parse_item_row,
    )
    .optional()
    .map_err(map_rusqlite_error)
}

fn list_items_in_scope_category_tx(
    tx: &Connection,
    scope: LearningScope,
    project_id: Option<&str>,
    category: LearningCategory,
) -> Result<Vec<LearningItemDto>, DbError> {
    let mut stmt = tx
        .prepare(
            "SELECT item_id, scope, project_id, category, slug, title, content, trigger_globs_json, mount_tier, positive_count, negative_count, bayesian_utility, current_revision, source_project_ids_json, updated_at_ms
             FROM learning_items
             WHERE scope = ?1 AND COALESCE(project_id, '') = ?2 AND category = ?3 AND mount_tier != 'archived'
             ORDER BY bayesian_utility DESC, updated_at_ms DESC",
        )
        .map_err(map_rusqlite_error)?;
    let rows = stmt
        .query_map(
            params![
                scope_to_str(scope),
                project_id.unwrap_or(""),
                category_to_str(category)
            ],
            parse_item_row,
        )
        .map_err(map_rusqlite_error)?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(map_rusqlite_error)?);
    }
    Ok(out)
}

fn list_project_items_in_category_tx(
    tx: &Connection,
    category: LearningCategory,
) -> Result<Vec<LearningItemDto>, DbError> {
    let mut stmt = tx
        .prepare(
            "SELECT item_id, scope, project_id, category, slug, title, content, trigger_globs_json, mount_tier, positive_count, negative_count, bayesian_utility, current_revision, source_project_ids_json, updated_at_ms
             FROM learning_items
             WHERE scope = 'project' AND category = ?1 AND mount_tier != 'archived'",
        )
        .map_err(map_rusqlite_error)?;
    let rows = stmt
        .query_map(params![category_to_str(category)], parse_item_row)
        .map_err(map_rusqlite_error)?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(map_rusqlite_error)?);
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn insert_revision_tx(
    tx: &Connection,
    item_id: &str,
    revision_no: u32,
    op: LearningRevisionOp,
    prev_content: Option<&str>,
    next_content: &str,
    reason: &str,
    created_at_ms: i64,
) -> Result<(), DbError> {
    let rev_id = format!("rev-{}", Uuid::now_v7());
    tx.execute(
        "INSERT INTO learning_revisions(revision_id, item_id, revision_no, op, prev_content, next_content, reason, created_at_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            rev_id,
            item_id,
            i64::from(revision_no),
            rev_op_to_str(op),
            prev_content,
            next_content,
            reason,
            created_at_ms
        ],
    )
    .map_err(map_rusqlite_error)?;
    Ok(())
}

fn merge_unique_strings(base: &[String], extra: &[String]) -> Vec<String> {
    let mut out = base.to_vec();
    for item in extra {
        if !item.is_empty() && !out.iter().any(|existing| existing == item) {
            out.push(item.clone());
        }
    }
    out
}

fn persist_item_tx(tx: &Connection, item: &LearningItemDto) -> Result<(), DbError> {
    let globs_json = serde_json::to_string(&item.trigger_globs)
        .map_err(|e| DbError::WriteFailed(format!("serialize trigger_globs: {e}")))?;
    let src_json = serde_json::to_string(&item.source_project_ids)
        .map_err(|e| DbError::WriteFailed(format!("serialize source_project_ids: {e}")))?;
    tx.execute(
        "INSERT INTO learning_items(
            item_id, scope, project_id, category, slug, title, content, trigger_globs_json,
            mount_tier, positive_count, negative_count, bayesian_utility, current_revision,
            source_project_ids_json, updated_at_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
         ON CONFLICT(item_id) DO UPDATE SET
            scope = excluded.scope,
            project_id = excluded.project_id,
            category = excluded.category,
            slug = excluded.slug,
            title = excluded.title,
            content = excluded.content,
            trigger_globs_json = excluded.trigger_globs_json,
            mount_tier = excluded.mount_tier,
            positive_count = excluded.positive_count,
            negative_count = excluded.negative_count,
            bayesian_utility = excluded.bayesian_utility,
            current_revision = excluded.current_revision,
            source_project_ids_json = excluded.source_project_ids_json,
            updated_at_ms = excluded.updated_at_ms",
        params![
            item.item_id,
            scope_to_str(item.scope),
            item.project_id,
            category_to_str(item.category),
            item.slug,
            item.title,
            item.content,
            globs_json,
            mount_tier_to_str(item.mount_tier),
            i64::from(item.positive_count),
            i64::from(item.negative_count),
            item.bayesian_utility,
            i64::from(item.current_revision),
            src_json,
            item.updated_at_ms,
        ],
    )
    .map_err(map_rusqlite_error)?;
    Ok(())
}

/// Atomically creates, revises, or semantically merges (`similarity >= 0.52`) a System 1 memory item,
/// automatically promoting isomorphic rules verified across `>= 2` independent projects to `Global` (`FD-8 §8.3`).
pub(crate) fn upsert_learning_item_idempotent_tx(
    tx: &mut Transaction<'_>,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    input: LearningItemUpsertInput,
    ts_ms: i64,
) -> Result<UpsertLearningItemOutcome, DbError> {
    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let tx = &sp;
    if let Some(result_seq) = check_cmd_dedup_tx(tx, cmd_id)? {
        return Ok(UpsertLearningItemOutcome::Duplicate { result_seq });
    }

    let normalized_project_id = match input.scope {
        LearningScope::Global => None,
        LearningScope::Project => input.project_id.clone(),
    };
    let mut incoming_sources = Vec::new();
    if let Some(sp) = input
        .source_project_id
        .as_deref()
        .or(normalized_project_id.as_deref())
        && !sp.trim().is_empty()
    {
        incoming_sources.push(sp.trim().to_owned());
    }

    // 1. Locate explicit item_id, exact (scope, project_id, slug), or >= 0.52 semantic neighbor.
    let explicit_match = if let Some(ref id) = input.item_id {
        load_item_by_id_tx(tx, id)?
    } else {
        load_item_by_scope_slug_tx(
            tx,
            input.scope,
            normalized_project_id.as_deref(),
            &input.slug,
        )?
    };

    let (target_existing, op) = if let Some(existing) = explicit_match {
        (Some(existing), LearningRevisionOp::Revise)
    } else {
        let candidates = list_items_in_scope_category_tx(
            tx,
            input.scope,
            normalized_project_id.as_deref(),
            input.category,
        )?;
        let incoming_doc = format!("{} {}", input.title, input.content);
        let best_neighbor = candidates
            .into_iter()
            .map(|cand| {
                let sim = compute_semantic_similarity(
                    &incoming_doc,
                    &format!("{} {}", cand.title, cand.content),
                );
                (sim, cand)
            })
            .filter(|(sim, _)| *sim >= LEARNING_SEMANTIC_MERGE_THRESHOLD)
            .max_by(|(a, _), (b, _)| a.total_cmp(b));
        if let Some((_, neighbor)) = best_neighbor {
            (Some(neighbor), LearningRevisionOp::Merge)
        } else {
            (None, LearningRevisionOp::Create)
        }
    };

    let reason = input
        .reason
        .clone()
        .filter(|r| !r.trim().is_empty())
        .unwrap_or_else(|| match op {
            LearningRevisionOp::Create => "created".to_owned(),
            LearningRevisionOp::Revise => "revised".to_owned(),
            LearningRevisionOp::Merge => "semantic_merge_ge_0_52".to_owned(),
            LearningRevisionOp::Promote => "promoted_to_global".to_owned(),
            LearningRevisionOp::Rollback => "rollback".to_owned(),
        });

    let (saved_item, prev_content) = if let Some(mut existing) = target_existing {
        let prev = existing.content.clone();
        existing.title = input.title.clone();
        existing.content = input.content.clone();
        existing.trigger_globs = merge_unique_strings(&existing.trigger_globs, &input.trigger_globs);
        if let Some(tier) = input.mount_tier {
            existing.mount_tier = tier;
        }
        existing.source_project_ids =
            merge_unique_strings(&existing.source_project_ids, &incoming_sources);
        existing.current_revision = existing.current_revision.saturating_add(1);
        existing.updated_at_ms = ts_ms;
        persist_item_tx(tx, &existing)?;
        (existing, Some(prev))
    } else {
        let mount_tier = input
            .mount_tier
            .unwrap_or_else(|| default_mount_tier_for_category(input.category));
        let item = LearningItemDto {
            item_id: input
                .item_id
                .clone()
                .unwrap_or_else(|| format!("mem-{}", Uuid::now_v7())),
            scope: input.scope,
            project_id: normalized_project_id.clone(),
            category: input.category,
            slug: input.slug.clone(),
            title: input.title.clone(),
            content: input.content.clone(),
            trigger_globs: input.trigger_globs.clone(),
            mount_tier,
            positive_count: 0,
            negative_count: 0,
            bayesian_utility: compute_bayesian_learning_utility(0, 0),
            current_revision: 1,
            source_project_ids: incoming_sources.clone(),
            updated_at_ms: ts_ms,
        };
        persist_item_tx(tx, &item)?;
        (item, None)
    };

    insert_revision_tx(
        tx,
        &saved_item.item_id,
        saved_item.current_revision,
        op,
        prev_content.as_deref(),
        &saved_item.content,
        &reason,
        ts_ms,
    )?;

    let mut envelopes = Vec::new();
    let main_env = append_event_log_in_tx(
        tx,
        host_id,
        saved_item.project_id.clone(),
        None,
        None,
        ts_ms,
        Some(cmd_id),
        DomainEvent::LearningItemUpserted {
            item: Box::new(saved_item.clone()),
            op,
        },
    )?;
    let main_seq = main_env.event_seq;
    envelopes.push(main_env);

    // 2. Cross-project automatic promotion (`FD-8 §8.3`):
    //    If a ProjectRule/ProjectSkill matches isomorphic peers across >= 2 distinct projects
    //    (or itself carries >= 2 distinct source_project_ids), strip project paths and promote to Global!
    let mut promoted_global_item = None;
    if saved_item.scope == LearningScope::Project {
        let mut distinct_projects: Vec<String> = saved_item.source_project_ids.clone();
        if let Some(ref pid) = saved_item.project_id
            && !distinct_projects.iter().any(|p| p == pid)
        {
            distinct_projects.push(pid.clone());
        }
        let peer_items = list_project_items_in_category_tx(tx, saved_item.category)?;
        let saved_doc = format!(
            "{} {}",
            saved_item.title,
            strip_project_specific_paths(&saved_item.content)
        );
        for peer in peer_items {
            if peer.item_id == saved_item.item_id {
                continue;
            }
            let peer_doc = format!(
                "{} {}",
                peer.title,
                strip_project_specific_paths(&peer.content)
            );
            let same_slug = peer.slug == saved_item.slug;
            let similar =
                compute_semantic_similarity(&saved_doc, &peer_doc) >= LEARNING_SEMANTIC_MERGE_THRESHOLD;
            if same_slug || similar {
                for pid in peer.source_project_ids.into_iter().chain(peer.project_id) {
                    if !distinct_projects.iter().any(|p| p == &pid) {
                        distinct_projects.push(pid);
                    }
                }
            }
        }

        if distinct_projects.len() >= LEARNING_PROMOTION_MIN_PROJECTS {
            let promoted_cat = match saved_item.category {
                LearningCategory::ProjectSkill => LearningCategory::PortableSkill,
                _ => LearningCategory::DefectGuardrail,
            };
            let promoted_content = strip_project_specific_paths(&saved_item.content);
            let existing_global =
                load_item_by_scope_slug_tx(tx, LearningScope::Global, None, &saved_item.slug)?;
            let (global_item, g_prev) = if let Some(mut g) = existing_global {
                let prev = g.content.clone();
                g.title = saved_item.title.clone();
                g.content = promoted_content;
                g.source_project_ids =
                    merge_unique_strings(&g.source_project_ids, &distinct_projects);
                g.current_revision = g.current_revision.saturating_add(1);
                g.updated_at_ms = ts_ms;
                persist_item_tx(tx, &g)?;
                (g, Some(prev))
            } else {
                let g = LearningItemDto {
                    item_id: format!("mem-global-{}", Uuid::now_v7()),
                    scope: LearningScope::Global,
                    project_id: None,
                    category: promoted_cat,
                    slug: saved_item.slug.clone(),
                    title: saved_item.title.clone(),
                    content: promoted_content,
                    trigger_globs: saved_item.trigger_globs.clone(),
                    mount_tier: default_mount_tier_for_category(promoted_cat),
                    positive_count: saved_item.positive_count,
                    negative_count: saved_item.negative_count,
                    bayesian_utility: saved_item.bayesian_utility,
                    current_revision: 1,
                    source_project_ids: distinct_projects,
                    updated_at_ms: ts_ms,
                };
                persist_item_tx(tx, &g)?;
                (g, None)
            };
            insert_revision_tx(
                tx,
                &global_item.item_id,
                global_item.current_revision,
                LearningRevisionOp::Promote,
                g_prev.as_deref(),
                &global_item.content,
                "cross_project_promotion_ge_2_projects",
                ts_ms,
            )?;
            let promo_env = append_event_log_in_tx(
                tx,
                host_id,
                None,
                None,
                None,
                ts_ms,
                Some(cmd_id),
                DomainEvent::LearningItemUpserted {
                    item: Box::new(global_item.clone()),
                    op: LearningRevisionOp::Promote,
                },
            )?;
            envelopes.push(promo_env);
            promoted_global_item = Some(global_item);
        }
    }

    record_cmd_dedup_tx(tx, cmd_id, client_pubkey, main_seq, ts_ms)?;
    sp.commit().map_err(map_rusqlite_error)?;
    Ok(UpsertLearningItemOutcome::Applied {
        item: Box::new(saved_item),
        op,
        promoted_global_item: promoted_global_item.map(Box::new),
        envelopes,
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn rollback_learning_revision_idempotent_tx(
    tx: &mut Transaction<'_>,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    item_id: &str,
    target_revision_no: u32,
    reason: Option<String>,
    ts_ms: i64,
) -> Result<RollbackLearningRevisionOutcome, DbError> {
    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let tx = &sp;
    if let Some(result_seq) = check_cmd_dedup_tx(tx, cmd_id)? {
        return Ok(RollbackLearningRevisionOutcome::Duplicate { result_seq });
    }
    let Some(mut item) = load_item_by_id_tx(tx, item_id)? else {
        return Err(DbError::InvalidArgument(format!(
            "learning item not found: {item_id}"
        )));
    };
    let target_content: Option<String> = tx
        .query_row(
            "SELECT next_content FROM learning_revisions WHERE item_id = ?1 AND revision_no = ?2",
            params![item_id, i64::from(target_revision_no)],
            |r| r.get(0),
        )
        .optional()
        .map_err(map_rusqlite_error)?;
    let Some(restored_content) = target_content else {
        return Err(DbError::InvalidArgument(format!(
            "learning revision {target_revision_no} not found for item {item_id}"
        )));
    };

    let prev = item.content.clone();
    item.content = restored_content;
    item.current_revision = item.current_revision.saturating_add(1);
    item.updated_at_ms = ts_ms;
    persist_item_tx(tx, &item)?;

    let rev_reason = reason
        .filter(|r| !r.trim().is_empty())
        .unwrap_or_else(|| format!("rollback_to_rev_{target_revision_no}"));
    insert_revision_tx(
        tx,
        &item.item_id,
        item.current_revision,
        LearningRevisionOp::Rollback,
        Some(&prev),
        &item.content,
        &rev_reason,
        ts_ms,
    )?;

    let env = append_event_log_in_tx(
        tx,
        host_id,
        item.project_id.clone(),
        None,
        None,
        ts_ms,
        Some(cmd_id),
        DomainEvent::LearningRevisionRolledBack {
            item: Box::new(item.clone()),
            rolled_back_to_revision: target_revision_no,
        },
    )?;
    record_cmd_dedup_tx(tx, cmd_id, client_pubkey, env.event_seq, ts_ms)?;
    sp.commit().map_err(map_rusqlite_error)?;
    Ok(RollbackLearningRevisionOutcome::Applied {
        item,
        envelope: Box::new(env),
    })
}

pub(crate) fn delete_learning_item_idempotent_tx(
    tx: &mut Transaction<'_>,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    item_id: &str,
    ts_ms: i64,
) -> Result<DeleteLearningItemOutcome, DbError> {
    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let tx = &sp;
    if let Some(result_seq) = check_cmd_dedup_tx(tx, cmd_id)? {
        return Ok(DeleteLearningItemOutcome::Duplicate { result_seq });
    }
    let Some(item) = load_item_by_id_tx(tx, item_id)? else {
        return Err(DbError::InvalidArgument(format!(
            "learning item not found: {item_id}"
        )));
    };
    tx.execute(
        "DELETE FROM learning_items WHERE item_id = ?1",
        params![item_id],
    )
    .map_err(map_rusqlite_error)?;
    let env = append_event_log_in_tx(
        tx,
        host_id,
        item.project_id.clone(),
        None,
        None,
        ts_ms,
        Some(cmd_id),
        DomainEvent::LearningItemDeleted {
            item_id: item.item_id.clone(),
            scope: item.scope,
            slug: item.slug.clone(),
        },
    )?;
    record_cmd_dedup_tx(tx, cmd_id, client_pubkey, env.event_seq, ts_ms)?;
    sp.commit().map_err(map_rusqlite_error)?;
    Ok(DeleteLearningItemOutcome::Applied {
        item_id: item.item_id,
        scope: item.scope,
        category: item.category,
        slug: item.slug,
        envelope: Box::new(env),
    })
}

pub(crate) fn sync_global_memory_bundle_idempotent_tx(
    tx: &mut Transaction<'_>,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    items: Vec<LearningItemDto>,
    ts_ms: i64,
) -> Result<SyncGlobalMemoryBundleOutcome, DbError> {
    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let tx = &sp;
    if let Some(result_seq) = check_cmd_dedup_tx(tx, cmd_id)? {
        return Ok(SyncGlobalMemoryBundleOutcome::Duplicate { result_seq });
    }

    let mut merged_items = Vec::new();
    let mut envelopes = Vec::new();
    let mut first_seq = 0u64;

    for incoming in items {
        if incoming.scope != LearningScope::Global {
            continue;
        }
        let existing = load_item_by_scope_slug_tx(tx, LearningScope::Global, None, &incoming.slug)?;
        let (saved, op, prev_content) = match existing {
            Some(mut cur) if incoming.updated_at_ms > cur.updated_at_ms => {
                let prev = cur.content.clone();
                cur.title = incoming.title;
                cur.content = incoming.content;
                cur.trigger_globs = merge_unique_strings(&cur.trigger_globs, &incoming.trigger_globs);
                cur.source_project_ids =
                    merge_unique_strings(&cur.source_project_ids, &incoming.source_project_ids);
                cur.current_revision = cur.current_revision.saturating_add(1);
                cur.updated_at_ms = incoming.updated_at_ms;
                persist_item_tx(tx, &cur)?;
                (cur, LearningRevisionOp::Merge, Some(prev))
            }
            Some(_) => continue,
            None => {
                // Avoid cross-slug item_id collision if another local item already uses incoming.item_id.
                let safe_item_id = if incoming.item_id.trim().is_empty()
                    || load_item_by_id_tx(tx, &incoming.item_id)?.is_some()
                {
                    format!("mem-sync-{}", Uuid::now_v7())
                } else {
                    incoming.item_id
                };
                let created = LearningItemDto {
                    item_id: safe_item_id,
                    scope: LearningScope::Global,
                    project_id: None,
                    category: incoming.category,
                    slug: incoming.slug,
                    title: incoming.title,
                    content: incoming.content,
                    trigger_globs: incoming.trigger_globs,
                    mount_tier: incoming.mount_tier,
                    positive_count: incoming.positive_count,
                    negative_count: incoming.negative_count,
                    bayesian_utility: compute_bayesian_learning_utility(
                        incoming.positive_count,
                        incoming.negative_count,
                    ),
                    current_revision: 1,
                    source_project_ids: incoming.source_project_ids,
                    updated_at_ms: if incoming.updated_at_ms > 0 {
                        incoming.updated_at_ms
                    } else {
                        ts_ms
                    },
                };
                persist_item_tx(tx, &created)?;
                (created, LearningRevisionOp::Create, None)
            }
        };

        insert_revision_tx(
            tx,
            &saved.item_id,
            saved.current_revision,
            op,
            prev_content.as_deref(),
            &saved.content,
            "e2ee_multi_host_global_sync",
            ts_ms,
        )?;
        let env = append_event_log_in_tx(
            tx,
            host_id,
            None,
            None,
            None,
            ts_ms,
            Some(cmd_id),
            DomainEvent::LearningItemUpserted {
                item: Box::new(saved.clone()),
                op,
            },
        )?;
        if first_seq == 0 {
            first_seq = env.event_seq;
        }
        envelopes.push(env);
        merged_items.push(saved);
    }

    record_cmd_dedup_tx(tx, cmd_id, client_pubkey, first_seq, ts_ms)?;
    sp.commit().map_err(map_rusqlite_error)?;
    Ok(SyncGlobalMemoryBundleOutcome::Applied {
        merged_items,
        envelopes,
    })
}

pub(crate) fn record_session_learning_attribution_tx(
    tx: &mut Transaction<'_>,
    attr: SessionLearningAttributionDto,
) -> Result<Option<LearningItemDto>, DbError> {
    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let tx = &sp;
    let Some(mut item) = load_item_by_id_tx(tx, &attr.item_id)? else {
        return Ok(None);
    };
    let prev_helpful: Option<i64> = tx
        .query_row(
            "SELECT helpful FROM session_learning_attributions WHERE session_id = ?1 AND item_id = ?2",
            params![attr.session_id, attr.item_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(map_rusqlite_error)?;
    let new_flag = if attr.helpful { 1i64 } else { 0i64 };
    tx.execute(
        "INSERT INTO session_learning_attributions(session_id, item_id, task_id, helpful, recorded_at_ms)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(session_id, item_id) DO UPDATE SET
            helpful = excluded.helpful,
            recorded_at_ms = excluded.recorded_at_ms",
        params![
            attr.session_id,
            attr.item_id,
            attr.task_id,
            new_flag,
            attr.recorded_at_ms
        ],
    )
    .map_err(map_rusqlite_error)?;

    match prev_helpful {
        None => {
            if attr.helpful {
                item.positive_count = item.positive_count.saturating_add(1);
            } else {
                item.negative_count = item.negative_count.saturating_add(1);
            }
        }
        Some(old) if old != new_flag => {
            if attr.helpful {
                item.positive_count = item.positive_count.saturating_add(1);
                item.negative_count = item.negative_count.saturating_sub(1);
            } else {
                item.negative_count = item.negative_count.saturating_add(1);
                item.positive_count = item.positive_count.saturating_sub(1);
            }
        }
        Some(_) => {}
    }

    item.bayesian_utility =
        compute_bayesian_learning_utility(item.positive_count, item.negative_count);
    let total_feedback = item.positive_count.saturating_add(item.negative_count);
    if item.mount_tier == LearningMountTier::CoreTurn1
        && total_feedback >= 3
        && item.bayesian_utility < 0.40
    {
        item.mount_tier = LearningMountTier::DomainTriggered;
    }
    item.updated_at_ms = attr.recorded_at_ms;
    persist_item_tx(tx, &item)?;
    sp.commit().map_err(map_rusqlite_error)?;
    Ok(Some(item))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn record_harness_routing_outcome_tx(
    tx: &mut Transaction<'_>,
    domain_key: &str,
    harness: HarnessKind,
    model_id: &str,
    rescue_win: bool,
    golden_oneshot: bool,
    failure: bool,
    ts_ms: i64,
) -> Result<HarnessRoutingPriorDto, DbError> {
    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let tx = &sp;
    let h_str = harness_to_str(harness);
    let existing: Option<(i64, i64, i64)> = tx
        .query_row(
            "SELECT rescue_wins, golden_oneshots, failures
             FROM harness_routing_priors
             WHERE domain_key = ?1 AND harness = ?2 AND model_id = ?3",
            params![domain_key, h_str, model_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(map_rusqlite_error)?;
    let (mut r_wins, mut g_wins, mut fails) = existing.unwrap_or((0, 0, 0));
    if rescue_win {
        r_wins += 1;
    }
    if golden_oneshot {
        g_wins += 1;
    }
    if failure {
        fails += 1;
    }
    let wins = (r_wins + g_wins) as f64;
    let total = (r_wins + g_wins + fails) as f64;
    let win_rate = if total <= 0.0 {
        0.5
    } else {
        (wins + 1.0) / (total + 2.0)
    };
    tx.execute(
        "INSERT INTO harness_routing_priors(domain_key, harness, model_id, rescue_wins, golden_oneshots, failures, win_rate, updated_at_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(domain_key, harness, model_id) DO UPDATE SET
            rescue_wins = excluded.rescue_wins,
            golden_oneshots = excluded.golden_oneshots,
            failures = excluded.failures,
            win_rate = excluded.win_rate,
            updated_at_ms = excluded.updated_at_ms",
        params![domain_key, h_str, model_id, r_wins, g_wins, fails, win_rate, ts_ms],
    )
    .map_err(map_rusqlite_error)?;
    sp.commit().map_err(map_rusqlite_error)?;

    Ok(HarnessRoutingPriorDto {
        domain_key: domain_key.to_owned(),
        harness,
        model_id: model_id.to_owned(),
        rescue_wins: u32::try_from(r_wins.max(0)).unwrap_or(0),
        golden_oneshots: u32::try_from(g_wins.max(0)).unwrap_or(0),
        failures: u32::try_from(fails.max(0)).unwrap_or(0),
        win_rate,
        updated_at_ms: ts_ms,
    })
}

pub(crate) fn list_learning_items_conn(
    conn: &Connection,
    scope: Option<LearningScope>,
    project_id: Option<&str>,
) -> Result<Vec<LearningItemDto>, DbError> {
    let mut out = Vec::new();
    match (scope, project_id) {
        (Some(sc), Some(pid)) => {
            let mut stmt = conn
                .prepare_cached(
                    "SELECT item_id, scope, project_id, category, slug, title, content, trigger_globs_json, mount_tier, positive_count, negative_count, bayesian_utility, current_revision, source_project_ids_json, updated_at_ms
                     FROM learning_items
                     WHERE scope = ?1 AND project_id = ?2
                     ORDER BY bayesian_utility DESC, updated_at_ms DESC",
                )
                .map_err(map_rusqlite_error)?;
            let rows = stmt
                .query_map(params![scope_to_str(sc), pid], parse_item_row)
                .map_err(map_rusqlite_error)?;
            for r in rows {
                out.push(r.map_err(map_rusqlite_error)?);
            }
        }
        (Some(sc), None) => {
            let mut stmt = conn
                .prepare_cached(
                    "SELECT item_id, scope, project_id, category, slug, title, content, trigger_globs_json, mount_tier, positive_count, negative_count, bayesian_utility, current_revision, source_project_ids_json, updated_at_ms
                     FROM learning_items
                     WHERE scope = ?1
                     ORDER BY bayesian_utility DESC, updated_at_ms DESC",
                )
                .map_err(map_rusqlite_error)?;
            let rows = stmt
                .query_map(params![scope_to_str(sc)], parse_item_row)
                .map_err(map_rusqlite_error)?;
            for r in rows {
                out.push(r.map_err(map_rusqlite_error)?);
            }
        }
        (None, Some(pid)) => {
            let mut stmt = conn
                .prepare_cached(
                    "SELECT item_id, scope, project_id, category, slug, title, content, trigger_globs_json, mount_tier, positive_count, negative_count, bayesian_utility, current_revision, source_project_ids_json, updated_at_ms
                     FROM learning_items
                     WHERE scope = 'global' OR project_id = ?1
                     ORDER BY bayesian_utility DESC, updated_at_ms DESC",
                )
                .map_err(map_rusqlite_error)?;
            let rows = stmt
                .query_map(params![pid], parse_item_row)
                .map_err(map_rusqlite_error)?;
            for r in rows {
                out.push(r.map_err(map_rusqlite_error)?);
            }
        }
        (None, None) => {
            let mut stmt = conn
                .prepare_cached(
                    "SELECT item_id, scope, project_id, category, slug, title, content, trigger_globs_json, mount_tier, positive_count, negative_count, bayesian_utility, current_revision, source_project_ids_json, updated_at_ms
                     FROM learning_items
                     ORDER BY bayesian_utility DESC, updated_at_ms DESC",
                )
                .map_err(map_rusqlite_error)?;
            let rows = stmt
                .query_map([], parse_item_row)
                .map_err(map_rusqlite_error)?;
            for r in rows {
                out.push(r.map_err(map_rusqlite_error)?);
            }
        }
    }
    Ok(out)
}

pub(crate) fn list_learning_revisions_conn(
    conn: &Connection,
    item_id: &str,
) -> Result<Vec<LearningRevisionDto>, DbError> {
    let mut stmt = conn
        .prepare_cached(
            "SELECT revision_id, item_id, revision_no, op, prev_content, next_content, reason, created_at_ms
             FROM learning_revisions
             WHERE item_id = ?1
             ORDER BY revision_no DESC",
        )
        .map_err(map_rusqlite_error)?;
    let rows = stmt
        .query_map(params![item_id], parse_revision_row)
        .map_err(map_rusqlite_error)?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(map_rusqlite_error)?);
    }
    Ok(out)
}

pub(crate) fn list_learning_episodes_conn(
    conn: &Connection,
    status: Option<LearningEpisodeStatus>,
    limit: u32,
) -> Result<Vec<LearningEpisodeDto>, DbError> {
    let cap = i64::from(limit.clamp(1, 500));
    let mut out = Vec::new();
    if let Some(st) = status {
        let mut stmt = conn
            .prepare_cached(
                "SELECT episode_id, project_id, task_id, signal, weight, sanitized_text, status, created_at_ms
                 FROM learning_episodes
                 WHERE status = ?1
                 ORDER BY created_at_ms DESC
                 LIMIT ?2",
            )
            .map_err(map_rusqlite_error)?;
        let rows = stmt
            .query_map(params![status_to_str(st), cap], parse_episode_row)
            .map_err(map_rusqlite_error)?;
        for r in rows {
            out.push(r.map_err(map_rusqlite_error)?);
        }
    } else {
        let mut stmt = conn
            .prepare_cached(
                "SELECT episode_id, project_id, task_id, signal, weight, sanitized_text, status, created_at_ms
                 FROM learning_episodes
                 ORDER BY created_at_ms DESC
                 LIMIT ?1",
            )
            .map_err(map_rusqlite_error)?;
        let rows = stmt
            .query_map(params![cap], parse_episode_row)
            .map_err(map_rusqlite_error)?;
        for r in rows {
            out.push(r.map_err(map_rusqlite_error)?);
        }
    }
    Ok(out)
}

pub(crate) fn pending_episode_weight_for_task_conn(
    conn: &Connection,
    task_id: &str,
) -> Result<u32, DbError> {
    let total: i64 = conn
        .query_row(
            "SELECT COALESCE(SUM(weight), 0) FROM learning_episodes WHERE task_id = ?1 AND status = 'pending'",
            params![task_id],
            |r| r.get(0),
        )
        .map_err(map_rusqlite_error)?;
    Ok(u32::try_from(total.max(0)).unwrap_or(u32::MAX))
}

pub(crate) fn list_harness_routing_priors_conn(
    conn: &Connection,
    domain_key: Option<&str>,
) -> Result<Vec<HarnessRoutingPriorDto>, DbError> {
    let mut out = Vec::new();
    if let Some(dk) = domain_key {
        let mut stmt = conn
            .prepare_cached(
                "SELECT domain_key, harness, model_id, rescue_wins, golden_oneshots, failures, win_rate, updated_at_ms
                 FROM harness_routing_priors
                 WHERE domain_key = ?1
                 ORDER BY win_rate DESC, updated_at_ms DESC",
            )
            .map_err(map_rusqlite_error)?;
        let rows = stmt
            .query_map(params![dk], |r| {
                let h_s: String = r.get(1)?;
                Ok(HarnessRoutingPriorDto {
                    domain_key: r.get(0)?,
                    harness: parse_harness(&h_s),
                    model_id: r.get(2)?,
                    rescue_wins: u32::try_from(r.get::<_, i64>(3)?.max(0)).unwrap_or(0),
                    golden_oneshots: u32::try_from(r.get::<_, i64>(4)?.max(0)).unwrap_or(0),
                    failures: u32::try_from(r.get::<_, i64>(5)?.max(0)).unwrap_or(0),
                    win_rate: r.get(6)?,
                    updated_at_ms: r.get(7)?,
                })
            })
            .map_err(map_rusqlite_error)?;
        for r in rows {
            out.push(r.map_err(map_rusqlite_error)?);
        }
    } else {
        let mut stmt = conn
            .prepare_cached(
                "SELECT domain_key, harness, model_id, rescue_wins, golden_oneshots, failures, win_rate, updated_at_ms
                 FROM harness_routing_priors
                 ORDER BY win_rate DESC, updated_at_ms DESC",
            )
            .map_err(map_rusqlite_error)?;
        let rows = stmt
            .query_map([], |r| {
                let h_s: String = r.get(1)?;
                Ok(HarnessRoutingPriorDto {
                    domain_key: r.get(0)?,
                    harness: parse_harness(&h_s),
                    model_id: r.get(2)?,
                    rescue_wins: u32::try_from(r.get::<_, i64>(3)?.max(0)).unwrap_or(0),
                    golden_oneshots: u32::try_from(r.get::<_, i64>(4)?.max(0)).unwrap_or(0),
                    failures: u32::try_from(r.get::<_, i64>(5)?.max(0)).unwrap_or(0),
                    win_rate: r.get(6)?,
                    updated_at_ms: r.get(7)?,
                })
            })
            .map_err(map_rusqlite_error)?;
        for r in rows {
            out.push(r.map_err(map_rusqlite_error)?);
        }
    }
    Ok(out)
}

pub(crate) fn get_self_evolution_config_conn(
    conn: &Connection,
) -> Result<SelfEvolutionConfigDto, DbError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT config_json FROM self_evolution_config WHERE id = 1",
            [],
            |r| r.get(0),
        )
        .optional()
        .map_err(map_rusqlite_error)?;
    Ok(raw
        .as_deref()
        .and_then(|s| serde_json::from_str::<SelfEvolutionConfigDto>(s).ok())
        .unwrap_or_default())
}

#[derive(Debug, Clone, PartialEq)]
pub enum UpdateSelfEvolutionConfigOutcome {
    Applied {
        config: Box<SelfEvolutionConfigDto>,
        envelope: Box<EventEnvelope>,
    },
    Duplicate {
        result_seq: u64,
    },
}

pub(crate) fn put_self_evolution_config_tx(
    tx: &Connection,
    cfg: &SelfEvolutionConfigDto,
) -> Result<(), DbError> {
    let json = serde_json::to_string(cfg)
        .map_err(|e| DbError::WriteFailed(format!("serialize self_evolution_config: {e}")))?;
    tx.execute(
        "INSERT INTO self_evolution_config(id, config_json, updated_at_ms)
         VALUES (1, ?1, ?2)
         ON CONFLICT(id) DO UPDATE SET
            config_json = excluded.config_json,
            updated_at_ms = excluded.updated_at_ms",
        params![json, cfg.updated_at_ms],
    )
    .map_err(map_rusqlite_error)?;
    Ok(())
}

pub(crate) fn update_self_evolution_config_idempotent_tx(
    tx: &mut Transaction<'_>,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    mut cfg: SelfEvolutionConfigDto,
    ts_ms: i64,
) -> Result<UpdateSelfEvolutionConfigOutcome, DbError> {
    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    if let Some(result_seq) = check_cmd_dedup_tx(&sp, cmd_id)? {
        return Ok(UpdateSelfEvolutionConfigOutcome::Duplicate { result_seq });
    }
    cfg.updated_at_ms = ts_ms;
    put_self_evolution_config_tx(&sp, &cfg)?;
    let env = append_event_log_in_tx(
        &sp,
        host_id,
        None,
        None,
        None,
        ts_ms,
        Some(cmd_id),
        DomainEvent::SelfEvolutionConfigUpdated {
            config: Box::new(cfg.clone()),
        },
    )?;
    record_cmd_dedup_tx(&sp, cmd_id, client_pubkey, env.event_seq, ts_ms)?;
    sp.commit().map_err(map_rusqlite_error)?;
    Ok(UpdateSelfEvolutionConfigOutcome::Applied {
        config: Box::new(cfg),
        envelope: Box::new(env),
    })
}

pub(crate) fn mark_learning_episodes_status_tx(
    tx: &mut Transaction<'_>,
    episode_ids: &[String],
    next_status: LearningEpisodeStatus,
) -> Result<u32, DbError> {
    if episode_ids.is_empty() {
        return Ok(0);
    }
    let sp = tx.savepoint().map_err(map_rusqlite_error)?;
    let st = status_to_str(next_status);
    let mut updated = 0u32;
    for ep_id in episode_ids {
        let rows = sp
            .execute(
                "UPDATE learning_episodes SET status = ?1 WHERE episode_id = ?2",
                params![st, ep_id],
            )
            .map_err(map_rusqlite_error)?;
        updated = updated.saturating_add(u32::try_from(rows).unwrap_or(0));
    }
    sp.commit().map_err(map_rusqlite_error)?;
    Ok(updated)
}

#[cfg(test)]
mod tests {
    use crate::{HostStore, SqliteHostStore};
    use uuid::Uuid;

    #[tokio::test]
    async fn pre_s38_v2_host_db_upgrades_additively_with_system_hidden_and_memory_tables() {
        let dir = std::env::temp_dir().join(format!(
            "cc-db-s38-upg-{}",
            &Uuid::now_v7().simple().to_string()[..8]
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let db_path = dir.join("host.db");

        // Seed pre-S-38 v2.0 DB lacking `tasks.system_hidden` and all 6 System 1 tables.
        {
            let conn = rusqlite::Connection::open(&db_path).expect("open raw sqlite");
            conn.execute_batch(
                "PRAGMA user_version = 2;
                 CREATE TABLE host_meta (host_id TEXT PRIMARY KEY, alias TEXT NOT NULL, os_kind TEXT NOT NULL, managed_clone_root TEXT NOT NULL, last_event_seq INTEGER NOT NULL DEFAULT 0, updated_at_ms INTEGER NOT NULL);
                 CREATE TABLE projects (project_id TEXT PRIMARY KEY, name TEXT NOT NULL, repo_path TEXT NOT NULL UNIQUE, github_repo TEXT, default_branch TEXT NOT NULL DEFAULT 'main', safe_commands_json TEXT NOT NULL DEFAULT '[]', deploy_command TEXT, max_concurrent INTEGER NOT NULL DEFAULT 3, fallback_chain_json TEXT NOT NULL DEFAULT '[]', created_at_ms INTEGER NOT NULL);
                 CREATE TABLE tasks (task_id TEXT PRIMARY KEY, project_id TEXT NOT NULL, title TEXT NOT NULL, work_mode TEXT NOT NULL, branch_name TEXT, base_branch TEXT, worktree_path TEXT, status TEXT NOT NULL, last_turn_seq INTEGER NOT NULL DEFAULT 0, permission_level TEXT NOT NULL DEFAULT 'supervised', session_trust_rules_json TEXT NOT NULL DEFAULT '[]', team_template_json TEXT, default_triple_json TEXT NOT NULL, goal_contract_json TEXT, disposal_policy TEXT NOT NULL DEFAULT 'create_pr', muted_until_ms INTEGER, archived_at_ms INTEGER, created_at_ms INTEGER NOT NULL, updated_at_ms INTEGER NOT NULL);",
            )
            .expect("seed pre-s38 schema");
        }

        let store = SqliteHostStore::open_file(&db_path, "host-upg").expect("upgrade open_file");
        assert!(store.list_tasks(None).await.expect("list_tasks").is_empty());
        assert!(
            store
                .list_learning_items(None, None)
                .await
                .expect("list_learning_items")
                .is_empty()
        );
        let cfg = store.get_self_evolution_config().await.expect("default cfg");
        assert!(cfg.enabled);
        assert_eq!(cfg.cron_expr, cc_protocol::LEARNING_DEFAULT_CRON_EXPR);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
