//! Pure-Rust zero-`cmake` Host-local Cron scheduler (`croner 5.1.2` + `chrono 0.4`),
//! injectable `CronClock`, strict 5-field validation, 3-occurrence preview, and
//! deterministic zero-avalanche missed-window compensation (`S-28` / `domain-spec.md` §7.3).

use cc_crypto::SecretRedactor;
use cc_protocol::{
    AppError, CronJobSummary, CronMissedPolicy, CronSchedulePreview, CronTriggerKind, ErrorCode,
};
use chrono::{DateTime, FixedOffset, Local, TimeZone, Utc};
use croner::Cron;
use croner::parser::{CronParser, Seconds, Year};
use std::sync::atomic::{AtomicI64, Ordering};
use uuid::Uuid;

/// Default grace window for `CronMissedPolicy::RunOnce` (24 hours, `S-28` §一 #2).
pub const CRON_DEFAULT_RUN_ONCE_GRACE_MS: i64 = 24 * 60 * 60 * 1000;
/// Maximum retained entries in `CronJobPayload.recent_runs` (`S-28` §一 #3).
pub const CRON_MAX_RECENT_RUNS: usize = 20;
/// Maximum title length for a local `CronJob`.
pub const CRON_MAX_TITLE_CHARS: usize = 120;
/// Maximum prompt length for a local `CronJob`.
pub const CRON_MAX_PROMPT_CHARS: usize = 16_000;
/// Number of upcoming fire timestamps returned by `preview_cron_schedule` (`S-28` §一 #1).
pub const CRON_PREVIEW_COUNT: usize = 3;
/// Upper bound on missed-window iteration scan so multi-year offline periods stay `< 2 ms`.
pub const CRON_MAX_MISSED_WINDOW_SCAN: u32 = 10_000;
/// Grace threshold for distinguishing on-time ticks from missed windows on live ticks.
const ON_TIME_TOLERANCE_MS: i64 = 60_000;

/// Timezone evaluation mode used when resolving 5-field Cron wall-clock occurrences.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CronTimezoneMode {
    /// Host OS local wall-clock timezone (production default on `SystemCronClock`).
    Local,
    /// Fixed UTC offset (used by `ManualCronClock` for 100% deterministic cross-timezone tests).
    FixedOffset(FixedOffset),
}

/// Injectable clock seam enabling zero-sleep 24-hour wake-up compensation tests (`S-28` §一 #1).
pub trait CronClock: Send + Sync {
    fn now_ms(&self) -> i64;
    fn timezone_mode(&self) -> CronTimezoneMode;
}

/// Production wall-clock implementation backed by `chrono::Utc` + Host `chrono::Local`.
#[derive(Debug, Default)]
pub struct SystemCronClock;

impl CronClock for SystemCronClock {
    fn now_ms(&self) -> i64 {
        Utc::now().timestamp_millis()
    }

    fn timezone_mode(&self) -> CronTimezoneMode {
        CronTimezoneMode::Local
    }
}

/// Deterministic manual clock for instant 24h+ sleep & wake-up testing without `thread::sleep`.
#[derive(Debug)]
pub struct ManualCronClock {
    now_ms: AtomicI64,
    offset: FixedOffset,
}

impl ManualCronClock {
    /// Creates a deterministic clock anchored at `initial_ms` using UTC (`+00:00`).
    pub fn new_utc(initial_ms: i64) -> Self {
        let offset = FixedOffset::east_opt(0).unwrap_or_else(|| *Local::now().offset());
        Self {
            now_ms: AtomicI64::new(initial_ms),
            offset,
        }
    }

    /// Creates a deterministic clock anchored at `initial_ms` with a fixed east UTC offset in seconds.
    pub fn new_with_offset(initial_ms: i64, offset_secs: i32) -> Self {
        let offset = FixedOffset::east_opt(offset_secs)
            .or_else(|| FixedOffset::east_opt(0))
            .unwrap_or_else(|| *Local::now().offset());
        Self {
            now_ms: AtomicI64::new(initial_ms),
            offset,
        }
    }

    pub fn set_now_ms(&self, ms: i64) {
        self.now_ms.store(ms, Ordering::SeqCst);
    }

