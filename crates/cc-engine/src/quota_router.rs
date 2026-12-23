//! Equivalence Group (`opus-5.5`), Project Fallback Chain, Three-Level Quota Health,
//! Shared Quota Guard & Deterministic Three-Tier Recovery Target Resolver (`S-20` / `domain-spec.md` §3.1–§3.2).
//!
//! Strictly separates cross-vendor peer `EquivalenceGroup` definitions (`host_settings`) from
//! ordered per-project `fallback_chain` degradation lists (`projects.fallback_chain_json`),
//! enforces `50..=95` warning thresholds, activates low-priority `Supervisor` throttling when
//! subscription utilization enters `Warning` (`>= warning_pct`), and resolves recovery targets
//! strictly in the 3-tier order:
//!   1. Same-Harness healthy standby `Channel` (zero `/handoff` loss)
//!   2. Same `EquivalenceGroup` healthiest ready heterogeneous `Harness`
//!   3. Project `Fallback Chain` first ready non-exhausted `ExecutorTriple`
//!   4. `AllExhausted { earliest_reset_at_ms }`

use cc_protocol::{
    AppError, EffectiveSettings, EffortLevel, EquivalenceGroup, ErrorCode, ExecutorTriple,
    HarnessKind, HostDoctorReport, HostToolAuthState, HostToolKind, HostToolProbeItem,
    QuotaHealth, QuotaSnapshotDto, RecoveryAction, RoleSlot, builtin_equivalence_groups,
};
use std::collections::{BTreeSet, HashSet};

pub const MIN_QUOTA_WARNING_PCT: u8 = 50;
pub const MAX_QUOTA_WARNING_PCT: u8 = 95;
const OPUS_55_EQUIVALENT_IDS: [&str; 3] = ["opus-5.5", "claude-opus-5-5", "claude-opus-5-5-high"];

/// Triggering reason for quota/auth recovery target resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuotaSwitchTrigger {
    RateLimitExhausted,
    AuthExpired,
}

/// Resolution tier explaining *why* a target executor/channel was recommended (`S-20` §一.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuotaResolutionTier {
    /// Tier 1: Same Harness healthy standby subscription `Channel` (zero `/handoff` loss).
    StandbyChannel,
    /// Tier 2: Same `EquivalenceGroup` (e.g. `opus-5.5`) healthiest ready heterogeneous `Harness`.
    EquivalenceGroup {
        group_id: String,
        group_name: String,
    },
    /// Tier 3: First ready non-exhausted step in the project's ordered `fallback_chain`.
    ProjectFallbackChain { step_index: usize },
}

/// Deterministic output of [`resolve_quota_recovery_target`].
#[derive(Debug, Clone, PartialEq)]
pub enum QuotaRecoveryRecommendation {
    SwitchTarget {
        tier: QuotaResolutionTier,
        target: ExecutorTriple,
        channel_id: String,
        usage_pct: f32,
        health: QuotaHealth,
    },
    AllExhausted {
        earliest_reset_at_ms: Option<i64>,
    },
}

/// Live `Shared Quota Guard` status derived from observed `quota_snapshots` and `quota_warning_pct`.
#[derive(Debug, Clone, PartialEq)]
pub struct SharedQuotaGuardStatus {
    pub active: bool,
    pub warning_pct: u8,
    pub highest_usage_pct: f32,
    pub overall_health: QuotaHealth,
    pub affected_channels: Vec<(HarnessKind, String)>,
}

/// Scheduling/throttling directive enforced on background roles while `Shared Quota Guard` is active.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoleQuotaDirective {
    /// Normal priority & cadence (always preserved for manual `Implementer` 1v1 coding unless 100% exhausted).
    FullSpeed,
    /// Active `Shared Quota Guard` throttling for low-priority background roles (`Supervisor`).
    Throttled {
        interval_multiplier: u32,
        min_interval_secs: u64,
        downgrade_effort: Option<EffortLevel>,
        reason: &'static str,
    },
    /// Subscription quota 100% exhausted; pause automated wakeups until reset window or switch.
    PausedQuotaExhausted { earliest_reset_at_ms: Option<i64> },
}

/// Normalizes a channel identifier (empty/whitespace defaults to `"default"`).
pub fn normalize_channel_id(raw: Option<&str>) -> String {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        Some(ch) => ch.to_owned(),
        None => "default".to_owned(),
    }
}

/// Clamps invalid `EffortLevel` values against known Harness capability ceilings (e.g. Codex `Max -> Xhigh`).
pub fn clamp_effort_for_harness(
    harness: HarnessKind,
    model_id: &str,
    effort: EffortLevel,
    doctor: Option<&HostDoctorReport>,
) -> EffortLevel {
    if let Some(report) = doctor
        && let Some(desc) = report.discovered_models.iter().find(|m| {
            m.harness == harness
                && (m.canonical_id.eq_ignore_ascii_case(model_id)
                    || m.aliases
                        .iter()
                        .any(|a| a.eq_ignore_ascii_case(model_id)))
        })
        && !desc.supported_efforts.is_empty()
    {
        if desc.supported_efforts.contains(&effort) {
            return effort;
        }
        const ORDER: [EffortLevel; 5] = [
            EffortLevel::Low,
            EffortLevel::Medium,
            EffortLevel::High,
            EffortLevel::Xhigh,
            EffortLevel::Max,
        ];
        let wanted_idx = ORDER.iter().position(|e| *e == effort).unwrap_or(2);
        for idx in (0..=wanted_idx).rev() {
            if desc.supported_efforts.contains(&ORDER[idx]) {
                return ORDER[idx];
            }
        }
        return desc.supported_efforts[0];
    }

    if harness == HarnessKind::Codex && effort == EffortLevel::Max {
        return EffortLevel::Xhigh;
    }
    effort
}

