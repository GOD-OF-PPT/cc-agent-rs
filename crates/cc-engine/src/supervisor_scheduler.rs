//! Stateless Read-Only Supervisor Scheduler, Deterministic `SupervisorClock`,
//! `Shared Quota Guard` (`45m` / `Low`) Throttle Policy, `.agents/task/supervisor.md`
//! Redacted Audit Logger, and `15s` Burst-Coalesced / DND-Aware VAPID Escalation Notifier (`S-26`).
//!
//! Hard architectural invariants (`B-04`, `B-07`, `FD-5`, `S-26`):
//! - `RoleSlot::Supervisor` is permanently hard-locked to `PermissionLevel::ReadOnly` + `SharedReader` lease.
//! - Between patrols, **0** background supervisor subprocesses stay resident (`zero_resident_process == true`).
//! - `Periodic15m` strictly checks `current_progress_seq > last_inspected_event_seq`; if unchanged,
//!   it performs **0 wakeups, 0 subprocess spawns, and 0 token consumption**.
//! - When `Supervisor` shares a subscription pool with the primary executor at `QuotaHealth::Warning`
//!   (`>= settings.quota_warning_pct`, default `80%`), strictly reuses `S-20`
//!   `quota_router::evaluate_role_quota_policy` to throttle periodic patrol to `45m (15m × 3)`
//!   and downgrade effort to `EffortLevel::Low`.
//! - All outbound notes, escalations, and markdown logs pass through `SecretRedactor` (`CS-10`).

use crate::plan_manager::{
    SCOPED_ARTIFACT_MAX_BYTES, format_role_slot_str, read_scoped_task_artifact,
    write_scoped_task_artifact,
};
use crate::quota_router::{
    RoleQuotaDirective, clamp_effort_for_harness, evaluate_role_quota_policy, normalize_channel_id,
};
use crate::team_orchestrator::{ResolvedRoleExecutionTarget, resolve_role_execution_target};
use cc_crypto::SecretRedactor;
use cc_protocol::{
    EffectiveSettings, EffortLevel, HostDoctorReport, PermissionLevel, QuotaSnapshotDto, RoleSlot,
    SupervisorEscalationDto, SupervisorEscalationSeverity, SupervisorNoteEntry,
    SupervisorStatusSnapshot, SupervisorTrigger, TaskDetail, TaskStatus, TeamTemplateDto,
    VAPID_COALESCE_WINDOW_MS,
};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// Default incremental periodic check interval (`15 minutes`, `S-26` §一 #1).
pub const SUPERVISOR_DEFAULT_PERIODIC_MS: i64 = 15 * 60 * 1_000;
/// Throttled incremental periodic check interval under `Shared Quota Guard` (`45 minutes = 15m × 3`).
pub const SUPERVISOR_THROTTLED_PERIODIC_MS: i64 = 45 * 60 * 1_000;
/// Stall watchdog threshold (`20 minutes` of zero task progress while `Running` / `Planning`).
pub const SUPERVISOR_STALL_WATCHDOG_MS: i64 = 20 * 60 * 1_000;
/// Bounded sliding note window persisted in `SupervisorStatusSnapshot.recent_notes` (`S-26` §五).
pub const SUPERVISOR_MAX_RECENT_NOTES: usize = 200;
/// Maximum characters for a single supervisor note / escalation summary.
pub const SUPERVISOR_MAX_SUMMARY_CHARS: usize = 2_000;

/// Injectable deterministic clock abstraction for zero-sleep vertical TDD (`S-26` §6.1).
pub trait SupervisorClock: Send + Sync + 'static {
    fn now_ms(&self) -> i64;
}

/// Production wall-clock implementation backed by `SystemTime::now()`.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemSupervisorClock;

impl SupervisorClock for SystemSupervisorClock {
    fn now_ms(&self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }
}

/// Deterministic controllable clock for unit and integration tests (`S-26` §6.1).
#[derive(Debug)]
pub struct ManualSupervisorClock {
    now_ms: AtomicI64,
}

impl ManualSupervisorClock {
    pub fn new(initial_ms: i64) -> Self {
        Self {
            now_ms: AtomicI64::new(initial_ms),
        }
    }

    pub fn advance_ms(&self, delta_ms: i64) -> i64 {
        self.now_ms
            .fetch_add(delta_ms, Ordering::SeqCst)
            .saturating_add(delta_ms)
    }

    pub fn set_ms(&self, ts_ms: i64) {
        self.now_ms.store(ts_ms, Ordering::SeqCst);
    }
}

