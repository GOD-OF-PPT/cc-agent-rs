//! System 1 Asynchronous Memory Distillation, Independent 3-Tier Model Rotation,
//! Zero-Discard Guard, Hidden Carrier Auto-Handoff & *MGM* Routing Engine (`S-39` / `FD-8 §8.2`).
//!
//! Hard invariants enforced here:
//! - Independent 3-tier model rotation (`Tier 1 primary < 95%` -> `Tier 2 <= 5 fallbacks` -> `Tier 3 host spare pool`),
//!   NEVER mutating the user's primary distiller or task executor binding;
//! - Zero-output zero-discard guard: if a distillation turn yields `mcp_write_count == 0 && !explicitly_triaged`,
//!   `pending` episodes are NEVER marked `skipped` — the engine automatically advances to the next healthy slot and,
//!   if all tiers exhaust, leaves all `pending` episodes intact while returning `ErrorCode::DistillationAllModelsExhausted`;
//! - Single-Flight per-Host concurrency coalescing (`croner` + manual triggers share one in-flight run);
//! - Hidden carrier task (`tasks.system_hidden = true`) rotating session every `>= 8` turns (`LEARNING_DISTILLATION_HANDOFF_TURNS`);
//! - Non-intrusive Composer *MGM* routing suggestions (`samples >= 3`).

use crate::cron_scheduler::{CronTimezoneMode, next_cron_fire_after_ms, parse_five_field_cron};
use crate::memory_kernel::{
    assemble_turn1_memory_preamble, execute_upsert_learning_item, neutralize_embedded_slash_commands,
};
use cc_crypto::SecretRedactor;
use cc_db::{
    HostMutation, HostStore, UpdateSelfEvolutionConfigOutcome, UpsertLearningItemOutcome,
};
use cc_protocol::{
    AppError, DistillationRunStatus, DistillationRunSummaryDto, DistillationTriggerKind,
    DomainEvent, EffortLevel, ErrorCode, EventEnvelope, ExecutorTriple, HarnessKind,
    HarnessRoutingPriorDto, HostDoctorReport, HostToolAuthState, HostToolKind, HostToolProbeItem,
    LEARNING_DISTILLATION_HANDOFF_TURNS, LEARNING_DISTILLATION_MAX_FALLBACKS, LearningCategory,
    LearningEpisodeDto, LearningEpisodeSignal, LearningEpisodeStatus, LearningItemUpsertInput,
    LearningMountTier, LearningScope, MgmRoutingSuggestionDto, PermissionLevel, QuotaHealth,
    QuotaSnapshotDto, SelfEvolutionConfigDto, SelfEvolutionSnapshotDto, TaskStatus, WorkMode,
};
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use tokio::sync::{Mutex, broadcast};
use uuid::Uuid;

/// Hard quota ceiling (`< 95%`) for Tier 1 / Tier 2 distillation model eligibility (`FD-8 §8.2`).
pub const DISTILLATION_PRIMARY_QUOTA_CEILING_PCT: f32 = 95.0;
/// Spare-pool quota ceiling (`< 80%`) for Tier 3 host spare pool eligibility (`FD-8 §8.2`).
pub const DISTILLATION_SPARE_QUOTA_CEILING_PCT: f32 = 80.0;
/// Minimum historical samples required before emitting an *MGM* Composer routing suggestion (`S-39 §三`).
pub const MGM_MIN_SAMPLE_COUNT: u32 = 3;
/// Synthetic task ID prefix for the hidden System 1 distillation carrier (`tasks.system_hidden = 1`).
pub const HIDDEN_DISTILLER_CARRIER_TASK_PREFIX: &str = "sys-mem-distiller";

/// One resolved candidate slot along the 3-tier distillation rotation chain (`FD-8 §8.2`).
#[derive(Debug, Clone, PartialEq)]
pub struct DistillationSlotCandidate {
    pub triple: ExecutorTriple,
    /// `1` = Primary distiller, `2` = Configured fallback chain (`<= 5`), `3` = Host spare pool.
    pub tier: u8,
    pub channel_id: Option<String>,
    pub usage_pct: f32,
}

/// Result returned by executing one distillation slot attempt.
#[derive(Debug, Clone, Default)]
pub struct DistillationSlotAttempt {
    pub upserted_items: Vec<LearningItemUpsertInput>,
    /// Must ONLY be `true` when the distiller explicitly confirmed all pending episodes are
    /// pure noise/duplicates requiring no new memory items (`FD-8 §8.2` zero-discard guard).
    pub explicitly_triaged: bool,
}

/// Injectable slot execution seam allowing deterministic vertical TDD of 3-tier rotation,
/// 0-writeback zero-discard guards, and all-exhausted recovery (`CS-08`).
pub trait DistillationSlotRunner: Send + Sync {
    fn execute_slot<'a>(
        &'a self,
        candidate: &'a DistillationSlotCandidate,
        episodes: &'a [LearningEpisodeDto],
        carrier_task_id: &'a str,
        carrier_turn_count: u32,
        rotated_handoff: bool,
    ) -> Pin<Box<dyn Future<Output = Result<DistillationSlotAttempt, AppError>> + Send + 'a>>;
}

/// Default local structured distiller used when running without an external LLM override:
/// converts high-signal sanitized episodes into clean deduplicated `LearningItemUpsertInput` drafts.
#[derive(Debug, Default)]
pub struct DefaultStructuredDistiller;