/// Computes effective `QuotaHealth` against configurable `warning_pct` (`50..=95`, default `80`),
/// honoring window reset expiration when `updated_at_ms < resets_at_ms <= now_ms`.
pub fn compute_effective_quota_health(
    usage_pct: f32,
    reported_health: QuotaHealth,
    warning_pct: u8,
    resets_at_ms: Option<i64>,
    updated_at_ms: i64,
    now_ms: i64,
) -> QuotaHealth {
    if let Some(reset_ts) = resets_at_ms
        && updated_at_ms < reset_ts
        && reset_ts <= now_ms
    {
        return QuotaHealth::Healthy;
    }
    let clean_pct = if usage_pct.is_finite() {
        usage_pct.clamp(0.0, 100.0)
    } else {
        0.0
    };
    let clamped_warn = warning_pct.clamp(MIN_QUOTA_WARNING_PCT, MAX_QUOTA_WARNING_PCT);
    if reported_health == QuotaHealth::Exhausted || clean_pct >= 100.0 {
        QuotaHealth::Exhausted
    } else if clean_pct >= f32::from(clamped_warn) {
        QuotaHealth::Warning
    } else {
        QuotaHealth::Healthy
    }
}

/// Computes effective sanitized usage percentage (returns `0.0` if window already reset).
pub fn effective_usage_pct(snapshot: &QuotaSnapshotDto, now_ms: i64) -> f32 {
    if let Some(reset_ts) = snapshot.resets_at_ms
        && snapshot.updated_at_ms < reset_ts
        && reset_ts <= now_ms
    {
        return 0.0;
    }
    if snapshot.usage_pct.is_finite() {
        snapshot.usage_pct.clamp(0.0, 100.0)
    } else {
        0.0
    }
}

/// Evaluates whether `Shared Quota Guard` is currently active across observed subscription channels.
///
/// Automatically clears (`active = false`) as soon as fresh `QuotaUpdated` snapshots drop usage
/// below `warning_pct` (`S-20` §4.2 row 2) with zero restart required.
pub fn evaluate_shared_quota_guard(
    quotas: &[QuotaSnapshotDto],
    warning_pct: u8,
    now_ms: i64,
) -> SharedQuotaGuardStatus {
    let clamped_warn = warning_pct.clamp(MIN_QUOTA_WARNING_PCT, MAX_QUOTA_WARNING_PCT);
    let mut affected = Vec::new();
    let mut highest = 0.0f32;
    let mut overall = QuotaHealth::Healthy;

    for q in quotas {
        let eff_pct = effective_usage_pct(q, now_ms);
        let eff_health = compute_effective_quota_health(
            q.usage_pct,
            q.health,
            clamped_warn,
            q.resets_at_ms,
            q.updated_at_ms,
            now_ms,
        );
        if eff_pct > highest {
            highest = eff_pct;
        }
        match eff_health {
            QuotaHealth::Exhausted => {
                overall = QuotaHealth::Exhausted;
                affected.push((q.harness, q.channel_id.clone()));
            }
            QuotaHealth::Warning => {
                if overall != QuotaHealth::Exhausted {
                    overall = QuotaHealth::Warning;
                }
                affected.push((q.harness, q.channel_id.clone()));
            }
            QuotaHealth::Healthy => {}
        }
    }

    SharedQuotaGuardStatus {
        active: !affected.is_empty(),
        warning_pct: clamped_warn,
        highest_usage_pct: highest,
        overall_health: overall,
        affected_channels: affected,
    }
}

/// Evaluates per-role quota scheduling policy (`domain-spec.md` §3.2):
/// - Manual `Implementer` / `Orchestrator` / `Designer` preserve `FullSpeed` during `Warning` (`>= 80%`).
/// - Low-priority background `Supervisor` (and background `Reviewer`) sharing a `Warning` subscription
///   receive `Throttled` cadence (`3x` polling backoff + `EffortLevel::Low`) until quota recovers.
pub fn evaluate_role_quota_policy(
    role: &RoleSlot,
    harness: HarnessKind,
    channel_id: &str,
    quotas: &[QuotaSnapshotDto],
    settings: &EffectiveSettings,
    now_ms: i64,
) -> RoleQuotaDirective {
    let norm_ch = normalize_channel_id(Some(channel_id));
    let warning_pct = settings
        .quota_warning_pct
        .clamp(MIN_QUOTA_WARNING_PCT, MAX_QUOTA_WARNING_PCT);

    let matched = quotas
        .iter()
        .find(|q| q.harness == harness && normalize_channel_id(Some(&q.channel_id)) == norm_ch);

    let Some(snap) = matched else {
        return RoleQuotaDirective::FullSpeed;
    };

    let eff_health = compute_effective_quota_health(
        snap.usage_pct,
        snap.health,
        warning_pct,
        snap.resets_at_ms,
        snap.updated_at_ms,
        now_ms,
    );

    match eff_health {
        QuotaHealth::Healthy => RoleQuotaDirective::FullSpeed,
        QuotaHealth::Exhausted => RoleQuotaDirective::PausedQuotaExhausted {
            earliest_reset_at_ms: snap.resets_at_ms,
        },
        QuotaHealth::Warning => match role {
            RoleSlot::Supervisor => RoleQuotaDirective::Throttled {
                interval_multiplier: 3,
                min_interval_secs: 45 * 60,
                downgrade_effort: Some(EffortLevel::Low),
                reason: "shared_quota_guard",
            },
            RoleSlot::Reviewer => RoleQuotaDirective::Throttled {
                interval_multiplier: 2,
                min_interval_secs: 30 * 60,
                downgrade_effort: Some(EffortLevel::Medium),
                reason: "shared_quota_guard",
            },
            RoleSlot::Implementer
            | RoleSlot::Orchestrator
            | RoleSlot::Designer
            | RoleSlot::Custom(_) => RoleQuotaDirective::FullSpeed,
        },
    }
}