impl SupervisorClock for ManualSupervisorClock {
    fn now_ms(&self) -> i64 {
        self.now_ms.load(Ordering::SeqCst)
    }
}

/// Parses wire/MCP trigger string into `SupervisorTrigger`.
pub fn parse_supervisor_trigger_str(raw: Option<&str>) -> SupervisorTrigger {
    match raw
        .map(str::trim)
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "periodic_15m" | "periodic15m" | "periodic" | "15m" => SupervisorTrigger::Periodic15m,
        "stall_20m" | "stall20m" | "stall" | "20m" => SupervisorTrigger::Stall20m,
        _ => SupervisorTrigger::Event,
    }
}

/// Formats `SupervisorTrigger` as canonical snake_case string.
pub fn format_supervisor_trigger_str(trigger: SupervisorTrigger) -> &'static str {
    match trigger {
        SupervisorTrigger::Event => "event",
        SupervisorTrigger::Periodic15m => "periodic_15m",
        SupervisorTrigger::Stall20m => "stall_20m",
    }
}

/// Parses wire/MCP severity string into `SupervisorEscalationSeverity`.
pub fn parse_escalation_severity_str(raw: Option<&str>) -> SupervisorEscalationSeverity {
    match raw
        .map(str::trim)
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "warning" | "warn" => SupervisorEscalationSeverity::Warning,
        _ => SupervisorEscalationSeverity::Critical,
    }
}

/// Scrubs all free-form string fields inside `SupervisorEscalationDto` (`CS-10`).
pub fn redact_supervisor_escalation(
    esc: &mut SupervisorEscalationDto,
    redactor: &SecretRedactor,
) {
    if let Some(RoleSlot::Custom(ref mut custom)) = esc.raised_by {
        *custom = redactor.redact_cow(custom).into_owned();
    }
    esc.summary = redactor.redact_cow(&esc.summary).into_owned();
    if let Some(ref mut action) = esc.suggested_action {
        *action = redactor.redact_cow(action).into_owned();
    }
}

/// Scrubs all free-form string fields inside `SupervisorNoteEntry` (`CS-10`).
pub fn redact_supervisor_note(note: &mut SupervisorNoteEntry, redactor: &SecretRedactor) {
    note.summary = redactor.redact_cow(&note.summary).into_owned();
}

/// Scrubs all free-form string fields inside `SupervisorStatusSnapshot` (`CS-10`).
pub fn redact_supervisor_status(
    status: &mut SupervisorStatusSnapshot,
    redactor: &SecretRedactor,
) {
    if let Some(ref mut esc) = status.active_escalation {
        redact_supervisor_escalation(esc, redactor);
    }
    for note in &mut status.recent_notes {
        redact_supervisor_note(note, redactor);
    }
}

/// Resolved execution target and `Shared Quota Guard` throttling policy for `RoleSlot::Supervisor`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupervisorSchedulePolicy {
    pub resolved_target: ResolvedRoleExecutionTarget,
    pub periodic_interval_ms: i64,
    pub shared_quota_throttled: bool,
    pub paused_quota_exhausted: bool,
    pub quota_resets_at_ms: Option<i64>,
    pub throttle_reason: Option<&'static str>,
}