    pub fn advance_ms(&self, delta_ms: i64) -> i64 {
        self.now_ms
            .fetch_add(delta_ms, Ordering::SeqCst)
            .saturating_add(delta_ms)
    }
}

impl CronClock for ManualCronClock {
    fn now_ms(&self) -> i64 {
        self.now_ms.load(Ordering::SeqCst)
    }

    fn timezone_mode(&self) -> CronTimezoneMode {
        CronTimezoneMode::FixedOffset(self.offset)
    }
}

/// Strictly parses a standard 5-field Cron expression (`分 时 日 月 周`) via `croner 5.1.2`.
/// Rejects 6-field seconds, 7-field years, and non-standard shorthand aliases.
pub fn parse_five_field_cron(expr: &str, host_id: Option<&str>) -> Result<Cron, AppError> {
    let trimmed = expr.trim();
    let field_count = trimmed.split_whitespace().count();
    if field_count != 5 {
        return Err(
            AppError::from_code(ErrorCode::InvalidCronSchedule, host_id.map(str::to_owned), None)
                .with_summary("Cron 表达式格式无效，请使用标准 5 段格式（分 时 日 月 周）"),
        );
    }

    let normalized = trimmed.split_whitespace().collect::<Vec<_>>().join(" ");
    let parser = CronParser::builder()
        .seconds(Seconds::Disallowed)
        .year(Year::Disallowed)
        .build();
    parser.parse(&normalized).map_err(|_| {
        AppError::from_code(ErrorCode::InvalidCronSchedule, host_id.map(str::to_owned), None)
            .with_summary("Cron 表达式格式无效，请使用标准 5 段格式（分 时 日 月 周）")
    })
}

/// Computes the first scheduled fire timestamp strictly greater than `after_ms`.
pub fn next_cron_fire_after_ms(cron: &Cron, after_ms: i64, tz: CronTimezoneMode) -> Option<i64> {
    let mut cursor_ms = after_ms;
    for _ in 0..4 {
        let utc_dt = DateTime::from_timestamp_millis(cursor_ms)?;
        let next_ms = match tz {
            CronTimezoneMode::Local => {
                let local_dt = Local.from_utc_datetime(&utc_dt.naive_utc());
                cron.find_next_occurrence(&local_dt, false)
                    .ok()?
                    .timestamp_millis()
            }
            CronTimezoneMode::FixedOffset(offset) => {
                let zoned_dt = offset.from_utc_datetime(&utc_dt.naive_utc());
                cron.find_next_occurrence(&zoned_dt, false)
                    .ok()?
                    .timestamp_millis()
            }
        };
        if next_ms > after_ms {
            return Some(next_ms);
        }
        cursor_ms = cursor_ms.saturating_add(1_000);
    }
    None
}

/// Evaluates a 5-field Cron expression for `200 ms` inline UI preflight and returns the next 3 fire times.
pub fn preview_cron_schedule(expr: &str, now_ms: i64, clock: &dyn CronClock) -> CronSchedulePreview {
    let cron = match parse_five_field_cron(expr, None) {
        Ok(c) => c,
        Err(err) => {
            return CronSchedulePreview {
                valid: false,
                error_reason: Some(err.summary),
                next_fire_times_ms: Vec::new(),
            };
        }
    };

    let tz = clock.timezone_mode();
    let mut next_fire_times_ms = Vec::with_capacity(CRON_PREVIEW_COUNT);
    let mut cursor = now_ms;
    for _ in 0..CRON_PREVIEW_COUNT {
        match next_cron_fire_after_ms(&cron, cursor, tz) {
            Some(next) => {
                next_fire_times_ms.push(next);
                cursor = next;
            }
            None => {
                return CronSchedulePreview {
                    valid: false,
                    error_reason: Some("该 Cron 表达式在可预见时间范围内无法匹配任何触发点".to_owned()),
                    next_fire_times_ms: Vec::new(),
                };
            }
        }
    }

    CronSchedulePreview {
        valid: true,
        error_reason: None,
        next_fire_times_ms,
    }
}