fn invalid_settings_err(host_id: Option<&str>, summary: impl Into<String>) -> AppError {
    AppError {
        code: ErrorCode::InvalidHostSettings,
        host_id: host_id.map(str::to_owned),
        harness: None,
        summary: summary.into(),
        recovery: RecoveryAction {
            kind: "focus_invalid_field".to_owned(),
            label: "定位错误字段".to_owned(),
        },
        drift_conflict: None,
        conflict_files: None,
    }
}

fn invalid_project_err(host_id: Option<&str>, summary: impl Into<String>) -> AppError {
    AppError {
        code: ErrorCode::InvalidProjectConfig,
        host_id: host_id.map(str::to_owned),
        harness: None,
        summary: summary.into(),
        recovery: RecoveryAction {
            kind: "edit_project_config".to_owned(),
            label: "检查项目配置".to_owned(),
        },
        drift_conflict: None,
        conflict_files: None,
    }
}

/// Validates `quota_warning_pct` (`50..=95`) and `equivalence_groups` (`S-20` §二 State 7 & §三 row 2).
pub fn validate_equivalence_groups(
    groups: &[EquivalenceGroup],
    warning_pct: u8,
    host_id: Option<&str>,
) -> Result<Vec<EquivalenceGroup>, AppError> {
    if !(MIN_QUOTA_WARNING_PCT..=MAX_QUOTA_WARNING_PCT).contains(&warning_pct) {
        return Err(invalid_settings_err(
            host_id,
            "保存设置失败：额度预警阈值须在 50% 到 95% 之间",
        ));
    }

    if groups.is_empty() {
        return Err(invalid_settings_err(
            host_id,
            "内置 opus-5.5 互通组不可删除为空，支持重置默认配置",
        ));
    }

    let mut seen_ids = HashSet::<String>::new();
    let mut normalized = Vec::with_capacity(groups.len());
    let mut has_builtin_opus = false;

    for group in groups {
        let id = group.id.trim();
        let display_name = group.display_name.trim();
        if id.is_empty()
            || id.len() > 64
            || id.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return Err(invalid_settings_err(
                host_id,
                "等价组至少需要 2 个不同执行器成员，且组标识不可为空或包含空白字符",
            ));
        }
        if display_name.is_empty()
            || display_name.len() > 96
            || display_name.chars().any(|c| c.is_control())
        {
            return Err(invalid_settings_err(
                host_id,
                "保存设置失败：等价组名称不能为空且不可包含控制字符",
            ));
        }
        let lower_id = id.to_ascii_lowercase();
        if !seen_ids.insert(lower_id.clone()) {
            return Err(invalid_settings_err(
                host_id,
                "等价组至少需要 2 个不同执行器成员，且组标识不可重复",
            ));
        }
        if lower_id == "opus-5.5" {
            has_builtin_opus = true;
        }

        let mut distinct_harnesses = HashSet::<HarnessKind>::new();
        let mut seen_triples = HashSet::<(HarnessKind, String, EffortLevel)>::new();
        let mut members = Vec::with_capacity(group.members.len());
        for member in &group.members {
            let model = member.model_id.trim();
            if model.is_empty() || model.len() > 128 || model.chars().any(|c| c.is_control()) {
                return Err(invalid_settings_err(
                    host_id,
                    "保存设置失败：等价组成员模型 ID 不能为空",
                ));
            }
            let clamped_effort = clamp_effort_for_harness(member.harness, model, member.effort, None);
            let dedup_key = (member.harness, model.to_ascii_lowercase(), clamped_effort);
            if !seen_triples.insert(dedup_key) {
                return Err(invalid_settings_err(
                    host_id,
                    "保存设置失败：同一等价组内不可包含重复的执行器成员",
                ));
            }
            distinct_harnesses.insert(member.harness);
            members.push(ExecutorTriple {
                harness: member.harness,
                model_id: model.to_owned(),
                effort: clamped_effort,
            });
        }

        if members.len() < 2 || distinct_harnesses.len() < 2 {
            return Err(invalid_settings_err(
                host_id,
                "等价组至少需要 2 个不同执行器成员，且组标识不可重复",
            ));
        }

        normalized.push(EquivalenceGroup {
            id: id.to_owned(),
            display_name: display_name.to_owned(),
            members,
            builtin: lower_id == "opus-5.5" || group.builtin,
        });
    }

    if !has_builtin_opus {
        return Err(invalid_settings_err(
            host_id,
            "内置 opus-5.5 互通组不可删除为空，支持重置默认配置",
        ));
    }

    Ok(normalized)
}