impl DistillationSlotRunner for DefaultStructuredDistiller {
    fn execute_slot<'a>(
        &'a self,
        _candidate: &'a DistillationSlotCandidate,
        episodes: &'a [LearningEpisodeDto],
        _carrier_task_id: &'a str,
        _carrier_turn_count: u32,
        _rotated_handoff: bool,
    ) -> Pin<Box<dyn Future<Output = Result<DistillationSlotAttempt, AppError>> + Send + 'a>> {
        let mut drafts = Vec::new();
        let mut seen_slugs: Vec<String> = Vec::new();
        for ep in episodes {
            let text = ep.sanitized_text.trim();
            if text.is_empty() {
                continue;
            }
            let (scope, category, mount_tier, prefix) = match ep.signal {
                LearningEpisodeSignal::TurnRollback
                | LearningEpisodeSignal::InterruptRedirect
                | LearningEpisodeSignal::PlanRejected
                | LearningEpisodeSignal::ApprovalDeniedWithNote => (
                    LearningScope::Global,
                    LearningCategory::DefectGuardrail,
                    LearningMountTier::CoreTurn1,
                    "guardrail",
                ),
                LearningEpisodeSignal::MidTurnSteer | LearningEpisodeSignal::UserCorrection => (
                    LearningScope::Global,
                    LearningCategory::ExpressionDefect,
                    LearningMountTier::CoreTurn1,
                    "intent",
                ),
                LearningEpisodeSignal::DiffBatchRework => {
                    if ep.project_id.is_some() {
                        (
                            LearningScope::Project,
                            LearningCategory::ProjectRule,
                            LearningMountTier::DomainTriggered,
                            "review-rule",
                        )
                    } else {
                        (
                            LearningScope::Global,
                            LearningCategory::DefectGuardrail,
                            LearningMountTier::CoreTurn1,
                            "review-rule",
                        )
                    }
                }
                LearningEpisodeSignal::GoldenOneShot
                | LearningEpisodeSignal::ManualExecutorOverride => (
                    LearningScope::Global,
                    LearningCategory::PersonaStyle,
                    LearningMountTier::CoreTurn1,
                    "style",
                ),
            };
            let slug = derive_clean_learning_slug(prefix, &ep.episode_id);
            if seen_slugs.iter().any(|s| s == &slug) {
                continue;
            }
            seen_slugs.push(slug.clone());
            let title_snippet: String = text.chars().take(36).collect();
            drafts.push(LearningItemUpsertInput {
                item_id: None,
                scope,
                project_id: if scope == LearningScope::Project {
                    ep.project_id.clone()
                } else {
                    None
                },
                category,
                slug,
                title: format!("沉淀规则：{}", title_snippet.trim()),
                content: text.to_owned(),
                trigger_globs: Vec::new(),
                mount_tier: Some(mount_tier),
                reason: Some(format!("distilled_from_{}", ep.episode_id)),
                source_project_id: ep.project_id.clone(),
            });
            if drafts.len() >= 4 {
                break;
            }
        }
        Box::pin(async move {
            Ok(DistillationSlotAttempt {
                upserted_items: drafts,
                explicitly_triaged: false,
            })
        })
    }
}

fn derive_clean_learning_slug(prefix: &str, episode_id: &str) -> String {
    let mut suffix = String::new();
    for b in episode_id.bytes() {
        if b.is_ascii_lowercase() || b.is_ascii_digit() {
            suffix.push(b as char);
        } else if b.is_ascii_uppercase() {
            suffix.push((b as char).to_ascii_lowercase());
        }
        if suffix.len() >= 12 {
            break;
        }
    }
    if suffix.is_empty() {
        suffix.push_str("auto");
    }
    let clean_prefix: String = prefix
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-')
        .collect();
    let slug = format!(
        "{}-{}",
        if clean_prefix.is_empty() {
            "rule"
        } else {
            &clean_prefix
        },
        suffix
    );
    slug.trim_matches('-').to_owned()
}

/// Shared synchronous Single-Flight slot type (`S-39 §4.2`).
pub type DistillationInFlightSlot = Arc<
    std::sync::Mutex<Option<broadcast::Sender<Result<DistillationRunSummaryDto, AppError>>>>,
>;

/// Runtime Single-Flight + hidden carrier state owned per Host inside `MinimalTaskStreamPump` (`S-39`).
///
/// Uses a dedicated `std::sync::Mutex` for the in-flight broadcast sender so a true synchronous
/// RAII `Drop` guard (`SingleFlightResetGuard`) guarantees the lock is released even when the
/// leader future is cancelled or dropped mid-`.await`.
pub struct MemoryDistillerRuntimeState {
    pub in_flight: DistillationInFlightSlot,
    pub carrier_task_id: Option<String>,
    pub carrier_turn_count: u32,
    pub last_distillation: Option<DistillationRunSummaryDto>,
    pub last_cron_fire_ms: Option<i64>,
}

impl Default for MemoryDistillerRuntimeState {
    fn default() -> Self {
        Self {
            in_flight: Arc::new(std::sync::Mutex::new(None)),
            carrier_task_id: None,
            carrier_turn_count: 0,
            last_distillation: None,
            last_cron_fire_ms: None,
        }
    }
}

struct SingleFlightResetGuard {
    in_flight: DistillationInFlightSlot,
    armed: bool,
}

impl SingleFlightResetGuard {
    fn disarm_and_take(
        mut self,
    ) -> Option<broadcast::Sender<Result<DistillationRunSummaryDto, AppError>>> {
        self.armed = false;
        self.in_flight.lock().ok().and_then(|mut g| g.take())
    }
}