/// Validates, redacts, and prepares an incoming `UpsertCronJob` payload into an authoritative `CronJobSummary`.
pub fn validate_and_prepare_cron_job_upsert(
    raw_job_json: &str,
    is_existing: bool,
    now_ms: i64,
    clock: &dyn CronClock,
    redactor: &SecretRedactor,
    host_id: Option<&str>,
) -> Result<CronJobSummary, AppError> {
    let mut job: CronJobSummary = serde_json::from_str(raw_job_json).map_err(|_| {
        AppError::from_code(ErrorCode::InvalidCronSchedule, host_id.map(str::to_owned), None)
            .with_summary("定时任务配置格式无效，请检查表单字段后重试")
    })?;

    job.project_id = job.project_id.trim().to_owned();
    if job.project_id.is_empty() {
        return Err(
            AppError::from_code(ErrorCode::InvalidCronSchedule, host_id.map(str::to_owned), None)
                .with_summary("请先选择定时任务所属的本地项目仓库"),
        );
    }

    let trimmed_title = job.payload.title.trim();
    if trimmed_title.is_empty() || trimmed_title.chars().count() > CRON_MAX_TITLE_CHARS {
        return Err(
            AppError::from_code(ErrorCode::InvalidCronSchedule, host_id.map(str::to_owned), None)
                .with_summary("定时任务标题不能为空且长度不得超过 120 个字符"),
        );
    }
    job.payload.title = redactor.redact(trimmed_title);

    let trimmed_prompt = job.payload.prompt.trim();
    if trimmed_prompt.is_empty() || trimmed_prompt.chars().count() > CRON_MAX_PROMPT_CHARS {
        return Err(
            AppError::from_code(ErrorCode::InvalidCronSchedule, host_id.map(str::to_owned), None)
                .with_summary("定时任务执行指令 Prompt 不能为空"),
        );
    }
    job.payload.prompt = redactor.redact(trimmed_prompt);

    if let Some(triple) = &mut job.payload.triple {
        triple.model_id = redactor.redact(triple.model_id.trim());
    }
    job.payload.team_template_id = job
        .payload
        .team_template_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| redactor.redact(s));

    if job.max_runs == Some(0) {
        return Err(
            AppError::from_code(ErrorCode::InvalidCronSchedule, host_id.map(str::to_owned), None)
                .with_summary("最大执行次数 max_runs 必须大于等于 1，或留空表示不限次数"),
        );
    }

    if let Some(grace) = job.payload.grace_window_ms
        && grace <= 0
    {
        return Err(
            AppError::from_code(ErrorCode::InvalidCronSchedule, host_id.map(str::to_owned), None)
                .with_summary("一次性定时有效容忍期必须大于 0 毫秒"),
        );
    }

    let normalized_expr = job
        .schedule_expr
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "));
    let run_at_ms = job.run_at_ms;

    let next_fire_at_ms = match (normalized_expr, run_at_ms) {
        (Some(expr), None) => {
            let cron = parse_five_field_cron(&expr, host_id)?;
            job.schedule_expr = Some(expr);
            job.run_at_ms = None;
            if job.enabled {
                let next = next_cron_fire_after_ms(&cron, now_ms, clock.timezone_mode()).ok_or_else(
                    || {
                        AppError::from_code(
                            ErrorCode::InvalidCronSchedule,
                            host_id.map(str::to_owned),
                            None,
                        )
                        .with_summary("该 Cron 表达式在可预见时间范围内无法匹配任何触发点")
                    },
                )?;
                Some(next)
            } else {
                None
            }
        }
        (None, Some(target_ms)) => {
            if (!is_existing || job.enabled) && target_ms <= now_ms {
                return Err(AppError::from_code(
                    ErrorCode::InvalidCronSchedule,
                    host_id.map(str::to_owned),
                    None,
                )
                .with_summary("一次性定时执行时间必须晚于当前时间"));
            }
            job.schedule_expr = None;
            job.run_at_ms = Some(target_ms);
            if job.enabled { Some(target_ms) } else { None }
        }
        _ => {
            return Err(AppError::from_code(
                ErrorCode::InvalidCronSchedule,
                host_id.map(str::to_owned),
                None,
            )
            .with_summary("请二选一配置标准 5 段 Cron 表达式或一次性执行时间 run_at"));
        }
    };

    let clean_cron_id = job.cron_id.trim();
    if clean_cron_id.is_empty() {
        job.cron_id = format!("cron-{}", Uuid::now_v7().simple());
    } else {
        job.cron_id = redactor.redact(clean_cron_id);
    }

    // Authoritative runtime state is preserved on edit inside HostStore transaction;
    // reset client-provided runtime counters here so new jobs start strictly clean.
    job.run_count = 0;
    job.last_fired_at_ms = None;
    job.payload.recent_runs.clear();
    job.next_fire_at_ms = next_fire_at_ms;

    Ok(job)
}