/// Validates a per-project ordered `fallback_chain` (`S-20` §三 row 3: no duplicate `ExecutorTriple`).
pub fn validate_fallback_chain(
    chain: &[ExecutorTriple],
    host_id: Option<&str>,
) -> Result<Vec<ExecutorTriple>, AppError> {
    if chain.len() > 16 {
        return Err(invalid_project_err(
            host_id,
            "项目降级链最多支持 16 项备选执行器",
        ));
    }
    let mut seen = HashSet::<(HarnessKind, String, EffortLevel)>::new();
    let mut normalized = Vec::with_capacity(chain.len());

    for step in chain {
        let model = step.model_id.trim();
        if model.is_empty() || model.len() > 128 || model.chars().any(|c| c.is_control()) {
            return Err(invalid_project_err(
                host_id,
                "项目降级链中的模型 ID 不能为空且不可包含控制字符",
            ));
        }
        let clamped_effort = clamp_effort_for_harness(step.harness, model, step.effort, None);
        let key = (step.harness, model.to_ascii_lowercase(), clamped_effort);
        if !seen.insert(key) {
            return Err(invalid_project_err(
                host_id,
                "项目降级链中不可包含重复的执行器与模型档位组合",
            ));
        }
        normalized.push(ExecutorTriple {
            harness: step.harness,
            model_id: model.to_owned(),
            effort: clamped_effort,
        });
    }

    Ok(normalized)
}

fn tool_kind_for_harness(harness: HarnessKind) -> HostToolKind {
    match harness {
        HarnessKind::Claude => HostToolKind::Claude,
        HarnessKind::Codex => HostToolKind::Codex,
        HarnessKind::Agy => HostToolKind::Agy,
        HarnessKind::Droid => HostToolKind::Droid,
    }
}

fn parse_doctor_probes(doctor: Option<&HostDoctorReport>) -> Vec<HostToolProbeItem> {
    let Some(report) = doctor else {
        return Vec::new();
    };
    if report.checked_at_ms == 0 {
        return Vec::new();
    }
    serde_json::from_str::<Vec<HostToolProbeItem>>(&report.tools_json).unwrap_or_default()
}

fn is_harness_ready(harness: HarnessKind, probes: &[HostToolProbeItem]) -> bool {
    if probes.is_empty() {
        return true;
    }
    let target_tool = tool_kind_for_harness(harness);
    match probes.iter().find(|p| p.tool == target_tool) {
        Some(item) => item.installed && item.auth_state == HostToolAuthState::Ready,
        None => true,
    }
}

fn models_match_in_group(
    group_id: &str,
    member_model: &str,
    current_model: &str,
    harness: HarnessKind,
    doctor: Option<&HostDoctorReport>,
) -> bool {
    let cur = current_model.trim().to_ascii_lowercase();
    let mem = member_model.trim().to_ascii_lowercase();
    if cur == mem {
        return true;
    }
    let is_opus55_family = group_id.eq_ignore_ascii_case("opus-5.5")
        || OPUS_55_EQUIVALENT_IDS.iter().any(|id| *id == mem);
    if is_opus55_family && OPUS_55_EQUIVALENT_IDS.iter().any(|id| *id == cur) {
        return true;
    }
    if let Some(report) = doctor {
        for desc in report
            .discovered_models
            .iter()
            .filter(|m| m.harness == harness)
        {
            let matches_member = desc.canonical_id.eq_ignore_ascii_case(&mem)
                || desc.aliases.iter().any(|a| a.eq_ignore_ascii_case(&mem));
            let matches_current = desc.canonical_id.eq_ignore_ascii_case(&cur)
                || desc.aliases.iter().any(|a| a.eq_ignore_ascii_case(&cur));
            if matches_member && matches_current {
                return true;
            }
        }
    }
    false
}

fn collect_channels_for_harness(
    harness: HarnessKind,
    doctor: Option<&HostDoctorReport>,
    quotas: &[QuotaSnapshotDto],
) -> Vec<(String, bool)> {
    let mut ordered: Vec<(String, bool)> = Vec::new();
    let mut seen = BTreeSet::<String>::new();

    if let Some(report) = doctor {
        for ch in report.channels.iter().filter(|c| c.harness == harness) {
            let norm = normalize_channel_id(Some(&ch.channel_id));
            if seen.insert(norm.clone()) {
                ordered.push((norm, ch.is_default));
            }
        }
    }
    for q in quotas.iter().filter(|q| q.harness == harness) {
        let norm = normalize_channel_id(Some(&q.channel_id));
        if seen.insert(norm.clone()) {
            ordered.push((norm.clone(), norm == "default"));
        }
    }
    if ordered.is_empty() {
        ordered.push(("default".to_owned(), true));
    }
    ordered
}

fn channel_quota_state(
    harness: HarnessKind,
    channel_id: &str,
    quotas: &[QuotaSnapshotDto],
    warning_pct: u8,
    now_ms: i64,
) -> (f32, QuotaHealth, Option<i64>) {
    let norm = normalize_channel_id(Some(channel_id));
    if let Some(q) = quotas
        .iter()
        .find(|q| q.harness == harness && normalize_channel_id(Some(&q.channel_id)) == norm)
    {
        let pct = effective_usage_pct(q, now_ms);
        let health = compute_effective_quota_health(
            q.usage_pct,
            q.health,
            warning_pct,
            q.resets_at_ms,
            q.updated_at_ms,
            now_ms,
        );
        let reset = q.resets_at_ms.filter(|ts| *ts > now_ms);
        (pct, health, reset)
    } else {
        (0.0, QuotaHealth::Healthy, None)
    }
}