impl Drop for SingleFlightResetGuard {
    fn drop(&mut self) {
        if self.armed
            && let Ok(mut g) = self.in_flight.lock()
        {
            // Dropping the Sender immediately wakes any coalesced subscribers so they never deadlock.
            let _ = g.take();
        }
    }
}

/// Strictly validates a System 1 `SelfEvolutionConfigDto` before persistence (`S-39 §二/§三`).
pub fn validate_self_evolution_config(
    cfg: &SelfEvolutionConfigDto,
    host_id: Option<&str>,
) -> Result<(), AppError> {
    if cfg.fallback_distillers.len() > LEARNING_DISTILLATION_MAX_FALLBACKS {
        return Err(AppError::from_code(
            ErrorCode::InvalidHostSettings,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("备选轮转链最多配置 5 个模型槽位"));
    }
    if let Some(ref primary) = cfg.primary_distiller
        && primary.model_id.trim().is_empty()
    {
        return Err(AppError::from_code(
            ErrorCode::InvalidHostSettings,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("主洗炼模型 ID 不可为空"));
    }
    for fb in &cfg.fallback_distillers {
        if fb.model_id.trim().is_empty() {
            return Err(AppError::from_code(
                ErrorCode::InvalidHostSettings,
                host_id.map(str::to_owned),
                None,
            )
            .with_summary("备选轮转槽模型 ID 不可为空"));
        }
    }
    parse_five_field_cron(&cfg.cron_expr, host_id)?;
    if cfg.idle_trigger_secs < 10 {
        return Err(AppError::from_code(
            ErrorCode::InvalidHostSettings,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("空闲触发秒数须 >= 10 秒"));
    }
    if cfg.min_pending_weight < 1 {
        return Err(AppError::from_code(
            ErrorCode::InvalidHostSettings,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("最小累积权重阈值须 >= 1"));
    }
    Ok(())
}

fn tool_kind_for_harness(harness: HarnessKind) -> HostToolKind {
    match harness {
        HarnessKind::Claude => HostToolKind::Claude,
        HarnessKind::Agy => HostToolKind::Agy,
        HarnessKind::Codex => HostToolKind::Codex,
        HarnessKind::Droid => HostToolKind::Droid,
    }
}

fn default_spare_model_for_harness(
    harness: HarnessKind,
    doctor: Option<&HostDoctorReport>,
) -> String {
    if let Some(doc) = doctor
        && let Some(m) = doc
            .discovered_models
            .iter()
            .find(|m| m.harness == harness && !m.canonical_id.trim().is_empty())
    {
        return m.canonical_id.clone();
    }
    match harness {
        HarnessKind::Claude => "claude-sonnet-4-6".to_owned(),
        HarnessKind::Codex => "gpt-5.4".to_owned(),
        HarnessKind::Agy => "gemini-2.5-pro".to_owned(),
        HarnessKind::Droid => "claude-sonnet-4-6".to_owned(),
    }
}

fn is_harness_available_in_doctor(harness: HarnessKind, doctor: Option<&HostDoctorReport>) -> bool {
    let Some(doc) = doctor else {
        return true;
    };
    let Ok(items) = serde_json::from_str::<Vec<HostToolProbeItem>>(&doc.tools_json) else {
        return true;
    };
    let target = tool_kind_for_harness(harness);
    match items.into_iter().find(|it| it.tool == target) {
        Some(probe) => probe.installed && probe.auth_state != HostToolAuthState::AuthRequired,
        None => true,
    }
}

fn best_quota_for_harness(
    harness: HarnessKind,
    quotas: &[QuotaSnapshotDto],
    ceiling_pct: f32,
) -> Option<(Option<String>, f32)> {
    let matching: Vec<&QuotaSnapshotDto> =
        quotas.iter().filter(|q| q.harness == harness).collect();
    if matching.is_empty() {
        // No quota telemetry reported yet -> conservatively allow Tier 1/2 at 0% reported usage.
        return if ceiling_pct >= DISTILLATION_PRIMARY_QUOTA_CEILING_PCT {
            Some((None, 0.0))
        } else {
            None
        };
    }
    matching
        .into_iter()
        .filter(|q| q.usage_pct < ceiling_pct && q.health != QuotaHealth::Exhausted)
        .min_by(|a, b| a.usage_pct.total_cmp(&b.usage_pct))
        .map(|q| (Some(q.channel_id.clone()), q.usage_pct))
}

/// Resolves the ordered 3-tier distillation rotation chain (`FD-8 §8.2`) WITHOUT ever mutating
/// the user's configured `primary_distiller` or task executor binding.
pub fn select_distillation_candidates(
    cfg: &SelfEvolutionConfigDto,
    default_triple: &ExecutorTriple,
    quotas: &[QuotaSnapshotDto],
    doctor: Option<&HostDoctorReport>,
) -> Vec<DistillationSlotCandidate> {
    let mut candidates: Vec<DistillationSlotCandidate> = Vec::new();
    let mut push_unique = |cand: DistillationSlotCandidate| {
        if !candidates.iter().any(|existing| {
            existing.triple.harness == cand.triple.harness
                && existing.triple.model_id == cand.triple.model_id
        }) {
            candidates.push(cand);
        }
    };

    // Tier 1: Primary distillation model (`usage < 95%` & healthy)
    let primary = cfg
        .primary_distiller
        .clone()
        .unwrap_or_else(|| default_triple.clone());
    if is_harness_available_in_doctor(primary.harness, doctor)
        && let Some((channel_id, usage_pct)) = best_quota_for_harness(
            primary.harness,
            quotas,
            DISTILLATION_PRIMARY_QUOTA_CEILING_PCT,
        )
    {
        push_unique(DistillationSlotCandidate {
            triple: primary,
            tier: 1,
            channel_id,
            usage_pct,
        });
    }

    // Tier 2: Up to 5 user-configured fallback ExecutorTriples (`usage < 95%` & healthy)
    for fb in cfg
        .fallback_distillers
        .iter()
        .take(LEARNING_DISTILLATION_MAX_FALLBACKS)
    {
        if is_harness_available_in_doctor(fb.harness, doctor)
            && let Some((channel_id, usage_pct)) = best_quota_for_harness(
                fb.harness,
                quotas,
                DISTILLATION_PRIMARY_QUOTA_CEILING_PCT,
            )
        {
            push_unique(DistillationSlotCandidate {
                triple: fb.clone(),
                tier: 2,
                channel_id,
                usage_pct,
            });
        }
    }

    // Tier 3: Optional Host spare healthy subscription pool (`usage < 80%`, `QuotaHealth::Healthy`)
    if cfg.allow_host_spare_pool {
        let mut spares: Vec<&QuotaSnapshotDto> = quotas
            .iter()
            .filter(|q| {
                q.usage_pct < DISTILLATION_SPARE_QUOTA_CEILING_PCT
                    && q.health == QuotaHealth::Healthy
            })
            .collect();
        spares.sort_by(|a, b| a.usage_pct.total_cmp(&b.usage_pct));
        for spare in spares {
            if !is_harness_available_in_doctor(spare.harness, doctor) {
                continue;
            }
            let model_id = default_spare_model_for_harness(spare.harness, doctor);
            push_unique(DistillationSlotCandidate {
                triple: ExecutorTriple {
                    harness: spare.harness,
                    model_id,
                    effort: EffortLevel::Medium,
                },
                tier: 3,
                channel_id: Some(spare.channel_id.clone()),
                usage_pct: spare.usage_pct,
            });
        }
    }

    candidates
}

/// Evaluates Trigger #2 (`FD-8 §8.2`): pending weight `>= min_pending_weight` AND idle `>= idle_trigger_secs`.
pub fn should_trigger_idle_weight_distillation(
    pending_weight: u32,
    idle_secs: u64,
    cfg: &SelfEvolutionConfigDto,
) -> bool {
    cfg.enabled
        && pending_weight >= cfg.min_pending_weight
        && idle_secs >= u64::from(cfg.idle_trigger_secs)
}

/// Evaluates Trigger #3 (`FD-8 §8.2`): local `croner` schedule (default `30 * * * *`) due tick.
pub fn should_trigger_cron_distillation(
    cfg: &SelfEvolutionConfigDto,
    last_fire_ms: Option<i64>,
    now_ms: i64,
    tz: CronTimezoneMode,
) -> bool {
    if !cfg.enabled {
        return false;
    }
    let Ok(cron) = parse_five_field_cron(&cfg.cron_expr, None) else {
        return false;
    };
    let anchor = last_fire_ms.unwrap_or_else(|| now_ms.saturating_sub(60 * 60 * 1000));
    match next_cron_fire_after_ms(&cron, anchor, tz) {
        Some(next_ms) => next_ms <= now_ms,
        None => false,
    }
}

/// Computes a non-intrusive Composer *MGM* cross-Harness routing suggestion from real
/// `harness_routing_priors` (`samples >= 3`) when a healthy alternative beats the current triple (`S-39 §三`).
pub fn compute_mgm_routing_suggestion(
    priors: &[HarnessRoutingPriorDto],
    preferred_domain: Option<&str>,
    current_triple: Option<&ExecutorTriple>,
    quotas: &[QuotaSnapshotDto],
    doctor: Option<&HostDoctorReport>,
    redactor: &SecretRedactor,
) -> Option<MgmRoutingSuggestionDto> {
    let sample_count_of = |p: &HarnessRoutingPriorDto| -> u32 {
        p.rescue_wins
            .saturating_add(p.golden_oneshots)
            .saturating_add(p.failures)
    };

    let mut eligible: Vec<&HarnessRoutingPriorDto> = priors
        .iter()
        .filter(|p| {
            sample_count_of(p) >= MGM_MIN_SAMPLE_COUNT
                && is_harness_available_in_doctor(p.harness, doctor)
                && best_quota_for_harness(
                    p.harness,
                    quotas,
                    DISTILLATION_PRIMARY_QUOTA_CEILING_PCT,
                )
                .is_some()
        })
        .collect();
    if eligible.is_empty() {
        return None;
    }

    if let Some(dom) = preferred_domain
        && !dom.trim().is_empty()
    {
        let dom_matches: Vec<&HarnessRoutingPriorDto> = eligible
            .iter()
            .copied()
            .filter(|p| p.domain_key.eq_ignore_ascii_case(dom.trim()))
            .collect();
        if !dom_matches.is_empty() {
            eligible = dom_matches;
        }
    }

    eligible.sort_by(|a, b| {
        b.win_rate
            .total_cmp(&a.win_rate)
            .then_with(|| sample_count_of(b).cmp(&sample_count_of(a)))
            .then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms))
    });

    let best = *eligible.first()?;
    if let Some(cur) = current_triple {
        if cur.harness == best.harness && cur.model_id == best.model_id {
            return None;
        }
        if let Some(cur_prior) = eligible
            .iter()
            .find(|p| p.harness == cur.harness && p.model_id == cur.model_id)
            && cur_prior.win_rate >= best.win_rate
        {
            return None;
        }
    }

    let samples = sample_count_of(best);
    let win_rate_pct = (best.win_rate * 100.0).clamp(0.0, 100.0) as f32;
    let safe_model = redactor.redact(&best.model_id);
    let safe_domain = redactor.redact(&best.domain_key);
    let rationale = format!(
        "在 {} 域历史 {} 次样本中胜率 {:.0}%，建议一键切换为 {}",
        safe_domain, samples, win_rate_pct, safe_model
    );
    Some(MgmRoutingSuggestionDto {
        domain_key: safe_domain,
        recommended_triple: ExecutorTriple {
            harness: best.harness,
            model_id: safe_model,
            effort: EffortLevel::High,
        },
        win_rate_pct,
        sample_count: samples,
        rationale,
    })
}

/// Validates and idempotently persists a `SelfEvolutionConfigDto` update (`S-39 §三/§五`).
#[allow(clippy::too_many_arguments)]
pub async fn execute_update_self_evolution_config<S: HostStore>(
    store: &S,
    redactor: &SecretRedactor,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    mut cfg: SelfEvolutionConfigDto,
    ts_ms: i64,
) -> Result<UpdateSelfEvolutionConfigOutcome, AppError> {
    if let Some(ref mut p) = cfg.primary_distiller {
        p.model_id = redactor.redact(p.model_id.trim());
    }
    for fb in &mut cfg.fallback_distillers {
        fb.model_id = redactor.redact(fb.model_id.trim());
    }
    cfg.cron_expr = redactor.redact(cfg.cron_expr.trim());
    validate_self_evolution_config(&cfg, Some(host_id))?;

    store
        .update_self_evolution_config_idempotent(cmd_id, client_pubkey, cfg, ts_ms)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))
}