/// Resolves the `RoleSlot::Supervisor` runtime target and enforces `S-20` `Shared Quota Guard`
/// (`>= settings.quota_warning_pct` shared subscription pool -> `45m (15m × 3)` + `EffortLevel::Low`).
pub fn compute_supervisor_schedule_policy(
    task: &TaskDetail,
    template: &TeamTemplateDto,
    quota_snapshots: &[QuotaSnapshotDto],
    settings: &EffectiveSettings,
    doctor: Option<&HostDoctorReport>,
    now_ms: i64,
) -> SupervisorSchedulePolicy {
    let mut resolved = resolve_role_execution_target(
        &RoleSlot::Supervisor,
        template,
        task.permission_level,
        quota_snapshots,
        settings,
        doctor,
        now_ms,
    );
    // Hard architectural boundary: Supervisor is ALWAYS ReadOnly even if parent task is FullAuto.
    resolved.permission_level = PermissionLevel::ReadOnly;

    let sup_channel = normalize_channel_id(Some(&resolved.channel_id));
    let task_channel = normalize_channel_id(task.channel_id.as_deref());

    let shares_pool_with_task_default =
        resolved.triple.harness == task.default_triple.harness && sup_channel == task_channel;
    let shares_pool_with_peer_role = template
        .bindings
        .iter()
        .filter(|b| b.role != RoleSlot::Supervisor)
        .any(|b| {
            let primary_channel = normalize_channel_id(b.channel_id.as_deref());
            let matches_primary =
                resolved.triple.harness == b.primary_triple.harness && sup_channel == primary_channel;
            if matches_primary {
                return true;
            }
            let peer = resolve_role_execution_target(
                &b.role,
                template,
                task.permission_level,
                quota_snapshots,
                settings,
                doctor,
                now_ms,
            );
            let peer_channel = normalize_channel_id(Some(&peer.channel_id));
            resolved.triple.harness == peer.triple.harness && sup_channel == peer_channel
        });
    let shares_pool = shares_pool_with_task_default || shares_pool_with_peer_role;

    let raw_directive = evaluate_role_quota_policy(
        &RoleSlot::Supervisor,
        resolved.triple.harness,
        &sup_channel,
        quota_snapshots,
        settings,
        now_ms,
    );
    let directive = match raw_directive {
        // 100% Exhausted on Supervisor's resolved subscription ALWAYS pauses automated periodic wakeups,
        // even if sibling roles already fell back to another harness.
        exhausted @ RoleQuotaDirective::PausedQuotaExhausted { .. } => exhausted,
        other if shares_pool => other,
        _ => RoleQuotaDirective::FullSpeed,
    };

    match directive {
        RoleQuotaDirective::Throttled {
            interval_multiplier,
            min_interval_secs,
            downgrade_effort,
            reason,
        } => {
            let scaled =
                SUPERVISOR_DEFAULT_PERIODIC_MS.saturating_mul(i64::from(interval_multiplier));
            let min_ms = i64::try_from(min_interval_secs)
                .unwrap_or(i64::MAX / 1_000)
                .saturating_mul(1_000);
            let periodic_interval_ms = scaled.max(min_ms).max(SUPERVISOR_THROTTLED_PERIODIC_MS);
            if let Some(low_effort) = downgrade_effort {
                resolved.triple.effort = clamp_effort_for_harness(
                    resolved.triple.harness,
                    &resolved.triple.model_id,
                    low_effort,
                    doctor,
                );
            }
            SupervisorSchedulePolicy {
                resolved_target: resolved,
                periodic_interval_ms,
                shared_quota_throttled: true,
                paused_quota_exhausted: false,
                quota_resets_at_ms: None,
                throttle_reason: Some(reason),
            }
        }
        RoleQuotaDirective::PausedQuotaExhausted {
            earliest_reset_at_ms,
        } => {
            resolved.triple.effort = clamp_effort_for_harness(
                resolved.triple.harness,
                &resolved.triple.model_id,
                EffortLevel::Low,
                doctor,
            );
            SupervisorSchedulePolicy {
                resolved_target: resolved,
                periodic_interval_ms: SUPERVISOR_THROTTLED_PERIODIC_MS,
                shared_quota_throttled: true,
                paused_quota_exhausted: true,
                quota_resets_at_ms: earliest_reset_at_ms,
                throttle_reason: Some("shared_quota_exhausted"),
            }
        }
        RoleQuotaDirective::FullSpeed => SupervisorSchedulePolicy {
            resolved_target: resolved,
            periodic_interval_ms: SUPERVISOR_DEFAULT_PERIODIC_MS,
            shared_quota_throttled: false,
            paused_quota_exhausted: false,
            quota_resets_at_ms: None,
            throttle_reason: None,
        },
    }
}

/// Deterministic decision produced by `evaluate_supervisor_tick` for one task at timestamp `now_ms`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SupervisorTickDecision {
    /// Neither periodic nor stall deadline has elapsed.
    NotDue,
    /// Periodic check deadline elapsed, but `current_progress_seq <= last_inspected_event_seq`:
    /// **0 wakeups, 0 subprocesses, 0 tokens**.
    SkipPeriodicNoNewEvents { next_periodic_check_at_ms: i64 },
    /// Periodic check deadline elapsed with new progress events -> wake Supervisor statelessly.
    FirePeriodic {
        current_progress_seq: u64,
        last_inspected_event_seq: u64,
        next_periodic_check_at_ms: i64,
    },
    /// Active task (`Running` / `Planning`) had `>= 20m` of zero new progress -> fire stall watchdog.
    FireStall {
        stalled_ms: i64,
        next_stall_deadline_at_ms: i64,
    },
}