fn health_rank(health: QuotaHealth) -> u8 {
    match health {
        QuotaHealth::Healthy => 0,
        QuotaHealth::Warning => 1,
        QuotaHealth::Exhausted => 2,
    }
}

fn best_available_channel(
    harness: HarnessKind,
    exclude_channel: Option<&str>,
    doctor: Option<&HostDoctorReport>,
    quotas: &[QuotaSnapshotDto],
    warning_pct: u8,
    now_ms: i64,
) -> Option<(String, f32, QuotaHealth)> {
    let channels = collect_channels_for_harness(harness, doctor, quotas);
    let mut candidates: Vec<(String, bool, f32, QuotaHealth)> = Vec::new();

    for (ch_id, is_default) in channels {
        if exclude_channel.is_some_and(|ex| ex == ch_id) {
            continue;
        }
        let (pct, health, _) = channel_quota_state(harness, &ch_id, quotas, warning_pct, now_ms);
        if health == QuotaHealth::Exhausted {
            continue;
        }
        candidates.push((ch_id, is_default, pct, health));
    }

    candidates.sort_by(|a, b| {
        health_rank(a.3)
            .cmp(&health_rank(b.3))
            .then_with(|| a.2.total_cmp(&b.2))
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.0.cmp(&b.0))
    });

    candidates
        .into_iter()
        .next()
        .map(|(ch_id, _, pct, health)| (ch_id, pct, health))
}