async fn ensure_hidden_carrier_task<S: HostStore>(
    store: &S,
    runtime: &Arc<Mutex<MemoryDistillerRuntimeState>>,
    default_triple: &ExecutorTriple,
    now_ms: i64,
) -> (String, u32, bool) {
    let (existing_id, prev_turns) = {
        let guard = runtime.lock().await;
        (guard.carrier_task_id.clone(), guard.carrier_turn_count)
    };

    let carrier_id = if let Some(id) = existing_id {
        id
    } else {
        let new_id = format!("{HIDDEN_DISTILLER_CARRIER_TASK_PREFIX}-{}", Uuid::now_v7());
        if let Ok(projects) = store.list_projects().await
            && let Some(first_proj) = projects.first()
        {
            let _ = store
                .commit_idempotent(
                    Uuid::now_v7(),
                    "system-memory-distiller",
                    HostMutation::CreateTask {
                        task_id: new_id.clone(),
                        project_id: first_proj.project_id.clone(),
                        title: "System 1 隐形洗炼载体".to_owned(),
                        work_mode: WorkMode::Worktree,
                        branch_name: None,
                        base_branch: Some(first_proj.default_branch.clone()),
                        worktree_path: None,
                        status: TaskStatus::Running,
                        permission_level: PermissionLevel::ReadOnly,
                        default_triple: default_triple.clone(),
                        channel_id: None,
                        team_template_json: None,
                        created_at_ms: now_ms,
                        event: DomainEvent::TaskStatusChanged {
                            status: TaskStatus::Running,
                            reason: Some("system_hidden_distiller_carrier".to_owned()),
                        },
                    },
                )
                .await;
            let _ = store.set_task_system_hidden(&new_id, true).await;
        }
        new_id
    };

    // Rotate hidden carrier session cleanly every >= 8 turns (`FD-8 §8.2`) to avoid context drift.
    let (next_turns, rotated_handoff) = if prev_turns >= LEARNING_DISTILLATION_HANDOFF_TURNS {
        (1, true)
    } else {
        (prev_turns.saturating_add(1), false)
    };

    let mut guard = runtime.lock().await;
    guard.carrier_task_id = Some(carrier_id.clone());
    guard.carrier_turn_count = next_turns;
    (carrier_id, next_turns, rotated_handoff)
}