/// Pure deterministic evaluator for `Periodic15m` (or `45m` throttled) and `Stall20m` (`S-26` §一 #1).
#[allow(clippy::too_many_arguments)]
pub fn evaluate_supervisor_tick(
    task_status: TaskStatus,
    now_ms: i64,
    current_progress_seq: u64,
    last_inspected_event_seq: u64,
    last_progress_ts_ms: i64,
    next_periodic_check_at_ms: i64,
    stall_deadline_at_ms: Option<i64>,
    periodic_interval_ms: i64,
) -> SupervisorTickDecision {
    if matches!(task_status, TaskStatus::Completed | TaskStatus::Cancelled) {
        return SupervisorTickDecision::NotDue;
    }

    // Priority 1: `Stall20m` watchdog when task is actively Running/Planning with >= 20m zero progress.
    if matches!(task_status, TaskStatus::Running | TaskStatus::Planning) {
        let effective_stall_deadline = stall_deadline_at_ms
            .unwrap_or_else(|| last_progress_ts_ms.saturating_add(SUPERVISOR_STALL_WATCHDOG_MS));
        let stalled_ms = now_ms.saturating_sub(last_progress_ts_ms);
        if now_ms >= effective_stall_deadline && stalled_ms >= SUPERVISOR_STALL_WATCHDOG_MS {
            return SupervisorTickDecision::FireStall {
                stalled_ms,
                next_stall_deadline_at_ms: now_ms.saturating_add(SUPERVISOR_STALL_WATCHDOG_MS),
            };
        }
    }

    // Priority 2: `Periodic15m` (or `45m` throttled) incremental progress check.
    if now_ms >= next_periodic_check_at_ms {
        let next_due = now_ms.saturating_add(periodic_interval_ms.max(1_000));
        if current_progress_seq > last_inspected_event_seq {
            return SupervisorTickDecision::FirePeriodic {
                current_progress_seq,
                last_inspected_event_seq,
                next_periodic_check_at_ms: next_due,
            };
        }
        return SupervisorTickDecision::SkipPeriodicNoNewEvents {
            next_periodic_check_at_ms: next_due,
        };
    }

    SupervisorTickDecision::NotDue
}

/// Appends a redacted structured patrol note or escalation entry into `.agents/task/supervisor.md`
/// using symlink-safe scoped artifact writing (`S-26` §一 #3 / `CS-10`).
#[allow(clippy::too_many_arguments)]
pub fn append_supervisor_markdown_entry(
    worktree: &Path,
    trigger: SupervisorTrigger,
    raised_by: &RoleSlot,
    escalated: bool,
    summary: &str,
    details_or_suggestion: Option<&str>,
    ts_ms: i64,
    redactor: &SecretRedactor,
) -> Result<usize, String> {
    let clean_summary = redactor.redact_cow(summary.trim()).into_owned();
    let clean_extra = details_or_suggestion
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| redactor.redact_cow(s).into_owned());

    let existing = match read_scoped_task_artifact(worktree, "supervisor.md", redactor) {
        Ok(content) => content,
        Err(msg) if msg.starts_with("ARTIFACT_NOT_FOUND") => {
            "# Stateless Supervisor Audit Log\n\n".to_owned()
        }
        Err(other) => return Err(other),
    };

    let tag = if escalated {
        "ESCALATED_TO_USER"
    } else {
        "PATROL_NOTE"
    };
    let mut entry = format!(
        "## [{tag}] trigger={} role={} ts_ms={}\n\n{}\n",
        format_supervisor_trigger_str(trigger),
        format_role_slot_str(raised_by),
        ts_ms,
        clean_summary
    );
    if let Some(extra) = clean_extra {
        let heading = if escalated {
            "Suggested Action"
        } else {
            "Details"
        };
        entry.push_str(&format!("\n- **{heading}**: {extra}\n"));
    }
    entry.push('\n');

    let mut combined = existing;
    if !combined.ends_with('\n') {
        combined.push('\n');
    }
    combined.push_str(&entry);

    // Keep `.agents/task/supervisor.md` strictly within the 512 KiB artifact budget.
    let max_bytes = SCOPED_ARTIFACT_MAX_BYTES.saturating_sub(1024);
    if combined.len() > max_bytes {
        let mut cut = combined.len().saturating_sub(max_bytes);
        while cut < combined.len() && !combined.is_char_boundary(cut) {
            cut += 1;
        }
        combined = format!(
            "# Stateless Supervisor Audit Log (truncated older entries)\n\n{}",
            &combined[cut..]
        );
    }

    write_scoped_task_artifact(
        worktree,
        &RoleSlot::Supervisor,
        "supervisor.md",
        &combined,
        redactor,
    )
}