/// Deterministic three-tier switch target resolver (`S-20` §一.3 & `domain-spec.md` §3.2):
/// 1. Same-Harness healthy standby `Channel` (`< warning_pct` first, then lowest `< 100%`).
/// 2. Same `EquivalenceGroup` healthiest ready heterogeneous `Harness`.
/// 3. Project `Fallback Chain` first ready non-exhausted `ExecutorTriple`.
/// 4. `AllExhausted { earliest_reset_at_ms }` if every eligible candidate is exhausted/unready.
#[allow(clippy::too_many_arguments)]
pub fn resolve_quota_recovery_target(
    current_triple: &ExecutorTriple,
    current_channel_id: Option<&str>,
    trigger: QuotaSwitchTrigger,
    doctor: Option<&HostDoctorReport>,
    quotas: &[QuotaSnapshotDto],
    settings: &EffectiveSettings,
    project_fallback_chain: &[ExecutorTriple],
    now_ms: i64,
) -> QuotaRecoveryRecommendation {
    let current_ch = normalize_channel_id(current_channel_id);
    let warning_pct = settings
        .quota_warning_pct
        .clamp(MIN_QUOTA_WARNING_PCT, MAX_QUOTA_WARNING_PCT);
    let probes = parse_doctor_probes(doctor);

    // Tier 1: Same-Harness healthy standby `Channel` (isolated CLI profile directory per `B-03`)
    let current_harness_installed = probes.is_empty()
        || probes
            .iter()
            .find(|p| p.tool == tool_kind_for_harness(current_triple.harness))
            .is_none_or(|p| p.installed);
    if current_harness_installed
        && let Some((standby_ch, pct, health)) = best_available_channel(
            current_triple.harness,
            Some(&current_ch),
            doctor,
            quotas,
            warning_pct,
            now_ms,
        )
    {
        return QuotaRecoveryRecommendation::SwitchTarget {
            tier: QuotaResolutionTier::StandbyChannel,
            target: ExecutorTriple {
                harness: current_triple.harness,
                model_id: current_triple.model_id.clone(),
                effort: clamp_effort_for_harness(
                    current_triple.harness,
                    &current_triple.model_id,
                    current_triple.effort,
                    doctor,
                ),
            },
            channel_id: standby_ch,
            usage_pct: pct,
            health,
        };
    }

    // Tier 2: Same `EquivalenceGroup` healthiest ready heterogeneous `Harness`
    let groups: Vec<EquivalenceGroup> = if settings.equivalence_groups.is_empty() {
        builtin_equivalence_groups()
    } else {
        settings.equivalence_groups.clone()
    };

    let mut matched_groups: Vec<&EquivalenceGroup> = Vec::new();
    for group in &groups {
        let contains_current = group.members.iter().any(|m| {
            m.harness == current_triple.harness
                && models_match_in_group(
                    &group.id,
                    &m.model_id,
                    &current_triple.model_id,
                    m.harness,
                    doctor,
                )
        });
        if contains_current {
            matched_groups.push(group);
        }
    }

    let mut tier2_candidates: Vec<(usize, String, String, ExecutorTriple, String, f32, QuotaHealth)> =
        Vec::new();
    for group in &matched_groups {
        for (idx, member) in group.members.iter().enumerate() {
            if member.harness == current_triple.harness {
                continue;
            }
            if !is_harness_ready(member.harness, &probes) {
                continue;
            }
            if let Some((best_ch, pct, health)) =
                best_available_channel(member.harness, None, doctor, quotas, warning_pct, now_ms)
            {
                let clamped_effort = clamp_effort_for_harness(
                    member.harness,
                    &member.model_id,
                    member.effort,
                    doctor,
                );
                tier2_candidates.push((
                    idx,
                    group.id.clone(),
                    group.display_name.clone(),
                    ExecutorTriple {
                        harness: member.harness,
                        model_id: member.model_id.clone(),
                        effort: clamped_effort,
                    },
                    best_ch,
                    pct,
                    health,
                ));
            }
        }
    }

    tier2_candidates.sort_by(|a, b| {
        health_rank(a.6)
            .cmp(&health_rank(b.6))
            .then_with(|| a.5.total_cmp(&b.5))
            .then_with(|| a.0.cmp(&b.0))
    });

    if let Some((_, group_id, group_name, target, channel_id, usage_pct, health)) =
        tier2_candidates.into_iter().next()
    {
        return QuotaRecoveryRecommendation::SwitchTarget {
            tier: QuotaResolutionTier::EquivalenceGroup {
                group_id,
                group_name,
            },
            target,
            channel_id,
            usage_pct,
            health,
        };
    }

    // Tier 3: Project `Fallback Chain` strictly in configured order
    for (step_index, step) in project_fallback_chain.iter().enumerate() {
        if step.harness == current_triple.harness {
            // Tier 1 already checked standby channels on the same harness; skip failing current channel.
            continue;
        }
        if !is_harness_ready(step.harness, &probes) {
            continue;
        }
        if let Some((best_ch, pct, health)) =
            best_available_channel(step.harness, None, doctor, quotas, warning_pct, now_ms)
        {
            return QuotaRecoveryRecommendation::SwitchTarget {
                tier: QuotaResolutionTier::ProjectFallbackChain { step_index },
                target: ExecutorTriple {
                    harness: step.harness,
                    model_id: step.model_id.clone(),
                    effort: clamp_effort_for_harness(
                        step.harness,
                        &step.model_id,
                        step.effort,
                        doctor,
                    ),
                },
                channel_id: best_ch,
                usage_pct: pct,
                health,
            };
        }
    }

    // All eligible targets exhausted or unavailable: find earliest future `resets_at_ms`
    let mut relevant_harnesses = HashSet::<HarnessKind>::new();
    relevant_harnesses.insert(current_triple.harness);
    for group in &matched_groups {
        for member in &group.members {
            relevant_harnesses.insert(member.harness);
        }
    }
    for step in project_fallback_chain {
        relevant_harnesses.insert(step.harness);
    }

    let mut earliest_future_reset: Option<i64> = None;
    for q in quotas {
        if !relevant_harnesses.contains(&q.harness) {
            continue;
        }
        if trigger == QuotaSwitchTrigger::AuthExpired && q.harness == current_triple.harness {
            continue;
        }
        if let Some(ts) = q.resets_at_ms
            && ts > now_ms
        {
            earliest_future_reset = Some(match earliest_future_reset {
                Some(prev) => prev.min(ts),
                None => ts,
            });
        }
    }

    QuotaRecoveryRecommendation::AllExhausted {
        earliest_reset_at_ms: earliest_future_reset,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_protocol::{
        DisposalPolicy, HarnessChannelDescriptor, PermissionLevel, builtin_project_fallback_chain,
    };

    fn sample_settings(warning_pct: u8) -> EffectiveSettings {
        EffectiveSettings {
            host_id: "host-s20".into(),
            default_triple: ExecutorTriple {
                harness: HarnessKind::Claude,
                model_id: "claude-opus-5-5".into(),
                effort: EffortLevel::High,
            },
            permission_level: PermissionLevel::Supervised,
            disposal_policy: DisposalPolicy::CreatePr,
            relay_url: None,
            managed_clone_root: "~/.cc-agent-rs/repos".into(),
            dnd_start_hhmm: None,
            dnd_end_hhmm: None,
            dnd_timezone: None,
            equivalence_groups: builtin_equivalence_groups(),
            quota_warning_pct: warning_pct,
        }
    }

    fn ready_doctor(channels: Vec<HarnessChannelDescriptor>) -> HostDoctorReport {
        let probes = vec![
            HostToolProbeItem {
                tool: HostToolKind::Claude,
                installed: true,
                binary_path: Some("/usr/local/bin/claude".into()),
                version: Some("2.1.40".into()),
                auth_state: HostToolAuthState::Ready,
                install_hint: None,
                auth_hint: None,
            },
            HostToolProbeItem {
                tool: HostToolKind::Droid,
                installed: true,
                binary_path: Some("/usr/local/bin/droid".into()),
                version: Some("0.228.0".into()),
                auth_state: HostToolAuthState::Ready,
                install_hint: None,
                auth_hint: None,
            },
            HostToolProbeItem {
                tool: HostToolKind::Agy,
                installed: true,
                binary_path: Some("/usr/local/bin/agy".into()),
                version: Some("1.8.2".into()),
                auth_state: HostToolAuthState::Ready,
                install_hint: None,
                auth_hint: None,
            },
            HostToolProbeItem {
                tool: HostToolKind::Codex,
                installed: true,
                binary_path: Some("/usr/local/bin/codex".into()),
                version: Some("0.171.0".into()),
                auth_state: HostToolAuthState::Ready,
                install_hint: None,
                auth_hint: None,
            },
        ];
        HostDoctorReport {
            host_id: "host-s20".into(),
            service_active: true,
            tools_json: serde_json::to_string(&probes).expect("serialize probes"),
            checked_at_ms: 1_760_000_000_000,
            discovered_models: Vec::new(),
            channels,
        }
    }

    #[test]
    fn shared_quota_guard_activates_on_warning_throttles_supervisor_and_clears_on_reset() {
        let now = 1_760_000_000_000;
        let settings = sample_settings(80);
        let warning_quotas = vec![QuotaSnapshotDto {
            harness: HarnessKind::Claude,
            channel_id: "default".into(),
            usage_pct: 84.0,
            health: QuotaHealth::Warning,
            resets_at_ms: Some(now + 1_800_000),
            updated_at_ms: now - 1_000,
        }];

        let guard = evaluate_shared_quota_guard(&warning_quotas, settings.quota_warning_pct, now);
        assert!(guard.active);
        assert_eq!(guard.overall_health, QuotaHealth::Warning);

        // Manual Implementer stays full speed; background Supervisor throttles cleanly
        assert_eq!(
            evaluate_role_quota_policy(
                &RoleSlot::Implementer,
                HarnessKind::Claude,
                "default",
                &warning_quotas,
                &settings,
                now,
            ),
            RoleQuotaDirective::FullSpeed
        );
        assert!(matches!(
            evaluate_role_quota_policy(
                &RoleSlot::Supervisor,
                HarnessKind::Claude,
                "default",
                &warning_quotas,
                &settings,
                now,
            ),
            RoleQuotaDirective::Throttled {
                interval_multiplier: 3,
                downgrade_effort: Some(EffortLevel::Low),
                ..
            }
        ));

        // Fresh QuotaUpdated dropping to 10% immediately clears Shared Quota Guard (`S-20` §4.2)
        let recovered_quotas = vec![QuotaSnapshotDto {
            harness: HarnessKind::Claude,
            channel_id: "default".into(),
            usage_pct: 10.0,
            health: QuotaHealth::Healthy,
            resets_at_ms: Some(now + 3_600_000),
            updated_at_ms: now + 5_000,
        }];
        let cleared =
            evaluate_shared_quota_guard(&recovered_quotas, settings.quota_warning_pct, now + 5_000);
        assert!(!cleared.active);
        assert_eq!(cleared.overall_health, QuotaHealth::Healthy);
        assert_eq!(
            evaluate_role_quota_policy(
                &RoleSlot::Supervisor,
                HarnessKind::Claude,
                "default",
                &recovered_quotas,
                &settings,
                now + 5_000,
            ),
            RoleQuotaDirective::FullSpeed
        );
    }

    #[test]
    fn three_tier_resolver_strictly_follows_standby_then_equivalence_then_fallback_then_countdown() {
        let now = 1_760_000_000_000;
        let settings = sample_settings(80);
        let fallback = builtin_project_fallback_chain();
        let droid_triple = ExecutorTriple {
            harness: HarnessKind::Droid,
            model_id: "claude-opus-5-5".into(),
            effort: EffortLevel::High,
        };
        let doctor = ready_doctor(vec![
            HarnessChannelDescriptor {
                harness: HarnessKind::Droid,
                channel_id: "default".into(),
                display_name: "默认订阅".into(),
                is_default: true,
            },
            HarnessChannelDescriptor {
                harness: HarnessKind::Droid,
                channel_id: "sub-b".into(),
                display_name: "备用订阅".into(),
                is_default: false,
            },
        ]);

        // Tier 1: Same-Harness healthy standby channel wins over cross-harness switch
        let quotas_t1 = vec![
            QuotaSnapshotDto {
                harness: HarnessKind::Droid,
                channel_id: "default".into(),
                usage_pct: 100.0,
                health: QuotaHealth::Exhausted,
                resets_at_ms: Some(now + 1_200_000),
                updated_at_ms: now,
            },
            QuotaSnapshotDto {
                harness: HarnessKind::Droid,
                channel_id: "sub-b".into(),
                usage_pct: 22.0,
                health: QuotaHealth::Healthy,
                resets_at_ms: Some(now + 3_600_000),
                updated_at_ms: now,
            },
        ];
        assert_eq!(
            resolve_quota_recovery_target(
                &droid_triple,
                Some("default"),
                QuotaSwitchTrigger::RateLimitExhausted,
                Some(&doctor),
                &quotas_t1,
                &settings,
                &fallback,
                now,
            ),
            QuotaRecoveryRecommendation::SwitchTarget {
                tier: QuotaResolutionTier::StandbyChannel,
                target: droid_triple.clone(),
                channel_id: "sub-b".into(),
                usage_pct: 22.0,
                health: QuotaHealth::Healthy,
            }
        );

        // Tier 2: Both Droid channels exhausted -> picks healthiest member in `opus-5.5` (AGY 15% over Claude 64%)
        let quotas_t2 = vec![
            QuotaSnapshotDto {
                harness: HarnessKind::Droid,
                channel_id: "default".into(),
                usage_pct: 100.0,
                health: QuotaHealth::Exhausted,
                resets_at_ms: Some(now + 1_200_000),
                updated_at_ms: now,
            },
            QuotaSnapshotDto {
                harness: HarnessKind::Droid,
                channel_id: "sub-b".into(),
                usage_pct: 100.0,
                health: QuotaHealth::Exhausted,
                resets_at_ms: Some(now + 1_500_000),
                updated_at_ms: now,
            },
            QuotaSnapshotDto {
                harness: HarnessKind::Claude,
                channel_id: "default".into(),
                usage_pct: 64.0,
                health: QuotaHealth::Healthy,
                resets_at_ms: Some(now + 3_600_000),
                updated_at_ms: now,
            },
            QuotaSnapshotDto {
                harness: HarnessKind::Agy,
                channel_id: "default".into(),
                usage_pct: 15.0,
                health: QuotaHealth::Healthy,
                resets_at_ms: Some(now + 3_600_000),
                updated_at_ms: now,
            },
        ];
        assert_eq!(
            resolve_quota_recovery_target(
                &droid_triple,
                Some("default"),
                QuotaSwitchTrigger::RateLimitExhausted,
                Some(&doctor),
                &quotas_t2,
                &settings,
                &fallback,
                now,
            ),
            QuotaRecoveryRecommendation::SwitchTarget {
                tier: QuotaResolutionTier::EquivalenceGroup {
                    group_id: "opus-5.5".into(),
                    group_name: "Opus 5.5 旗舰互通组".into(),
                },
                target: ExecutorTriple {
                    harness: HarnessKind::Agy,
                    model_id: "claude-opus-5-5-high".into(),
                    effort: EffortLevel::High,
                },
                channel_id: "default".into(),
                usage_pct: 15.0,
                health: QuotaHealth::Healthy,
            }
        );

        // Tier 3: Whole `opus-5.5` group exhausted -> falls back to project Fallback Chain step 0 (`Codex · gpt-6.2-sol · xhigh`)
        let quotas_t3 = vec![
            QuotaSnapshotDto {
                harness: HarnessKind::Droid,
                channel_id: "default".into(),
                usage_pct: 100.0,
                health: QuotaHealth::Exhausted,
                resets_at_ms: Some(now + 1_200_000),
                updated_at_ms: now,
            },
            QuotaSnapshotDto {
                harness: HarnessKind::Droid,
                channel_id: "sub-b".into(),
                usage_pct: 100.0,
                health: QuotaHealth::Exhausted,
                resets_at_ms: Some(now + 1_500_000),
                updated_at_ms: now,
            },
            QuotaSnapshotDto {
                harness: HarnessKind::Claude,
                channel_id: "default".into(),
                usage_pct: 100.0,
                health: QuotaHealth::Exhausted,
                resets_at_ms: Some(now + 1_800_000),
                updated_at_ms: now,
            },
            QuotaSnapshotDto {
                harness: HarnessKind::Agy,
                channel_id: "default".into(),
                usage_pct: 100.0,
                health: QuotaHealth::Exhausted,
                resets_at_ms: Some(now + 900_000),
                updated_at_ms: now,
            },
            QuotaSnapshotDto {
                harness: HarnessKind::Codex,
                channel_id: "default".into(),
                usage_pct: 31.0,
                health: QuotaHealth::Healthy,
                resets_at_ms: Some(now + 3_600_000),
                updated_at_ms: now,
            },
        ];
        assert_eq!(
            resolve_quota_recovery_target(
                &droid_triple,
                Some("default"),
                QuotaSwitchTrigger::RateLimitExhausted,
                Some(&doctor),
                &quotas_t3,
                &settings,
                &fallback,
                now,
            ),
            QuotaRecoveryRecommendation::SwitchTarget {
                tier: QuotaResolutionTier::ProjectFallbackChain { step_index: 0 },
                target: ExecutorTriple {
                    harness: HarnessKind::Codex,
                    model_id: "gpt-6.2-sol".into(),
                    effort: EffortLevel::Xhigh,
                },
                channel_id: "default".into(),
                usage_pct: 31.0,
                health: QuotaHealth::Healthy,
            }
        );

        // Tier 4: All exhausted -> returns earliest `resets_at_ms` (`now + 900_000`)
        let mut quotas_t4 = quotas_t3;
        quotas_t4.last_mut().unwrap().usage_pct = 100.0;
        quotas_t4.last_mut().unwrap().health = QuotaHealth::Exhausted;
        quotas_t4.last_mut().unwrap().resets_at_ms = Some(now + 2_400_000);
        assert_eq!(
            resolve_quota_recovery_target(
                &droid_triple,
                Some("default"),
                QuotaSwitchTrigger::RateLimitExhausted,
                Some(&doctor),
                &quotas_t4,
                &settings,
                &fallback,
                now,
            ),
            QuotaRecoveryRecommendation::AllExhausted {
                earliest_reset_at_ms: Some(now + 900_000),
            }
        );
    }

    #[test]
    fn validates_equivalence_groups_and_project_fallback_chain_strictly() {
        // Out of range threshold rejected
        assert!(validate_equivalence_groups(&builtin_equivalence_groups(), 49, None).is_err());
        assert!(validate_equivalence_groups(&builtin_equivalence_groups(), 96, None).is_err());

        // Single-harness equivalence group rejected
        let single_harness = vec![
            builtin_equivalence_groups().into_iter().next().unwrap(),
            EquivalenceGroup {
                id: "bad-single".into(),
                display_name: "Bad".into(),
                members: vec![
                    ExecutorTriple {
                        harness: HarnessKind::Claude,
                        model_id: "m1".into(),
                        effort: EffortLevel::High,
                    },
                    ExecutorTriple {
                        harness: HarnessKind::Claude,
                        model_id: "m2".into(),
                        effort: EffortLevel::High,
                    },
                ],
                builtin: false,
            },
        ];
        let err = validate_equivalence_groups(&single_harness, 80, None).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidHostSettings);
        assert!(err.summary.contains("至少需要 2 个不同执行器成员"));

        // Duplicate fallback chain entry rejected
        let dup_chain = vec![
            ExecutorTriple {
                harness: HarnessKind::Codex,
                model_id: "gpt-6.2-sol".into(),
                effort: EffortLevel::Max, // clamps to Xhigh -> collides with next!
            },
            ExecutorTriple {
                harness: HarnessKind::Codex,
                model_id: "gpt-6.2-sol".into(),
                effort: EffortLevel::Xhigh,
            },
        ];
        assert!(validate_fallback_chain(&dup_chain, None).is_err());
    }
}