async fn emit_distillation_event<S: HostStore>(
    store: &S,
    broadcast_tx: &broadcast::Sender<EventEnvelope>,
    redactor: &SecretRedactor,
    now_ms: i64,
    mut event: DomainEvent,
) -> Option<u64> {
    redact_distillation_event(&mut event, redactor);
    let commit = store
        .commit_idempotent(
            Uuid::now_v7(),
            "system-memory-distiller",
            HostMutation::AppendEvent {
                project_id: None,
                task_id: None,
                session_id: None,
                ts_ms: now_ms,
                event,
            },
        )
        .await;
    match commit {
        Ok(cc_db::CommitOutcome::Applied { envelope }) => {
            let seq = envelope.event_seq;
            let _ = broadcast_tx.send(*envelope);
            Some(seq)
        }
        Ok(cc_db::CommitOutcome::Duplicate { result_seq }) => Some(result_seq),
        Err(_) => None,
    }
}

pub fn redact_distillation_event(event: &mut DomainEvent, redactor: &SecretRedactor) {
    match event {
        DomainEvent::SelfEvolutionConfigUpdated { config } => {
            if let Some(p) = &mut config.primary_distiller {
                p.model_id = redactor.redact(&p.model_id);
            }
            for fb in &mut config.fallback_distillers {
                fb.model_id = redactor.redact(&fb.model_id);
            }
            config.cron_expr = redactor.redact(&config.cron_expr);
        }
        DomainEvent::MemoryDistillationStarted {
            selected_triple, ..
        } => {
            selected_triple.model_id = redactor.redact(&selected_triple.model_id);
        }
        DomainEvent::MemoryDistillationCompleted { summary } => {
            if let Some(t) = &mut summary.selected_triple {
                t.model_id = redactor.redact(&t.model_id);
            }
            summary.stage_label = redactor.redact(&summary.stage_label);
        }
        _ => {}
    }
}