/// Parses `"HH:MM"` into minutes since midnight (`0..1440`).
fn parse_hhmm_minutes(hhmm: &str) -> Option<u16> {
    let mut parts = hhmm.trim().split(':');
    let hh: u16 = parts.next()?.parse().ok()?;
    let mm: u16 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || hh >= 24 || mm >= 60 {
        return None;
    }
    Some(hh * 60 + mm)
}

/// Evaluates whether UTC timestamp `now_ms` falls inside `[start_hhmm, end_hhmm)` (supports overnight wrap e.g. `23:00`–`07:00`).
pub fn is_timestamp_in_dnd_window(
    dnd_start_hhmm: Option<&str>,
    dnd_end_hhmm: Option<&str>,
    now_ms: i64,
) -> bool {
    let (Some(start_s), Some(end_s)) = (dnd_start_hhmm, dnd_end_hhmm) else {
        return false;
    };
    let (Some(start_min), Some(end_min)) =
        (parse_hhmm_minutes(start_s), parse_hhmm_minutes(end_s))
    else {
        return false;
    };
    if start_min == end_min {
        return false;
    }
    let secs_in_day = (now_ms.div_euclid(1_000)).rem_euclid(86_400);
    let minute_of_day = (secs_in_day / 60) as u16;
    if start_min < end_min {
        minute_of_day >= start_min && minute_of_day < end_min
    } else {
        minute_of_day >= start_min || minute_of_day < end_min
    }
}

/// Result of attempting to dispatch a content-free `S-05` VAPID wakeup for `escalate_to_user`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VapidEscalationOutcome {
    Dispatched {
        host_id: String,
        task_id: String,
        opaque_task_tag: String,
        subscriber_count: usize,
        ts_ms: i64,
    },
    Coalesced {
        host_id: String,
        task_id: String,
        coalesced_count: u32,
        window_ends_at_ms: i64,
    },
    SuppressedDnd {
        host_id: String,
        task_id: String,
        ts_ms: i64,
    },
    SuppressedTaskMuted {
        host_id: String,
        task_id: String,
        muted_until_ms: i64,
        ts_ms: i64,
    },
}

/// Host-side VAPID escalation notification seam enforcing `S-05` `15 s` burst coalescing,
/// per-task mute suppression (`B-07` / `S-29`), and global DND window suppression with zero
/// plaintext task content (`B-07` / `S-26`).
pub trait VapidEscalationNotifier: Send + Sync + 'static {
    fn notify_escalation(
        &self,
        host_id: &str,
        task_id: &str,
        settings: &EffectiveSettings,
        active_subscriptions: &[(String, String)],
        now_ms: i64,
    ) -> VapidEscalationOutcome;

    fn notify_task_wakeup(
        &self,
        host_id: &str,
        task_id: &str,
        task_muted_until_ms: Option<i64>,
        settings: &EffectiveSettings,
        active_subscriptions: &[(String, String)],
        now_ms: i64,
    ) -> VapidEscalationOutcome {
        if cc_protocol::is_muted_until_active(task_muted_until_ms, now_ms) {
            return VapidEscalationOutcome::SuppressedTaskMuted {
                host_id: host_id.to_owned(),
                task_id: task_id.to_owned(),
                muted_until_ms: task_muted_until_ms.unwrap_or(-1),
                ts_ms: now_ms,
            };
        }
        self.notify_escalation(host_id, task_id, settings, active_subscriptions, now_ms)
    }
}

#[derive(Debug, Clone)]
struct CoalesceWindowSlot {
    window_start_ms: i64,
    coalesced_count: u32,
}

/// Bounded sliding window for in-memory VAPID escalation outcome telemetry (`CS-12`).
pub const MAX_VAPID_HISTORY: usize = 256;

/// Default Host-side `15 s` burst-coalescing + DND-respecting VAPID escalation notifier.
#[derive(Debug, Default)]
pub struct CoalescingVapidEscalationNotifier {
    slots: Mutex<HashMap<(String, String), CoalesceWindowSlot>>,
    history: Mutex<Vec<VapidEscalationOutcome>>,
}