/// Computes the next fire timestamp when re-enabling an existing `CronJob`.
pub fn recompute_next_fire_for_enable(
    job: &CronJobSummary,
    now_ms: i64,
    clock: &dyn CronClock,
    host_id: Option<&str>,
) -> Result<Option<i64>, AppError> {
    if job.max_runs.is_some_and(|max| job.run_count >= max) {
        return Err(
            AppError::from_code(ErrorCode::InvalidCronSchedule, host_id.map(str::to_owned), None)
                .with_summary("该定时任务已达到最大执行次数上限，请编辑调高或清空最大次数后再启用"),
        );
    }
    if let Some(expr) = job.schedule_expr.as_deref() {
        let cron = parse_five_field_cron(expr, host_id)?;
        let next = next_cron_fire_after_ms(&cron, now_ms, clock.timezone_mode()).ok_or_else(|| {
            AppError::from_code(ErrorCode::InvalidCronSchedule, host_id.map(str::to_owned), None)
                .with_summary("该 Cron 表达式无法计算未来触发时间")
        })?;
        return Ok(Some(next));
    }
    if let Some(target_ms) = job.run_at_ms {
        if target_ms <= now_ms && job.run_count >= 1 {
            return Err(AppError::from_code(
                ErrorCode::InvalidCronSchedule,
                host_id.map(str::to_owned),
                None,
            )
            .with_summary("一次性定时任务已完成执行，请编辑设置新的未来时间后再启用"));
        }
        return Ok(Some(target_ms));
    }
    Err(
        AppError::from_code(ErrorCode::InvalidCronSchedule, host_id.map(str::to_owned), None)
            .with_summary("定时规则缺失，请先编辑重新配置调度时间"),
    )
}

/// Deterministic reconciliation decision produced for a single `CronJob` at `now_ms`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CronReconcileDecision {
    NotDue,
    FireOnce {
        trigger_kind: CronTriggerKind,
        coalesced_missed_count: u32,
        next_fire_at_ms: Option<i64>,
        disable_after_fire: bool,
    },
    SkipAndAdvance {
        next_fire_at_ms: Option<i64>,
        enabled: bool,
    },
    ExpireAndDisable,
}