/// Runs a Single-Flight asynchronous System 1 distillation cycle with independent 3-tier model
/// rotation, hidden carrier auto-handoff (`>= 8` turns), and the zero-output zero-discard guard (`FD-8 §8.2`).
#[allow(clippy::too_many_arguments)]
pub async fn run_single_flight_distillation<S: HostStore>(
    store: &S,
    runner: &dyn DistillationSlotRunner,
    runtime: &Arc<Mutex<MemoryDistillerRuntimeState>>,
    broadcast_tx: &broadcast::Sender<EventEnvelope>,
    redactor: &SecretRedactor,
    learning_home_dir: &Path,
    host_id: &str,
    default_triple: &ExecutorTriple,
    trigger: DistillationTriggerKind,
    project_filter: Option<&str>,
    now_ms: i64,
) -> Result<(DistillationRunSummaryDto, Option<u64>), AppError> {
    // Single-Flight coalescing: if a run is already in flight, subscribe & share its outcome!
    let in_flight_slot = {
        let guard = runtime.lock().await;
        Arc::clone(&guard.in_flight)
    };
    let existing_rx = {
        let mut slot = in_flight_slot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(ref tx) = *slot {
            Some(tx.subscribe())
        } else {
            let (tx, _) = broadcast::channel(4);
            *slot = Some(tx);
            None
        }
    };

    if let Some(mut rx) = existing_rx {
        let shared = rx.recv().await.map_err(|_| {
            AppError::from_code(ErrorCode::InternalError, Some(host_id.to_owned()), None)
                .with_summary("等待在途洗炼轮次结果失败")
        })?;
        return shared.map(|summary| (summary, None));
    }

    // True synchronous RAII Drop guard guarantees `in_flight` is cleared even if this future is
    // cancelled/dropped mid-`.await` (`S-39 §4.2`).
    let reset_guard = SingleFlightResetGuard {
        in_flight: in_flight_slot,
        armed: true,
    };

    let res = execute_distillation_body(
        store,
        runner,
        runtime,
        broadcast_tx,
        redactor,
        learning_home_dir,
        host_id,
        default_triple,
        trigger,
        project_filter,
        now_ms,
    )
    .await;

    {
        let mut guard = runtime.lock().await;
        if trigger == DistillationTriggerKind::CronScheduled {
            guard.last_cron_fire_ms = Some(now_ms);
        }
        if let Ok((ref summary, _)) = res {
            guard.last_distillation = Some(summary.clone());
        }
    }
    if let Some(tx) = reset_guard.disarm_and_take() {
        let broadcast_res = match &res {
            Ok((summary, _)) => Ok(summary.clone()),
            Err(err) => Err(err.clone()),
        };
        let _ = tx.send(broadcast_res);
    }

    res
}