impl CoalescingVapidEscalationNotifier {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn recorded_outcomes(&self) -> Vec<VapidEscalationOutcome> {
        self.history
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    fn record_history(&self, outcome: VapidEscalationOutcome) {
        if let Ok(mut hist) = self.history.lock() {
            if hist.len() >= MAX_VAPID_HISTORY {
                let overflow = hist.len() + 1 - MAX_VAPID_HISTORY;
                hist.drain(..overflow);
            }
            hist.push(outcome);
        }
    }
}

impl VapidEscalationNotifier for CoalescingVapidEscalationNotifier {
    fn notify_task_wakeup(
        &self,
        host_id: &str,
        task_id: &str,
        task_muted_until_ms: Option<i64>,
        settings: &EffectiveSettings,
        active_subscriptions: &[(String, String)],
        now_ms: i64,
    ) -> VapidEscalationOutcome {
        if cc_protocol::is_muted_until_active(task_muted_until_ms, now_ms) {
            let out = VapidEscalationOutcome::SuppressedTaskMuted {
                host_id: host_id.to_owned(),
                task_id: task_id.to_owned(),
                muted_until_ms: task_muted_until_ms.unwrap_or(-1),
                ts_ms: now_ms,
            };
            self.record_history(out.clone());
            return out;
        }
        self.notify_escalation(host_id, task_id, settings, active_subscriptions, now_ms)
    }