/// Pure deterministic zero-avalanche missed-window state machine (`S-28` §一 #2).
///
/// - `Queue`: counts `K >= 1` missed windows in `[next_fire_at_ms, now_ms]`, emits **strictly 1**
///   `FireOnce` (`MissedCoalesced`, `coalesced_missed_count = K`), and advances `next_fire_at_ms > now_ms`.
/// - `Skip`: spawns **0** tasks and advances `next_fire_at_ms > now_ms` (fires normally if live tick is on-time).
/// - `RunOnce`: if `now_ms - target_ms <= grace_window_ms` (default `24h`) fires **1** time and disables;
///   otherwise expires and disables with **0** tasks spawned.
pub fn evaluate_cron_due_window(
    job: &CronJobSummary,
    now_ms: i64,
    clock: &dyn CronClock,
    treat_due_as_boot_recovery: bool,
) -> CronReconcileDecision {
    if !job.enabled {
        return CronReconcileDecision::NotDue;
    }
    if job.max_runs.is_some_and(|max| job.run_count >= max) {
        return CronReconcileDecision::ExpireAndDisable;
    }

    let due_ms = match job.next_fire_at_ms.or(job.run_at_ms) {
        Some(ms) if ms <= now_ms => ms,
        _ => return CronReconcileDecision::NotDue,
    };

    // One-shot `run_at_ms` job
    if job.schedule_expr.is_none() {
        let target_ms = job.run_at_ms.unwrap_or(due_ms);
        let overdue_ms = now_ms.saturating_sub(target_ms);
        let is_late = treat_due_as_boot_recovery || overdue_ms >= ON_TIME_TOLERANCE_MS;
        return match job.missed_policy {
            CronMissedPolicy::Skip if is_late => CronReconcileDecision::ExpireAndDisable,
            CronMissedPolicy::Skip => CronReconcileDecision::FireOnce {
                trigger_kind: CronTriggerKind::Scheduled,
                coalesced_missed_count: 0,
                next_fire_at_ms: None,
                disable_after_fire: true,
            },
            CronMissedPolicy::Queue => CronReconcileDecision::FireOnce {
                trigger_kind: if is_late {
                    CronTriggerKind::MissedCoalesced
                } else {
                    CronTriggerKind::Scheduled
                },
                coalesced_missed_count: if is_late { 1 } else { 0 },
                next_fire_at_ms: None,
                disable_after_fire: true,
            },
            CronMissedPolicy::RunOnce => {
                let grace_ms = job
                    .payload
                    .grace_window_ms
                    .unwrap_or(CRON_DEFAULT_RUN_ONCE_GRACE_MS);
                if overdue_ms <= grace_ms {
                    CronReconcileDecision::FireOnce {
                        trigger_kind: if is_late {
                            CronTriggerKind::MissedCoalesced
                        } else {
                            CronTriggerKind::Scheduled
                        },
                        coalesced_missed_count: if is_late { 1 } else { 0 },
                        next_fire_at_ms: None,
                        disable_after_fire: true,
                    }
                } else {
                    CronReconcileDecision::ExpireAndDisable
                }
            }
        };
    }

    let Some(expr) = job.schedule_expr.as_deref() else {
        return CronReconcileDecision::ExpireAndDisable;
    };
    let Ok(cron) = parse_five_field_cron(expr, None) else {
        return CronReconcileDecision::ExpireAndDisable;
    };

    let tz = clock.timezone_mode();
    let mut missed_count: u32 = 1;
    let mut cursor_ms = due_ms;
    let mut next_future_ms: Option<i64> = None;

    while missed_count < CRON_MAX_MISSED_WINDOW_SCAN {
        match next_cron_fire_after_ms(&cron, cursor_ms, tz) {
            Some(next) if next <= now_ms => {
                missed_count = missed_count.saturating_add(1);
                cursor_ms = next;
            }
            Some(next) => {
                next_future_ms = Some(next);
                break;
            }
            None => {
                break;
            }
        }
    }
    if next_future_ms.is_none() {
        next_future_ms = next_cron_fire_after_ms(&cron, now_ms, tz);
    }

    let is_missed =
        treat_due_as_boot_recovery || missed_count > 1 || now_ms.saturating_sub(due_ms) >= ON_TIME_TOLERANCE_MS;

    match job.missed_policy {
        CronMissedPolicy::Queue => CronReconcileDecision::FireOnce {
            trigger_kind: if is_missed {
                CronTriggerKind::MissedCoalesced
            } else {
                CronTriggerKind::Scheduled
            },
            coalesced_missed_count: if is_missed { missed_count } else { 0 },
            next_fire_at_ms: next_future_ms,
            disable_after_fire: false,
        },
        CronMissedPolicy::Skip => {
            if is_missed {
                CronReconcileDecision::SkipAndAdvance {
                    next_fire_at_ms: next_future_ms,
                    enabled: next_future_ms.is_some(),
                }
            } else {
                CronReconcileDecision::FireOnce {
                    trigger_kind: CronTriggerKind::Scheduled,
                    coalesced_missed_count: 0,
                    next_fire_at_ms: next_future_ms,
                    disable_after_fire: false,
                }
            }
        }
        CronMissedPolicy::RunOnce => {
            let grace_ms = job
                .payload
                .grace_window_ms
                .unwrap_or(CRON_DEFAULT_RUN_ONCE_GRACE_MS);
            if now_ms.saturating_sub(due_ms) <= grace_ms {
                CronReconcileDecision::FireOnce {
                    trigger_kind: if is_missed {
                        CronTriggerKind::MissedCoalesced
                    } else {
                        CronTriggerKind::Scheduled
                    },
                    coalesced_missed_count: if is_missed { missed_count } else { 0 },
                    next_fire_at_ms: None,
                    disable_after_fire: true,
                }
            } else {
                CronReconcileDecision::ExpireAndDisable
            }
        }
    }
}