#[allow(clippy::too_many_arguments)]
async fn execute_distillation_body<S: HostStore>(
    store: &S,
    runner: &dyn DistillationSlotRunner,
    runtime: &Arc<Mutex<MemoryDistillerRuntimeState>>,
    broadcast_tx: &broadcast::Sender<EventEnvelope>,
    redactor: &SecretRedactor,
    learning_home_dir: &Path,
    host_id: &str,
    default_triple: &ExecutorTriple,
    trigger: DistillationTriggerKind,
    project_filter: Option<&str>,
    now_ms: i64,
) -> Result<(DistillationRunSummaryDto, Option<u64>), AppError> {
    let run_id = format!("dist-{}", Uuid::now_v7());
    let cfg = store
        .get_self_evolution_config()
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;

    let all_pending = store
        .list_learning_episodes(Some(LearningEpisodeStatus::Pending), 200)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    let pending: Vec<LearningEpisodeDto> = match project_filter {
        Some(pid) if !pid.trim().is_empty() => all_pending
            .into_iter()
            .filter(|e| e.project_id.as_deref().is_none_or(|p| p == pid))
            .collect(),
        _ => all_pending,
    };

    if pending.is_empty() {
        let summary = DistillationRunSummaryDto {
            run_id,
            trigger,
            status: DistillationRunStatus::NoopEmpty,
            selected_triple: None,
            tier_used: 0,
            carrier_task_id: None,
            carrier_turn_count: 0,
            rotated_handoff: false,
            processed_episodes: 0,
            upserted_items: 0,
            pending_episodes_remaining: 0,
            stage_label: "当前暂无待洗炼物料".to_owned(),
            error_code: None,
            started_at_ms: now_ms,
            completed_at_ms: Some(now_ms),
        };
        let seq = emit_distillation_event(
            store,
            broadcast_tx,
            redactor,
            now_ms,
            DomainEvent::MemoryDistillationCompleted {
                summary: Box::new(summary.clone()),
            },
        )
        .await;
        return Ok((summary, seq));
    }

    let quotas: Vec<QuotaSnapshotDto> = store
        .list_quota_snapshots()
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|q| QuotaSnapshotDto {
            harness: q.harness,
            channel_id: q.channel_id,
            usage_pct: q.usage_pct,
            health: q.health,
            resets_at_ms: q.resets_at_ms,
            updated_at_ms: q.updated_at_ms,
        })
        .collect();
    let doctor = store.get_host_doctor_report().await.ok().flatten();
    let candidates = select_distillation_candidates(&cfg, default_triple, &quotas, doctor.as_ref());

    let pending_count = u32::try_from(pending.len()).unwrap_or(u32::MAX);
    if candidates.is_empty() {
        let summary = DistillationRunSummaryDto {
            run_id,
            trigger,
            status: DistillationRunStatus::Exhausted,
            selected_triple: None,
            tier_used: 0,
            carrier_task_id: None,
            carrier_turn_count: 0,
            rotated_handoff: false,
            processed_episodes: 0,
            upserted_items: 0,
            pending_episodes_remaining: pending_count,
            stage_label: "三层轮转链均无可用额度，待处理物料已无损保留".to_owned(),
            error_code: Some(ErrorCode::DistillationAllModelsExhausted),
            started_at_ms: now_ms,
            completed_at_ms: Some(now_ms),
        };
        {
            let mut guard = runtime.lock().await;
            guard.last_distillation = Some(summary.clone());
        }
        let _ = emit_distillation_event(
            store,
            broadcast_tx,
            redactor,
            now_ms,
            DomainEvent::MemoryDistillationCompleted {
                summary: Box::new(summary),
            },
        )
        .await;
        return Err(AppError::from_code(
            ErrorCode::DistillationAllModelsExhausted,
            Some(host_id.to_owned()),
            None,
        ));
    }

    let (carrier_task_id, carrier_turn_count, rotated_handoff) =
        ensure_hidden_carrier_task(store, runtime, default_triple, now_ms).await;

    let mut last_tier_tried = 0u8;
    let mut last_triple_tried: Option<ExecutorTriple> = None;

    for (idx, candidate) in candidates.iter().enumerate() {
        last_tier_tried = candidate.tier;
        last_triple_tried = Some(candidate.triple.clone());
        let _ = emit_distillation_event(
            store,
            broadcast_tx,
            redactor,
            now_ms,
            DomainEvent::MemoryDistillationStarted {
                run_id: run_id.clone(),
                trigger,
                pending_episodes: pending_count,
                selected_triple: candidate.triple.clone(),
                tier_used: candidate.tier,
            },
        )
        .await;

        let attempt = match runner
            .execute_slot(
                candidate,
                &pending,
                &carrier_task_id,
                carrier_turn_count,
                rotated_handoff,
            )
            .await
        {
            Ok(a) => a,
            Err(_) => {
                // Slot failed (quota/transient/error): NEVER discard pending episodes — try next slot!
                continue;
            }
        };

        let mut mcp_write_count = 0u32;
        for draft in attempt.upserted_items {
            if let Ok(UpsertLearningItemOutcome::Applied { envelopes, .. }) =
                execute_upsert_learning_item(
                    store,
                    redactor,
                    learning_home_dir,
                    host_id,
                    Uuid::now_v7(),
                    "system-memory-distiller",
                    draft,
                    now_ms,
                )
                .await
            {
                mcp_write_count = mcp_write_count.saturating_add(1);
                for mut ev in envelopes {
                    redact_distillation_event(&mut ev.event, redactor);
                    let _ = broadcast_tx.send(ev);
                }
            }
        }

        // CRITICAL ZERO-DISCARD GUARD (`FD-8 §8.2` / `B-08`):
        // If `mcp_write_count == 0 && !attempt.explicitly_triaged`, NEVER mark `pending` as `skipped`!
        if mcp_write_count == 0 && !attempt.explicitly_triaged {
            continue;
        }

        let ep_ids: Vec<String> = pending.iter().map(|e| e.episode_id.clone()).collect();
        let next_status = if mcp_write_count > 0 {
            LearningEpisodeStatus::Distilled
        } else {
            LearningEpisodeStatus::SkippedNoise
        };
        let _ = store
            .mark_learning_episodes_status(ep_ids, next_status)
            .await;

        let remaining = store
            .list_learning_episodes(Some(LearningEpisodeStatus::Pending), 200)
            .await
            .map(|v| u32::try_from(v.len()).unwrap_or(u32::MAX))
            .unwrap_or(0);

        let stage_label = if candidate.tier == 1 {
            format!(
                "已通过主槽位洗炼 {} 条物料，沉淀 {} 条记忆",
                pending_count, mcp_write_count
            )
        } else {
            format!(
                "已通过第 {} 层备选槽位 #{} 洗炼 {} 条物料，沉淀 {} 条记忆",
                candidate.tier,
                idx + 1,
                pending_count,
                mcp_write_count
            )
        };

        let summary = DistillationRunSummaryDto {
            run_id,
            trigger,
            status: DistillationRunStatus::Completed,
            selected_triple: Some(candidate.triple.clone()),
            tier_used: candidate.tier,
            carrier_task_id: Some(carrier_task_id),
            carrier_turn_count,
            rotated_handoff,
            processed_episodes: pending_count,
            upserted_items: mcp_write_count,
            pending_episodes_remaining: remaining,
            stage_label,
            error_code: None,
            started_at_ms: now_ms,
            completed_at_ms: Some(now_ms),
        };
        let seq = emit_distillation_event(
            store,
            broadcast_tx,
            redactor,
            now_ms,
            DomainEvent::MemoryDistillationCompleted {
                summary: Box::new(summary.clone()),
            },
        )
        .await;
        return Ok((summary, seq));
    }

    // All candidate slots across Tier 1 -> Tier 2 -> Tier 3 failed or produced 0 writeback without
    // explicit triage: preserve 100% of `pending` episodes untouched (`FD-8 §8.2`)!
    let summary = DistillationRunSummaryDto {
        run_id,
        trigger,
        status: DistillationRunStatus::Exhausted,
        selected_triple: last_triple_tried,
        tier_used: last_tier_tried,
        carrier_task_id: Some(carrier_task_id),
        carrier_turn_count,
        rotated_handoff,
        processed_episodes: 0,
        upserted_items: 0,
        pending_episodes_remaining: pending_count,
        stage_label: "所有轮转模型均未产出有效写回或额度耗尽，待处理物料已无损保留".to_owned(),
        error_code: Some(ErrorCode::DistillationAllModelsExhausted),
        started_at_ms: now_ms,
        completed_at_ms: Some(now_ms),
    };
    {
        let mut guard = runtime.lock().await;
        guard.last_distillation = Some(summary.clone());
    }
    let _ = emit_distillation_event(
        store,
        broadcast_tx,
        redactor,
        now_ms,
        DomainEvent::MemoryDistillationCompleted {
            summary: Box::new(summary),
        },
    )
    .await;
    Err(AppError::from_code(
        ErrorCode::DistillationAllModelsExhausted,
        Some(host_id.to_owned()),
        None,
    ))
}