    fn notify_escalation(
        &self,
        host_id: &str,
        task_id: &str,
        settings: &EffectiveSettings,
        active_subscriptions: &[(String, String)],
        now_ms: i64,
    ) -> VapidEscalationOutcome {
        if is_timestamp_in_dnd_window(
            settings.dnd_start_hhmm.as_deref(),
            settings.dnd_end_hhmm.as_deref(),
            now_ms,
        ) {
            let out = VapidEscalationOutcome::SuppressedDnd {
                host_id: host_id.to_owned(),
                task_id: task_id.to_owned(),
                ts_ms: now_ms,
            };
            self.record_history(out.clone());
            return out;
        }

        let key = (host_id.to_owned(), task_id.to_owned());
        if let Ok(mut guard) = self.slots.lock() {
            if let Some(slot) = guard.get_mut(&key)
                && now_ms.saturating_sub(slot.window_start_ms) < VAPID_COALESCE_WINDOW_MS
            {
                slot.coalesced_count = slot.coalesced_count.saturating_add(1);
                let out = VapidEscalationOutcome::Coalesced {
                    host_id: host_id.to_owned(),
                    task_id: task_id.to_owned(),
                    coalesced_count: slot.coalesced_count,
                    window_ends_at_ms: slot.window_start_ms.saturating_add(VAPID_COALESCE_WINDOW_MS),
                };
                self.record_history(out.clone());
                return out;
            }
            guard.insert(
                key,
                CoalesceWindowSlot {
                    window_start_ms: now_ms,
                    coalesced_count: 1,
                },
            );
        }

        // Content-free opaque 16-hex task tag (zero task title or alert plaintext leaks to push relay).
        let hash = blake3::hash(format!("{host_id}:{task_id}").as_bytes());
        let opaque_task_tag = hash.to_hex()[..16].to_owned();
        let out = VapidEscalationOutcome::Dispatched {
            host_id: host_id.to_owned(),
            task_id: task_id.to_owned(),
            opaque_task_tag,
            subscriber_count: active_subscriptions.len(),
            ts_ms: now_ms,
        };
        self.record_history(out.clone());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_protocol::{
        DisposalPolicy, ExecutorTriple, HarnessKind, QuotaHealth, builtin_equivalence_groups,
        builtin_team_templates,
    };

    fn sample_settings() -> EffectiveSettings {
        EffectiveSettings {
            host_id: "host-mac".into(),
            default_triple: ExecutorTriple {
                harness: HarnessKind::Claude,
                model_id: "claude-sonnet-4-6".into(),
                effort: EffortLevel::High,
            },
            permission_level: PermissionLevel::FullAuto,
            disposal_policy: DisposalPolicy::CreatePr,
            relay_url: None,
            managed_clone_root: "~/.cc-agent-rs/repos".into(),
            dnd_start_hhmm: None,
            dnd_end_hhmm: None,
            dnd_timezone: None,
            equivalence_groups: builtin_equivalence_groups(),
            quota_warning_pct: 80,
        }
    }

    #[test]
    fn tick_evaluator_skips_periodic_with_zero_new_events_and_fires_on_new_events_or_20m_stall() {
        // 15m elapsed, 0 new events -> SkipPeriodicNoNewEvents
        let skip = evaluate_supervisor_tick(
            TaskStatus::PausedStandby,
            1_000_000 + SUPERVISOR_DEFAULT_PERIODIC_MS,
            42,
            42,
            1_000_000,
            1_000_000 + SUPERVISOR_DEFAULT_PERIODIC_MS,
            None,
            SUPERVISOR_DEFAULT_PERIODIC_MS,
        );
        assert!(matches!(
            skip,
            SupervisorTickDecision::SkipPeriodicNoNewEvents { .. }
        ));

        // 15m elapsed, new event seq 43 > 42 -> FirePeriodic
        let fire_p = evaluate_supervisor_tick(
            TaskStatus::PausedStandby,
            1_000_000 + SUPERVISOR_DEFAULT_PERIODIC_MS,
            43,
            42,
            1_000_000 + 60_000,
            1_000_000 + SUPERVISOR_DEFAULT_PERIODIC_MS,
            None,
            SUPERVISOR_DEFAULT_PERIODIC_MS,
        );
        assert!(matches!(
            fire_p,
            SupervisorTickDecision::FirePeriodic {
                current_progress_seq: 43,
                last_inspected_event_seq: 42,
                ..
            }
        ));

        // 20m zero progress on Running task -> FireStall
        let fire_s = evaluate_supervisor_tick(
            TaskStatus::Running,
            1_000_000 + SUPERVISOR_STALL_WATCHDOG_MS,
            42,
            42,
            1_000_000,
            1_000_000 + SUPERVISOR_THROTTLED_PERIODIC_MS,
            Some(1_000_000 + SUPERVISOR_STALL_WATCHDOG_MS),
            SUPERVISOR_THROTTLED_PERIODIC_MS,
        );
        assert!(matches!(fire_s, SupervisorTickDecision::FireStall { .. }));
    }

    #[test]
    fn shared_quota_guard_throttles_supervisor_to_45m_and_low_effort() {
        let mut tpl = builtin_team_templates().into_iter().next().expect("tpl");
        // Share Claude default subscription between Implementer & Supervisor
        if let Some(imp) = tpl
            .bindings
            .iter_mut()
            .find(|b| b.role == RoleSlot::Implementer)
        {
            imp.primary_triple = ExecutorTriple {
                harness: HarnessKind::Claude,
                model_id: "claude-sonnet-4-6".into(),
                effort: EffortLevel::High,
            };
            imp.channel_id = Some("default".into());
        }
        let task = TaskDetail {
            host_id: "host-mac".into(),
            task_id: "task-s26".into(),
            project_id: "proj-1".into(),
            title: "Supervisor Quota Test".into(),
            work_mode: cc_protocol::WorkMode::Worktree,
            status: TaskStatus::Running,
            last_turn_seq: 1,
            permission_level: PermissionLevel::FullAuto,
            default_triple: ExecutorTriple {
                harness: HarnessKind::Claude,
                model_id: "claude-sonnet-4-6".into(),
                effort: EffortLevel::High,
            },
            channel_id: Some("default".into()),
            disposal_policy: DisposalPolicy::CreatePr,
            branch_name: None,
            base_branch: None,
            worktree_path: None,
            pending_approval_count: 0,
            session_trust_rules: vec![],
            checkpoints: None,
            safe_switchback: None,
            external_takeover: None,
            goal_state: None,
            active_plan: None,
            team_topology: None,
            muted_until_ms: None,
            archived_at_ms: None,
            created_at_ms: 1_000,
            updated_at_ms: 1_000,
        };
        let quotas = vec![QuotaSnapshotDto {
            harness: HarnessKind::Claude,
            channel_id: "default".into(),
            usage_pct: 85.0,
            health: QuotaHealth::Warning,
            resets_at_ms: Some(9_999_999),
            updated_at_ms: 1_000,
        }];
        let policy = compute_supervisor_schedule_policy(
            &task,
            &tpl,
            &quotas,
            &sample_settings(),
            None,
            2_000,
        );
        assert!(policy.shared_quota_throttled);
        assert_eq!(policy.periodic_interval_ms, SUPERVISOR_THROTTLED_PERIODIC_MS);
        assert_eq!(policy.resolved_target.triple.effort, EffortLevel::Low);
        assert_eq!(
            policy.resolved_target.permission_level,
            PermissionLevel::ReadOnly
        );
    }

    #[test]
    fn vapid_notifier_enforces_15s_burst_coalescing_and_overnight_dnd() {
        let notifier = CoalescingVapidEscalationNotifier::new();
        let mut settings = sample_settings();
        settings.dnd_start_hhmm = Some("23:00".into());
        settings.dnd_end_hhmm = Some("07:00".into());

        // 23:30 UTC -> SuppressedDnd
        let dnd_ts = (23 * 3600 + 30 * 60) * 1_000;
        let out_dnd = notifier.notify_escalation("host-mac", "task-1", &settings, &[], dnd_ts);
        assert!(matches!(out_dnd, VapidEscalationOutcome::SuppressedDnd { .. }));

        // 12:00 UTC -> Dispatched, then 5s later -> Coalesced, then 16s later -> Dispatched
        let noon_ts = 12 * 3600 * 1_000;
        let out1 = notifier.notify_escalation("host-mac", "task-1", &settings, &[], noon_ts);
        assert!(matches!(out1, VapidEscalationOutcome::Dispatched { .. }));
        let out2 =
            notifier.notify_escalation("host-mac", "task-1", &settings, &[], noon_ts + 5_000);
        assert!(matches!(
            out2,
            VapidEscalationOutcome::Coalesced {
                coalesced_count: 2,
                ..
            }
        ));
        let out3 =
            notifier.notify_escalation("host-mac", "task-1", &settings, &[], noon_ts + 16_000);
        assert!(matches!(out3, VapidEscalationOutcome::Dispatched { .. }));

        // Verify sliding window cap (`MAX_VAPID_HISTORY = 256`) prevents unbounded growth (`CS-12`).
        for idx in 0..300_i64 {
            notifier.notify_escalation(
                "host-mac",
                "task-1",
                &settings,
                &[],
                noon_ts + 30_000 + idx * 1_000,
            );
        }
        assert_eq!(notifier.recorded_outcomes().len(), MAX_VAPID_HISTORY);
    }

    #[test]
    fn shared_quota_guard_detects_orchestrator_pool_sharing_on_builtin_template_and_exhausted_pause()
    {
        // Unmodified built-in 5-role template: Orchestrator=Claude/default, Implementer=Agy/default, Supervisor=Claude/default
        let tpl = builtin_team_templates().into_iter().next().expect("tpl");
        let task = TaskDetail {
            host_id: "host-mac".into(),
            task_id: "task-s26-builtin".into(),
            project_id: "proj-1".into(),
            title: "Builtin Template Orchestrator Sharing".into(),
            work_mode: cc_protocol::WorkMode::Worktree,
            status: TaskStatus::Running,
            last_turn_seq: 1,
            permission_level: PermissionLevel::FullAuto,
            default_triple: ExecutorTriple {
                harness: HarnessKind::Agy,
                model_id: "gemini-2.5-pro".into(),
                effort: EffortLevel::High,
            },
            channel_id: Some("default".into()),
            disposal_policy: DisposalPolicy::CreatePr,
            branch_name: None,
            base_branch: None,
            worktree_path: None,
            pending_approval_count: 0,
            session_trust_rules: vec![],
            checkpoints: None,
            safe_switchback: None,
            external_takeover: None,
            goal_state: None,
            active_plan: None,
            team_topology: None,
            muted_until_ms: None,
            archived_at_ms: None,
            created_at_ms: 1_000,
            updated_at_ms: 1_000,
        };
        let warning_quotas = vec![QuotaSnapshotDto {
            harness: HarnessKind::Claude,
            channel_id: "default".into(),
            usage_pct: 85.0,
            health: QuotaHealth::Warning,
            resets_at_ms: Some(9_999_999),
            updated_at_ms: 1_000,
        }];
        let warning_policy = compute_supervisor_schedule_policy(
            &task,
            &tpl,
            &warning_quotas,
            &sample_settings(),
            None,
            2_000,
        );
        assert!(warning_policy.shared_quota_throttled);
        assert!(!warning_policy.paused_quota_exhausted);
        assert_eq!(
            warning_policy.periodic_interval_ms,
            SUPERVISOR_THROTTLED_PERIODIC_MS
        );
        assert_eq!(warning_policy.resolved_target.triple.effort, EffortLevel::Low);

        // 100% Exhausted -> paused_quota_exhausted=true with resets_at_ms preserved
        let exhausted_quotas = vec![QuotaSnapshotDto {
            harness: HarnessKind::Claude,
            channel_id: "default".into(),
            usage_pct: 100.0,
            health: QuotaHealth::Exhausted,
            resets_at_ms: Some(9_999_999),
            updated_at_ms: 1_000,
        }];
        let exhausted_policy = compute_supervisor_schedule_policy(
            &task,
            &tpl,
            &exhausted_quotas,
            &sample_settings(),
            None,
            2_000,
        );
        assert!(exhausted_policy.shared_quota_throttled);
        assert!(exhausted_policy.paused_quota_exhausted);
        assert_eq!(exhausted_policy.quota_resets_at_ms, Some(9_999_999));
    }
}