/// Redacts all free-form string fields inside a `CronJobSummary` (`CS-10`).
pub fn redact_cron_job_summary(job: &mut CronJobSummary, redactor: &SecretRedactor) {
    job.cron_id = redactor.redact(&job.cron_id);
    job.project_id = redactor.redact(&job.project_id);
    if let Some(expr) = &mut job.schedule_expr {
        *expr = redactor.redact(expr);
    }
    job.payload.title = redactor.redact(&job.payload.title);
    job.payload.prompt = redactor.redact(&job.payload.prompt);
    if let Some(triple) = &mut job.payload.triple {
        triple.model_id = redactor.redact(&triple.model_id);
    }
    if let Some(tpl) = &mut job.payload.team_template_id {
        *tpl = redactor.redact(tpl);
    }
    for run in &mut job.payload.recent_runs {
        run.run_id = redactor.redact(&run.run_id);
        run.cron_id = redactor.redact(&run.cron_id);
        run.task_id = redactor.redact(&run.task_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_protocol::{CronJobPayload, WorkMode};

    fn utc_ms(year: i32, month: u32, day: u32, hour: u32, min: u32, sec: u32) -> i64 {
        Utc.with_ymd_and_hms(year, month, day, hour, min, sec)
            .single()
            .expect("valid utc date")
            .timestamp_millis()
    }

    #[test]
    fn five_field_parser_rejects_six_field_and_aliases_and_previews_three_occurrences() {
        let base = utc_ms(2026, 5, 1, 8, 30, 0);
        let clock = ManualCronClock::new_utc(base);

        assert!(!preview_cron_schedule("*/10 * * * * *", base, &clock).valid);
        assert!(!preview_cron_schedule("@daily", base, &clock).valid);
        assert!(!preview_cron_schedule("60 9 * * *", base, &clock).valid);
        assert!(!preview_cron_schedule("0 9 * *", base, &clock).valid);

        let daily = preview_cron_schedule("0 9 * * *", base, &clock);
        assert!(daily.valid);
        assert_eq!(daily.next_fire_times_ms.len(), 3);
        assert_eq!(daily.next_fire_times_ms[0], utc_ms(2026, 5, 1, 9, 0, 0));
        assert_eq!(daily.next_fire_times_ms[1], utc_ms(2026, 5, 2, 9, 0, 0));
        assert_eq!(daily.next_fire_times_ms[2], utc_ms(2026, 5, 3, 9, 0, 0));
    }

    #[test]
    fn evaluate_missed_windows_coalesces_24_hours_into_one_for_queue_and_zero_for_skip() {
        let start = utc_ms(2026, 5, 1, 0, 0, 0);
        let wake = utc_ms(2026, 5, 2, 0, 0, 0);
        let clock = ManualCronClock::new_utc(wake);

        let queue_job = CronJobSummary {
            cron_id: "cron-q".into(),
            project_id: "proj-1".into(),
            schedule_expr: Some("0 * * * *".into()),
            run_at_ms: None,
            missed_policy: CronMissedPolicy::Queue,
            max_runs: None,
            run_count: 0,
            enabled: true,
            payload: CronJobPayload {
                title: "Hourly Queue".into(),
                prompt: "Check health".into(),
                work_mode: WorkMode::Worktree,
                triple: None,
                permission_level: None,
                team_template_id: None,
                grace_window_ms: None,
                recent_runs: Vec::new(),
            },
            last_fired_at_ms: None,
            next_fire_at_ms: Some(start + 3_600_000), // 01:00..=24:00 = 24 missed windows
        };
        assert_eq!(
            evaluate_cron_due_window(&queue_job, wake, &clock, true),
            CronReconcileDecision::FireOnce {
                trigger_kind: CronTriggerKind::MissedCoalesced,
                coalesced_missed_count: 24,
                next_fire_at_ms: Some(utc_ms(2026, 5, 2, 1, 0, 0)),
                disable_after_fire: false,
            }
        );

        let mut skip_job = queue_job.clone();
        skip_job.missed_policy = CronMissedPolicy::Skip;
        assert_eq!(
            evaluate_cron_due_window(&skip_job, wake, &clock, true),
            CronReconcileDecision::SkipAndAdvance {
                next_fire_at_ms: Some(utc_ms(2026, 5, 2, 1, 0, 0)),
                enabled: true,
            }
        );
    }
}