/// Builds the full redacted `SelfEvolutionSnapshotDto` read view for Desktop / iOS PWA (`S-39 §五`).
#[allow(clippy::too_many_arguments)]
pub async fn build_self_evolution_snapshot<S: HostStore>(
    store: &S,
    runtime: &Arc<Mutex<MemoryDistillerRuntimeState>>,
    redactor: &SecretRedactor,
    host_id: &str,
    project_id: Option<&str>,
    active_task_id: Option<&str>,
) -> Result<SelfEvolutionSnapshotDto, AppError> {
    let mut config = store
        .get_self_evolution_config()
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    if let Some(ref mut p) = config.primary_distiller {
        p.model_id = redactor.redact(&p.model_id);
    }
    for fb in &mut config.fallback_distillers {
        fb.model_id = redactor.redact(&fb.model_id);
    }
    config.cron_expr = redactor.redact(&config.cron_expr);

    let mut items = store
        .list_learning_items(None, project_id)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    for it in &mut items {
        it.title = neutralize_embedded_slash_commands(&redactor.redact(&it.title));
        it.content = neutralize_embedded_slash_commands(&redactor.redact(&it.content));
        for g in &mut it.trigger_globs {
            *g = neutralize_embedded_slash_commands(&redactor.redact(g));
        }
    }

    let mut recent_episodes = store
        .list_learning_episodes(None, 50)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    for ep in &mut recent_episodes {
        ep.sanitized_text = neutralize_embedded_slash_commands(&redactor.redact(&ep.sanitized_text));
    }

    let pending_all = store
        .list_learning_episodes(Some(LearningEpisodeStatus::Pending), 200)
        .await
        .unwrap_or_default();
    let pending_episode_count = u32::try_from(pending_all.len()).unwrap_or(u32::MAX);
    let pending_weight_sum: u32 = pending_all
        .iter()
        .fold(0u32, |acc, ep| acc.saturating_add(u32::from(ep.weight)));

    let turn1_bundle = assemble_turn1_memory_preamble(
        &items,
        project_id,
        &[],
        "",
        false,
        false,
        redactor,
    );

    let current_triple = if let Some(tid) = active_task_id {
        store
            .get_task(tid)
            .await
            .ok()
            .flatten()
            .map(|t| t.default_triple)
    } else {
        None
    };
    let quotas: Vec<QuotaSnapshotDto> = store
        .list_quota_snapshots()
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|q| QuotaSnapshotDto {
            harness: q.harness,
            channel_id: q.channel_id,
            usage_pct: q.usage_pct,
            health: q.health,
            resets_at_ms: q.resets_at_ms,
            updated_at_ms: q.updated_at_ms,
        })
        .collect();
    let doctor = store.get_host_doctor_report().await.ok().flatten();
    let priors = store
        .list_harness_routing_priors(None)
        .await
        .unwrap_or_default();
    let mgm_suggestion = compute_mgm_routing_suggestion(
        &priors,
        None,
        current_triple.as_ref(),
        &quotas,
        doctor.as_ref(),
        redactor,
    );

    let (distillation_in_flight, mut last_distillation) = {
        let guard = runtime.lock().await;
        let in_flight_now = guard.in_flight.lock().ok().is_some_and(|slot| slot.is_some());
        (in_flight_now, guard.last_distillation.clone())
    };
    if let Some(ref mut last) = last_distillation {
        last.stage_label = redactor.redact(&last.stage_label);
        if let Some(ref mut t) = last.selected_triple {
            t.model_id = redactor.redact(&t.model_id);
        }
    }

    Ok(SelfEvolutionSnapshotDto {
        host_id: host_id.to_owned(),
        config,
        turn1_bundle,
        items,
        recent_episodes,
        pending_episode_count,
        pending_weight_sum,
        distillation_in_flight,
        last_distillation,
        mgm_suggestion,
    })
}
