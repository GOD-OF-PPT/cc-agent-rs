//! Deterministic `ScriptedMockHarness` driving all 6 `S-06` extreme replay scenarios (`CS-11`).
//!
//! Zero network, zero disk, zero child process spawning. All outbound string payloads pass
//! through `cc_crypto::SecretRedactor` before entering `EventSink` (`CS-10`).

use crate::harness::{
    AdapterCancelToken, AdapterError, ApprovalWaitOutcome, DesignImageGenerator,
    DesignImageRequest, EventSink, GeneratedDesignImage, HarnessAdapter, HarnessCapabilities,
    PendingToolApprovalRequest, QuotaSample, SteerReceiver, TurnOutcome, TurnSpec,
};
use crate::safe_cmd_ast::SafeCommandAstEvaluator;
use cc_crypto::SecretRedactor;
use cc_protocol::{
    AppError, DomainEvent, ErrorCode, HarnessKind, PermissionLevel, QuotaHealth, RecoveryAction,
    SteerMode, ToolCategory, TurnErrorCategory,
};
use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::Notify;

/// Canonical 6 built-in `S-06` extreme scenarios plus deterministic fault injection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MockScenarioId {
    /// `scenario-06-happy-stream`: 5-line thinking fade -> auto-collapse + Markdown/Rust code + TPS + Steer/Interrupt.
    HappyStream,
    /// `scenario-06-slow-5s-escape`: simulated slow/stalled turn delivery & timeout recovery.
    Slow5sEscape,
    /// `scenario-06-scroll-lock-and-manual-toggle`: mid-thinking gate + 60 rapid `MessageDelta` bursts.
    ScrollLockAndManualToggle,
    /// `scenario-06-ime-and-draft-persistence`: clean Chinese prompt echo & dedup verification.
    ImeAndDraftPersistence,
    /// `scenario-06-offline-mailbox-and-skip`: offline queue & stale causality skip support.
    OfflineMailboxAndSkip,
    /// `scenario-06-long-stream-backfill`: 10,000-event historical pagination dataset.
    LongStreamBackfill,
    /// State 6 (`Error-Recoverable`): scripted `TurnFailed` with `TURN_EXECUTION_FAILED`.
    TurnExecutionFailure,
    /// `S-11` #1: 5 contiguous `ReadOnly` -> `FileEdit` -> 2 `ReadOnly` -> `ShellExec(exit 0)`.
    ReadonlyCollapseAndUserToggle,
    /// `S-11` #2: truncated `ShellExec` + failed `ShellExec(exit 101)` auto-expanded + trailing text.
    ShellFailAndTruncatedOutput,
    /// `S-11` #3: `NativeLive` mid-turn steer + `AuthExpired` (`HARNESS_AUTH_EXPIRED`) classification.
    NativeSteerAndAuthExpired,
    /// `S-12` #1: `@file`/`@dir` fuzzy search, `:Lstart-Lend` line slicing, and scoped `/` commands.
    AtMentionsAndSlashScope,
    /// `S-12` #2: `256 KiB` chunked image upload, dual-track `.agents/task/assets/` injection & preview.
    ImageChunkUploadAndPreview,
    /// `S-12` #3: Chinese IME guard harmony & offline guarded image upload.
    ImeHarmonyAndOffline,
    /// `S-13` #1: regular command approval with rewrite + session trust + high-risk `git push` without trust.
    ApprovalRewriteAndTrust,
    /// `S-13` #2: sticky approval banner + dual-device race while editing `updatedInput`.
    DualDeviceRaceAndStickyBanner,
    /// `S-13` #3: 30-min warm hibernation (`hibernated = 1`) wakeup + offline approval mailbox.
    HibernatedAndOfflineApproval,
    /// `S-14` #1: 10,000-line diff Stage-1 `< 20 ms` + collapsed `Cargo.lock` & `.png` binary.
    Diff10kAndCollapse,
    /// `S-14` #2: multi-file inline comments persisted across task switches + batch rework turn.
    InlineCommentsBatchRework,
    /// `S-14` #3: Desktop `在 Zed 中打开` (`EXTERNAL_IDE_NOT_FOUND` recovery), `< 1100px` drawer & iOS switcher.
    ExternalIdeAndResponsive,
    /// `S-17` #1: AGY ACP dynamic model discovery + native image block + read-only capsule + approval.
    AgyAcpHappyAndImage,
    /// `S-17` #2: AGY `SoftPreempt` immediate thinking cancel + mutating tool 10s wait + `force_preempt`.
    SoftPreemptWaitAndForce,
    /// `S-17` #3: `HARNESS_AUTH_EXPIRED` -> `PausedStandby` -> desktop PTY `agy login` -> `ResumeSuspendedTurn`.
    AuthExpiredPtyReloginResume,
    /// `S-18` #1: Codex app-server happy stream, effort clamping, `NativeLive` steer & `QuotaUpdated`.
    Scenario18CodexHappySteerAndQuota,
    /// `S-18` #2: Codex reverse command approval & Layer-0 `CommandSafetyGuard` block even in `FullAuto`.
    Scenario18CodexApprovalAndLayer0Block,
    /// `S-18` #3: Codex `RateLimitExhausted` vs `TransientNetwork` strict classification.
    Scenario18CodexRateLimitVsTransientNetwork,
    /// `S-19` #1: All 4 production Harnesses + Codex effort clamp + Droid slow cold boot (`150ms–15s`).
    Scenario19DroidSlowBootAndFourHarnesses,
    /// `S-19` #2: Multi-subscription `Channel` pool (`default` / `sub-b`) & zero-handoff in-pool switch.
    Scenario19DualChannelZeroHandoffSwitch,
    /// `S-19` #3: Droid `> 15s` `HARNESS_BOOT_TIMEOUT` retry + Codex/Droid `HARNESS_AUTH_EXPIRED` PTY relogin.
    Scenario19DroidBootTimeoutAndCodexAuthRecovery,
    /// `S-20` #1: Three-level quota health (`<80%` -> `85% Warning + Shared Quota Guard` -> `100% Exhausted`).
    Scenario20QuotaTiersAndSharedGuard,
    /// `S-20` #2: False rate-limit zero-switch (`TransientNetwork` 503/proxy retry with 0 mis-switches).
    Scenario20FalseRateLimitZeroSwitch,
    /// `S-20` #3: Deterministic 3-tier resolution (standby channel -> `opus-5.5` equivalence -> project fallback -> countdown).
    Scenario20ThreeTierResolutionAndSettings,
    /// `S-21` #1 (`GAS-02`): Opus 5.5 rate-limit lossless handoff + Lineage Bridge + Safe-Point Switchback.
    Scenario21Gas02OpusHandoffAndSwitchback,
    /// `S-21` #2: Multi-hop `Codex -> AGY -> Claude` Lineage Bridge & `/handoff` slash command.
    Scenario21MultiHopLineageAndSlashHandoff,
    /// `S-21` #3: `HANDOFF_ARTIFACT_FAILED` rollback preserving original session 100% intact.
    Scenario21HandoffFailureRollback,
    /// `S-22` #1: External CLI incremental discovery, `EXTERNAL_SESSION_LOCKED` readonly preview & unlock.
    Scenario22ExternalDiscoveryAndLockGuard,
    /// `S-22` #2: External session takeover, release resume command & byte-cursor delta catch-up.
    Scenario22TakeoverReleaseAndDeltaSync,
    /// `S-22` #3 (`SR-10-CPU`): 5 MiB zero-copy `Cow<'a, str>` JSONL redaction benchmark (`< 40 ms`).
    Scenario22ZeroCopy5MibRedactionBench,
    /// `S-23` #1 (`GAS-01`): Offline 3-turn Goal 2.0 loop with AC ratchet locking, 78% auto `/handoff` rotation & Verify Gate exit 0.
    Scenario23Gas01GoalRatchetAndRotation,
    /// `S-23` #2: Agent attempts to tamper with locked AC in `.agents/task/goal.json` + 3-turn stall circuit breaker.
    Scenario23RatchetTamperAndStallBreaker,
    /// `S-23` #3: Six Goal control primitives (`arm`/`update`/`pause`/`resume`/`verify_now`/`stop`) & offline queue.
    Scenario23SixControlsAndOfflineQueue,
    /// `S-24` #1: Local `rmcp` `submit_plan` 4-step DAG approval, revision feedback & re-submission.
    Scenario24SubmitPlan4StepDag,
    /// `S-24` #2: Dual-device `DecidePlan` race & offline `PlanAlreadyDecided` skip.
    Scenario24DualDevicePlanRace,
    /// `S-25` #1: 5-role decoupled dispatch, single-worktree `1 ExclusiveWriter + N SharedReader` & 0-process Orchestrator wakeup.
    Scenario25FiveRoleDecoupledDispatchAndWriteLease,
    /// `S-25` #2: Hard `ReadOnly` Reviewer lock even in `FullAuto`, `.agents/task/review.md` & `request_changes` auto-rework.
    Scenario25ReviewerRequestChangesAndReadonlyLock,
    /// `S-25` #3: `propose_agents_md_sync` Unified Diff confirmation card, baseline conflict & atomic apply.
    Scenario25AgentsMdDiffProposalApproveReject,
    /// `S-26` #1: Deterministic clock 3-trigger wakeup, 0 idle processes, Shared Quota Guard 45m/Low throttle & role allowlists.
    Scenario26StatelessThreeTriggersZeroIdleProc,
    /// `S-26` #2: Single-Flight coalescing (peak <= 1 supervisor proc) + 20m stall watchdog calling `escalate_to_user`.
    Scenario26SingleFlightCoalesceAnd20mStallEscalation,
    /// `S-26` #3: Escalation banner steer/pause/dismiss convergence + Composer draft preservation.
    Scenario26EscalationBannerSteerAndDismiss,
    /// `S-27` #1 (`GAS-03`): 5-role DAG -> Codex zero-Key `generate_image` -> Adopt -> AGY ACP `image` -> Diff/PR.
    Scenario27Gas03FiveRoleCodexImageAdoptAgyPr,
    /// `S-27` #2: Codex unavailable/quota exhausted -> zero-Key fallback local mockup upload -> Adopt -> downstream restore.
    Scenario27CodexUnavailableFallbackLocalMockup,
    /// `S-27` #3: Dual-device concurrent Adopt race, offline Adopt mailbox, & iOS 32MiB adopted-asset pinning.
    Scenario27DualDeviceAdoptRace,
}

impl MockScenarioId {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::HappyStream => "scenario-06-happy-stream",
            Self::Slow5sEscape => "scenario-06-slow-5s-escape",
            Self::ScrollLockAndManualToggle => "scenario-06-scroll-lock-and-manual-toggle",
            Self::ImeAndDraftPersistence => "scenario-06-ime-and-draft-persistence",
            Self::OfflineMailboxAndSkip => "scenario-06-offline-mailbox-and-skip",
            Self::LongStreamBackfill => "scenario-06-long-stream-backfill",
            Self::TurnExecutionFailure => "scenario-06-turn-execution-failure",
            Self::ReadonlyCollapseAndUserToggle => "scenario-11-readonly-collapse-and-user-toggle",
            Self::ShellFailAndTruncatedOutput => "scenario-11-shell-fail-and-truncated-output",
            Self::NativeSteerAndAuthExpired => "scenario-11-native-steer-and-auth-expired",
            Self::AtMentionsAndSlashScope => "scenario-12-at-mentions-and-slash-scope",
            Self::ImageChunkUploadAndPreview => "scenario-12-image-chunk-upload-and-preview",
            Self::ImeHarmonyAndOffline => "scenario-12-ime-harmony-and-offline",
            Self::ApprovalRewriteAndTrust => "scenario-13-approval-rewrite-and-trust",
            Self::DualDeviceRaceAndStickyBanner => "scenario-13-dual-device-race-and-sticky-banner",
            Self::HibernatedAndOfflineApproval => "scenario-13-hibernated-and-offline-approval",
            Self::Diff10kAndCollapse => "scenario-14-10k-line-diff-and-collapse",
            Self::InlineCommentsBatchRework => "scenario-14-inline-comments-batch-rework",
            Self::ExternalIdeAndResponsive => "scenario-14-external-ide-and-responsive",
            Self::AgyAcpHappyAndImage => "scenario-17-agy-acp-happy-and-image",
            Self::SoftPreemptWaitAndForce => "scenario-17-soft-preempt-wait-and-force",
            Self::AuthExpiredPtyReloginResume => "scenario-17-auth-expired-pty-relogin-resume",
            Self::Scenario18CodexHappySteerAndQuota => "scenario-18-codex-happy-steer-and-quota",
            Self::Scenario18CodexApprovalAndLayer0Block => {
                "scenario-18-codex-approval-and-layer0-block"
            }
            Self::Scenario18CodexRateLimitVsTransientNetwork => {
                "scenario-18-codex-rate-limit-vs-transient-network"
            }
            Self::Scenario19DroidSlowBootAndFourHarnesses => {
                "scenario-19-droid-slow-boot-and-four-harnesses"
            }
            Self::Scenario19DualChannelZeroHandoffSwitch => {
                "scenario-19-dual-channel-zero-handoff-switch"
            }
            Self::Scenario19DroidBootTimeoutAndCodexAuthRecovery => {
                "scenario-19-droid-boot-timeout-and-codex-auth-recovery"
            }
            Self::Scenario20QuotaTiersAndSharedGuard => "scenario-20-quota-tiers-and-shared-guard",
            Self::Scenario20FalseRateLimitZeroSwitch => "scenario-20-false-rate-limit-zero-switch",
            Self::Scenario20ThreeTierResolutionAndSettings => {
                "scenario-20-three-tier-resolution-and-settings"
            }
            Self::Scenario21Gas02OpusHandoffAndSwitchback => {
                "scenario-21-gas02-opus-handoff-and-switchback"
            }
            Self::Scenario21MultiHopLineageAndSlashHandoff => {
                "scenario-21-multi-hop-lineage-and-slash-handoff"
            }
            Self::Scenario21HandoffFailureRollback => "scenario-21-handoff-failure-rollback",
            Self::Scenario22ExternalDiscoveryAndLockGuard => {
                "scenario-22-external-discovery-and-lock-guard"
            }
            Self::Scenario22TakeoverReleaseAndDeltaSync => {
                "scenario-22-takeover-release-and-delta-sync"
            }
            Self::Scenario22ZeroCopy5MibRedactionBench => {
                "scenario-22-zero-copy-5mib-redaction-bench"
            }
            Self::Scenario23Gas01GoalRatchetAndRotation => {
                "scenario-23-gas01-offline-goal-ratchet-and-rotation"
            }
            Self::Scenario23RatchetTamperAndStallBreaker => {
                "scenario-23-ratchet-tamper-and-stall-breaker"
            }
            Self::Scenario23SixControlsAndOfflineQueue => {
                "scenario-23-six-controls-and-offline-queue"
            }
            Self::Scenario24SubmitPlan4StepDag => {
                "scenario-24-submit-plan-4step-dag-approve-and-revise"
            }
            Self::Scenario24DualDevicePlanRace => {
                "scenario-24-dual-device-plan-race-and-offline-skip"
            }
            Self::Scenario25FiveRoleDecoupledDispatchAndWriteLease => {
                "scenario-25-five-role-decoupled-dispatch-and-write-lease"
            }
            Self::Scenario25ReviewerRequestChangesAndReadonlyLock => {
                "scenario-25-reviewer-request-changes-and-readonly-lock"
            }
            Self::Scenario25AgentsMdDiffProposalApproveReject => {
                "scenario-25-agents-md-diff-proposal-approve-reject"
            }
            Self::Scenario26StatelessThreeTriggersZeroIdleProc => {
                "scenario-26-stateless-three-triggers-zero-idle-proc"
            }
            Self::Scenario26SingleFlightCoalesceAnd20mStallEscalation => {
                "scenario-26-single-flight-coalesce-and-20m-stall-escalation"
            }
            Self::Scenario26EscalationBannerSteerAndDismiss => {
                "scenario-26-escalation-banner-steer-and-dismiss"
            }
            Self::Scenario27Gas03FiveRoleCodexImageAdoptAgyPr => {
                "scenario-27-gas03-five-role-codex-image-adopt-agy-pr"
            }
            Self::Scenario27CodexUnavailableFallbackLocalMockup => {
                "scenario-27-codex-unavailable-fallback-local-mockup"
            }
            Self::Scenario27DualDeviceAdoptRace => "scenario-27-dual-device-adopt-race",
        }
    }
}

/// Optional deterministic synchronization gate so vertical tests can inject `SteerTurn` or
/// `InterruptTask` at an exact point mid-thinking without relying on wall-clock sleeps.
#[derive(Debug, Default)]
pub struct MockTurnGate {
    entered: std::sync::atomic::AtomicBool,
    entered_thinking: Notify,
    release_thinking: Notify,
    is_released: std::sync::atomic::AtomicBool,
}

impl MockTurnGate {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub async fn wait_entered_thinking(&self) {
        if self.entered.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let notified = self.entered_thinking.notified();
        if self.entered.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        notified.await;
    }

    pub fn release(&self) {
        self.is_released
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.release_thinking.notify_waiters();
    }

    fn signal_entered_thinking(&self) {
        self.entered
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.entered_thinking.notify_waiters();
    }

    async fn wait_release(&self) {
        if self.is_released.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let notified = self.release_thinking.notified();
        if self.is_released.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        notified.await;
    }
}

/// Recorded downstream turn image-delivery telemetry for `S-27` (`GAS-03`) integration assertions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedMockTurnDelivery {
    pub role: cc_protocol::RoleSlot,
    pub harness: HarnessKind,
    pub image_count: usize,
    pub asset_hashes: Vec<String>,
    pub expanded_context: Option<String>,
}

const MAX_RECORDED_MOCK_TURNS: usize = 64;

/// Deterministic fake `HarnessAdapter` implementing `S-06` §6.1 replay theater.
#[derive(Clone)]
pub struct ScriptedMockHarness {
    harness: HarnessKind,
    scenario: Arc<Mutex<MockScenarioId>>,
    step_delay: Duration,
    thinking_gate: Arc<Mutex<Option<Arc<MockTurnGate>>>>,
    redactor: Arc<SecretRedactor>,
    design_image_failure: Arc<Mutex<Option<ErrorCode>>>,
    custom_design_image: Arc<Mutex<Option<GeneratedDesignImage>>>,
    recorded_deliveries: Arc<Mutex<Vec<RecordedMockTurnDelivery>>>,
}

impl ScriptedMockHarness {
    pub fn new(harness: HarnessKind, scenario: MockScenarioId) -> Self {
        Self {
            harness,
            scenario: Arc::new(Mutex::new(scenario)),
            step_delay: Duration::from_millis(0),
            thinking_gate: Arc::new(Mutex::new(None)),
            redactor: Arc::new(SecretRedactor::new()),
            design_image_failure: Arc::new(Mutex::new(None)),
            custom_design_image: Arc::new(Mutex::new(None)),
            recorded_deliveries: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn set_design_image_failure(&self, failure: Option<ErrorCode>) {
        if let Ok(mut guard) = self.design_image_failure.lock() {
            *guard = failure;
        }
    }

    pub fn set_custom_design_image(&self, image: Option<GeneratedDesignImage>) {
        if let Ok(mut guard) = self.custom_design_image.lock() {
            *guard = image;
        }
    }

    pub fn recorded_turn_deliveries(&self) -> Vec<RecordedMockTurnDelivery> {
        self.recorded_deliveries
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    fn record_turn_delivery(&self, spec: &TurnSpec) {
        if let Ok(mut guard) = self.recorded_deliveries.lock() {
            if guard.len() >= MAX_RECORDED_MOCK_TURNS {
                let overflow = guard.len() + 1 - MAX_RECORDED_MOCK_TURNS;
                guard.drain(..overflow);
            }
            guard.push(RecordedMockTurnDelivery {
                role: spec.role.clone(),
                harness: spec.triple.harness,
                image_count: spec.image_attachments.len(),
                asset_hashes: spec.asset_hashes.clone(),
                expanded_context: spec.expanded_context.clone(),
            });
        }
    }

    pub fn with_step_delay(mut self, step_delay: Duration) -> Self {
        self.step_delay = step_delay;
        self
    }

    pub fn set_scenario(&self, scenario: MockScenarioId) {
        if let Ok(mut guard) = self.scenario.lock() {
            *guard = scenario;
        }
    }

    pub fn set_thinking_gate(&self, gate: Option<Arc<MockTurnGate>>) {
        if let Ok(mut guard) = self.thinking_gate.lock() {
            *guard = gate;
        }
    }

    pub fn current_scenario(&self) -> MockScenarioId {
        self.scenario
            .lock()
            .map(|g| *g)
            .unwrap_or(MockScenarioId::HappyStream)
    }

    fn steer_mode_for(harness: HarnessKind) -> SteerMode {
        match harness {
            HarnessKind::Codex | HarnessKind::Claude => SteerMode::NativeLive,
            HarnessKind::Agy | HarnessKind::Droid => SteerMode::SoftPreempt,
        }
    }

    fn redact(&self, input: &str) -> String {
        self.redactor.redact_cow(input).into_owned()
    }

    fn redact_goal_state(&self, gs: &mut cc_protocol::GoalStateSnapshot) {
        gs.contract.objective = self.redact(&gs.contract.objective);
        if let Some(cmd) = &mut gs.contract.verify_command {
            *cmd = self.redact(cmd);
        }
        gs.contract.completion_promise = self.redact(&gs.contract.completion_promise);
        for ac in &mut gs.contract.acceptance_criteria {
            ac.id = self.redact(&ac.id);
            ac.title = self.redact(&ac.title);
            ac.evidence = self.redact(&ac.evidence);
        }
        if let Some(excerpt) = &mut gs.last_verify_output_excerpt {
            *excerpt = self.redact(excerpt);
        }
        if let Some(reason) = &mut gs.status_reason {
            *reason = self.redact(reason);
        }
    }

    fn redact_app_error(&self, err: &mut AppError) {
        err.summary = self.redact(&err.summary);
        if let Some(host) = &mut err.host_id {
            *host = self.redact(host);
        }
        if let Some(drift) = &mut err.drift_conflict {
            for file in &mut drift.drifted_files {
                *file = self.redact(file);
            }
        }
        if let Some(files) = &mut err.conflict_files {
            for file in files.iter_mut() {
                *file = self.redact(file);
            }
        }
    }

    async fn emit_redacted(&self, sink: &EventSink, mut event: DomainEvent) -> bool {
        match &mut event {
            DomainEvent::AuthorizedClientUpdated { device_alias, .. } => {
                *device_alias = self.redact(device_alias);
            }
            DomainEvent::TurnStarted {
                role,
                triple,
                prompt,
                mentions,
                asset_hashes,
                missing_mentions,
                ..
            } => {
                if let cc_protocol::RoleSlot::Custom(custom_role) = role {
                    *custom_role = self.redact(custom_role);
                }
                triple.model_id = self.redact(&triple.model_id);
                *prompt = self.redact(prompt);
                for m in mentions {
                    m.rel_path = self.redact(&m.rel_path);
                }
                for h in asset_hashes {
                    *h = self.redact(h);
                }
                for missing in missing_mentions {
                    *missing = self.redact(missing);
                }
            }
            DomainEvent::ThinkingDelta { text } | DomainEvent::MessageDelta { text } => {
                *text = self.redact(text);
            }
            DomainEvent::TurnSteered {
                text,
                waiting_tool_call_id,
                ..
            } => {
                *text = self.redact(text);
                if let Some(call_id) = waiting_tool_call_id {
                    *call_id = self.redact(call_id);
                }
            }
            DomainEvent::MessageCompleted { full_text, .. } => {
                *full_text = self.redact(full_text);
            }
            DomainEvent::TurnFailed { error, .. } => {
                self.redact_app_error(error);
            }
            DomainEvent::ToolCallStarted { title, summary, .. } => {
                *title = self.redact(title);
                *summary = self.redact(summary);
            }
            DomainEvent::ToolCallOutputDelta { chunk, .. } => {
                *chunk = self.redact(chunk);
            }
            DomainEvent::ApprovalRequested {
                tool_name,
                input_json,
                session_trust_prefix,
                ..
            } => {
                *tool_name = self.redact(tool_name);
                *input_json = self.redact(input_json);
                if let Some(prefix) = session_trust_prefix {
                    *prefix = self.redact(prefix);
                }
            }
            DomainEvent::PlanSubmitted {
                steps_json,
                summary,
                plan,
                ..
            } => {
                *steps_json = self.redact(steps_json);
                if let Some(s) = summary {
                    *s = self.redact(s);
                }
                if let Some(p) = plan {
                    if let Some(ps) = &mut p.summary {
                        *ps = self.redact(ps);
                    }
                    if let Some(fb) = &mut p.feedback {
                        *fb = self.redact(fb);
                    }
                    if let Some(by) = &mut p.decided_by {
                        *by = self.redact(by);
                    }
                    for step in &mut p.steps {
                        step.title = self.redact(&step.title);
                        step.goal = self.redact(&step.goal);
                        if let Some(art) = &mut step.design_artifact_id {
                            *art = self.redact(art);
                        }
                        if let cc_protocol::RoleSlot::Custom(custom_role) = &mut step.role {
                            *custom_role = self.redact(custom_role);
                        }
                    }
                }
            }
            DomainEvent::PlanDecided {
                feedback,
                decided_by,
                ..
            } => {
                if let Some(fb) = feedback {
                    *fb = self.redact(fb);
                }
                if let Some(by) = decided_by {
                    *by = self.redact(by);
                }
            }
            DomainEvent::HandoffPrepared {
                from,
                artifact_path,
                preview_markdown,
                ..
            } => {
                from.model_id = self.redact(&from.model_id);
                *artifact_path = self.redact(artifact_path);
                if let Some(preview) = preview_markdown {
                    *preview = self.redact(preview);
                }
            }
            DomainEvent::SafeSwitchbackUpdated { state } => {
                if let Some(sb) = state {
                    sb.preferred_triple.model_id = self.redact(&sb.preferred_triple.model_id);
                    if let Some(ch) = &mut sb.preferred_channel_id {
                        *ch = self.redact(ch);
                    }
                }
            }
            DomainEvent::SupervisorNoted {
                note, escalation, ..
            } => {
                *note = self.redact(note);
                if let Some(esc) = escalation {
                    if let Some(cc_protocol::RoleSlot::Custom(custom_role)) = &mut esc.raised_by {
                        *custom_role = self.redact(custom_role);
                    }
                    esc.summary = self.redact(&esc.summary);
                    if let Some(action) = &mut esc.suggested_action {
                        *action = self.redact(action);
                    }
                }
            }
            DomainEvent::OfflineCommandSkipped { restored_draft, .. } => {
                if let Some(draft) = restored_draft {
                    *draft = self.redact(draft);
                }
            }
            DomainEvent::ProjectRegistered { project }
            | DomainEvent::ProjectUpdated { project } => {
                project.project_id = self.redact(&project.project_id);
                project.name = self.redact(&project.name);
                project.repo_path = self.redact(&project.repo_path);
                if let Some(gh) = &mut project.github_repo {
                    *gh = self.redact(gh);
                }
                project.default_branch = self.redact(&project.default_branch);
                for cmd in &mut project.safe_commands {
                    *cmd = self.redact(cmd);
                }
                if let Some(deploy) = &mut project.deploy_command {
                    *deploy = self.redact(deploy);
                }
                for triple in &mut project.fallback_chain {
                    triple.model_id = self.redact(&triple.model_id);
                }
            }
            DomainEvent::TaskCreated { task } => {
                task.host_id = self.redact(&task.host_id);
                task.task_id = self.redact(&task.task_id);
                task.project_id = self.redact(&task.project_id);
                task.title = self.redact(&task.title);
                task.default_triple.model_id = self.redact(&task.default_triple.model_id);
                if let Some(ch) = &mut task.channel_id {
                    *ch = self.redact(ch);
                }
                if let Some(branch) = &mut task.branch_name {
                    *branch = self.redact(branch);
                }
                if let Some(base) = &mut task.base_branch {
                    *base = self.redact(base);
                }
                if let Some(wt) = &mut task.worktree_path {
                    *wt = self.redact(wt);
                }
                for rule in &mut task.session_trust_rules {
                    rule.rule_id = self.redact(&rule.rule_id);
                    rule.kind = self.redact(&rule.kind);
                    rule.pattern = self.redact(&rule.pattern);
                }
                if let Some(sb) = &mut task.safe_switchback {
                    sb.preferred_triple.model_id = self.redact(&sb.preferred_triple.model_id);
                    if let Some(ch) = &mut sb.preferred_channel_id {
                        *ch = self.redact(ch);
                    }
                }
                if let Some(ext) = &mut task.external_takeover {
                    ext.external_id = self.redact(&ext.external_id);
                    ext.resume_command = self.redact(&ext.resume_command);
                }
                if let Some(gs) = &mut task.goal_state {
                    self.redact_goal_state(gs);
                }
                if let Some(p) = &mut task.active_plan {
                    if let Some(ps) = &mut p.summary {
                        *ps = self.redact(ps);
                    }
                    if let Some(fb) = &mut p.feedback {
                        *fb = self.redact(fb);
                    }
                    if let Some(by) = &mut p.decided_by {
                        *by = self.redact(by);
                    }
                    for step in &mut p.steps {
                        step.title = self.redact(&step.title);
                        step.goal = self.redact(&step.goal);
                        if let Some(art) = &mut step.design_artifact_id {
                            *art = self.redact(art);
                        }
                        if let cc_protocol::RoleSlot::Custom(custom_role) = &mut step.role {
                            *custom_role = self.redact(custom_role);
                        }
                    }
                }
                if let Some(topo) = &mut task.team_topology {
                    topo.template_id = self.redact(&topo.template_id);
                    topo.template_name = self.redact(&topo.template_name);
                    for r in &mut topo.roles {
                        if let cc_protocol::RoleSlot::Custom(custom_role) = &mut r.role {
                            *custom_role = self.redact(custom_role);
                        }
                        r.resolved_triple.model_id = self.redact(&r.resolved_triple.model_id);
                    }
                    for sub in &mut topo.subtasks {
                        if let cc_protocol::RoleSlot::Custom(custom_role) = &mut sub.role {
                            *custom_role = self.redact(custom_role);
                        }
                        sub.resolved_triple.model_id = self.redact(&sub.resolved_triple.model_id);
                        if let Some(s) = &mut sub.summary {
                            *s = self.redact(s);
                        }
                    }
                    for prop in &mut topo.agents_md_proposals {
                        if let cc_protocol::RoleSlot::Custom(custom_role) = &mut prop.proposed_by {
                            *custom_role = self.redact(custom_role);
                        }
                        prop.rationale = self.redact(&prop.rationale);
                        prop.unified_diff = self.redact(&prop.unified_diff);
                        prop.proposed_content = self.redact(&prop.proposed_content);
                        if let Some(by) = &mut prop.decided_by {
                            *by = self.redact(by);
                        }
                    }
                    if let Some(sup) = &mut topo.supervisor {
                        if let Some(esc) = &mut sup.active_escalation {
                            if let Some(cc_protocol::RoleSlot::Custom(custom_role)) =
                                &mut esc.raised_by
                            {
                                *custom_role = self.redact(custom_role);
                            }
                            esc.summary = self.redact(&esc.summary);
                            if let Some(action) = &mut esc.suggested_action {
                                *action = self.redact(action);
                            }
                        }
                        for note in &mut sup.recent_notes {
                            note.summary = self.redact(&note.summary);
                        }
                    }
                }
            }
            DomainEvent::TaskStatusChanged { reason, .. } => {
                if let Some(r) = reason {
                    *r = self.redact(r);
                }
            }
            DomainEvent::ProjectCloneProgress {
                repo_url,
                phase,
                error,
                ..
            } => {
                *repo_url = self.redact(repo_url);
                *phase = self.redact(phase);
                if let Some(err) = error {
                    self.redact_app_error(err);
                }
            }
            DomainEvent::HostDoctorUpdated {
                tools_json,
                discovered_models,
                channels,
                ..
            } => {
                *tools_json = self.redact(tools_json);
                for model in discovered_models {
                    model.canonical_id = self.redact(&model.canonical_id);
                    model.display_name = self.redact(&model.display_name);
                    for alias in &mut model.aliases {
                        *alias = self.redact(alias);
                    }
                }
                for ch in channels {
                    ch.channel_id = self.redact(&ch.channel_id);
                    ch.display_name = self.redact(&ch.display_name);
                }
            }
            DomainEvent::HostSettingsUpdated { settings } => {
                settings.host_id = self.redact(&settings.host_id);
                settings.managed_clone_root = self.redact(&settings.managed_clone_root);
                settings.default_triple.model_id = self.redact(&settings.default_triple.model_id);
                if let Some(url) = &mut settings.relay_url {
                    *url = self.redact(url);
                }
                if let Some(start) = &mut settings.dnd_start_hhmm {
                    *start = self.redact(start);
                }
                if let Some(end) = &mut settings.dnd_end_hhmm {
                    *end = self.redact(end);
                }
                if let Some(tz) = &mut settings.dnd_timezone {
                    *tz = self.redact(tz);
                }
                for group in &mut settings.equivalence_groups {
                    group.id = self.redact(&group.id);
                    group.display_name = self.redact(&group.display_name);
                    for member in &mut group.members {
                        member.model_id = self.redact(&member.model_id);
                    }
                }
            }
            DomainEvent::TaskDisposed {
                pr_url,
                compare_url,
                conflict_files,
                deploy_output,
                error,
                ..
            } => {
                if let Some(url) = pr_url {
                    *url = self.redact(url);
                }
                if let Some(url) = compare_url {
                    *url = self.redact(url);
                }
                for file in conflict_files {
                    *file = self.redact(file);
                }
                if let Some(out) = deploy_output {
                    *out = self.redact(out);
                }
                if let Some(err) = error {
                    self.redact_app_error(err);
                }
            }
            DomainEvent::FileEdited { rel_path, .. } => {
                *rel_path = self.redact(rel_path);
            }
            DomainEvent::ApprovalResolved {
                approval_id,
                decided_by,
                updated_input_json,
                ..
            } => {
                *approval_id = self.redact(approval_id);
                *decided_by = self.redact(decided_by);
                if let Some(updated) = updated_input_json {
                    *updated = self.redact(updated);
                }
            }
            DomainEvent::ApprovalHibernated { approval_id } => {
                *approval_id = self.redact(approval_id);
            }
            DomainEvent::SessionTrustUpdated { rules } => {
                for rule in rules {
                    rule.rule_id = self.redact(&rule.rule_id);
                    rule.kind = self.redact(&rule.kind);
                    rule.pattern = self.redact(&rule.pattern);
                }
            }
            DomainEvent::WorkspaceDiffUpdated { changed_files } => {
                for file in changed_files {
                    file.rel_path = self.redact(&file.rel_path);
                    file.status = self.redact(&file.status);
                    file.blake3_hex = self.redact(&file.blake3_hex);
                }
            }
            DomainEvent::DiffCommentsUpdated { comments } => {
                for comment in comments {
                    comment.comment_id = self.redact(&comment.comment_id);
                    comment.task_id = self.redact(&comment.task_id);
                    comment.rel_path = self.redact(&comment.rel_path);
                    comment.body = self.redact(&comment.body);
                    comment.status = self.redact(&comment.status);
                }
            }
            DomainEvent::TurnRolledBack {
                restored_prompt,
                restored_mentions,
                restored_asset_hashes,
                ..
            } => {
                if let Some(p) = restored_prompt {
                    *p = self.redact(p);
                }
                for m in restored_mentions {
                    m.rel_path = self.redact(&m.rel_path);
                }
                for h in restored_asset_hashes {
                    *h = self.redact(h);
                }
            }
            DomainEvent::ExecutorSwitched { to, channel_id, .. } => {
                to.model_id = self.redact(&to.model_id);
                if let Some(ch) = channel_id {
                    *ch = self.redact(ch);
                }
            }
            DomainEvent::TurnCompleted { .. }
            | DomainEvent::ThinkingCompleted { .. }
            | DomainEvent::ToolCallCompleted { .. } => {}
            DomainEvent::AssetProduced {
                role,
                rel_path,
                prompt,
                ..
            } => {
                if let cc_protocol::RoleSlot::Custom(custom_role) = role {
                    *custom_role = self.redact(custom_role);
                }
                if let Some(rp) = rel_path {
                    *rp = self.redact(rp);
                }
                if let Some(p) = prompt {
                    *p = self.redact(p);
                }
            }
            DomainEvent::CronJobsUpdated { jobs } => {
                for job in jobs {
                    job.cron_id = self.redact(&job.cron_id);
                    job.project_id = self.redact(&job.project_id);
                    if let Some(expr) = &mut job.schedule_expr {
                        *expr = self.redact(expr);
                    }
                    job.payload.title = self.redact(&job.payload.title);
                    job.payload.prompt = self.redact(&job.payload.prompt);
                    if let Some(triple) = &mut job.payload.triple {
                        triple.model_id = self.redact(&triple.model_id);
                    }
                    if let Some(tpl) = &mut job.payload.team_template_id {
                        *tpl = self.redact(tpl);
                    }
                    for run in &mut job.payload.recent_runs {
                        run.run_id = self.redact(&run.run_id);
                        run.cron_id = self.redact(&run.cron_id);
                        run.task_id = self.redact(&run.task_id);
                    }
                }
            }
            DomainEvent::CronJobFired { cron_id, run } => {
                *cron_id = self.redact(cron_id);
                run.run_id = self.redact(&run.run_id);
                run.cron_id = self.redact(&run.cron_id);
                run.task_id = self.redact(&run.task_id);
            }
            DomainEvent::TaskMuteUpdated { .. }
            | DomainEvent::TaskArchived { .. }
            | DomainEvent::WorktreeGcExecuted { .. }
            | DomainEvent::V1ProjectsImported { .. }
            | DomainEvent::LearningItemDeleted { .. } => {}
            DomainEvent::LearningEpisodeCaptured { episode } => {
                episode.sanitized_text = self.redact(&episode.sanitized_text);
            }
            DomainEvent::LearningItemUpserted { item, .. }
            | DomainEvent::LearningRevisionRolledBack { item, .. } => {
                item.title = self.redact(&item.title);
                item.content = self.redact(&item.content);
                for glob in &mut item.trigger_globs {
                    *glob = self.redact(glob);
                }
            }
            DomainEvent::SelfEvolutionConfigUpdated { config } => {
                if let Some(p) = &mut config.primary_distiller {
                    p.model_id = self.redact(&p.model_id);
                }
                for fb in &mut config.fallback_distillers {
                    fb.model_id = self.redact(&fb.model_id);
                }
                config.cron_expr = self.redact(&config.cron_expr);
            }
            DomainEvent::MemoryDistillationStarted {
                selected_triple, ..
            } => {
                selected_triple.model_id = self.redact(&selected_triple.model_id);
            }
            DomainEvent::MemoryDistillationCompleted { summary } => {
                if let Some(t) = &mut summary.selected_triple {
                    t.model_id = self.redact(&t.model_id);
                }
                summary.stage_label = self.redact(&summary.stage_label);
            }
            DomainEvent::OptimizationFeatureTreeUpdated { project_id, .. } => {
                *project_id = self.redact(project_id);
            }
            DomainEvent::OptimizationConfigUpdated { config } => {
                config.project_id = self.redact(&config.project_id);
                config.cron_expr = self.redact(&config.cron_expr);
                for ro in &mut config.role_overrides {
                    ro.triple.model_id = self.redact(&ro.triple.model_id);
                }
                for fb in &mut config.fallback_triples {
                    fb.model_id = self.redact(&fb.model_id);
                }
            }
            DomainEvent::OptimizationFindingUpserted { finding, .. } => {
                finding.finding_id = self.redact(&finding.finding_id);
                finding.project_id = self.redact(&finding.project_id);
                finding.node_key = self.redact(&finding.node_key);
                finding.file_path = self.redact(&finding.file_path);
                finding.fingerprint = self.redact(&finding.fingerprint);
                finding.title = self.redact(&finding.title);
                finding.evidence = self.redact(&finding.evidence);
                if let Some(run_id) = &mut finding.claimed_by_run_id {
                    *run_id = self.redact(run_id);
                }
            }
            DomainEvent::OptimizationRunUpdated { run } => {
                run.run_id = self.redact(&run.run_id);
                run.project_id = self.redact(&run.project_id);
                run.node_key = self.redact(&run.node_key);
                if let Some(v) = &mut run.parent_l2_key {
                    *v = self.redact(v);
                }
                if let Some(v) = &mut run.parent_l1_key {
                    *v = self.redact(v);
                }
                if let Some(v) = &mut run.base_commit_sha {
                    *v = self.redact(v);
                }
                if let Some(v) = &mut run.worktree_branch {
                    *v = self.redact(v);
                }
                for id in &mut run.claimed_finding_ids {
                    *id = self.redact(id);
                }
                for p in &mut run.touched_paths {
                    *p = self.redact(p);
                }
                for rc in &mut run.role_receipts {
                    rc.triple.model_id = self.redact(&rc.triple.model_id);
                    if let Some(v) = &mut rc.blake3_before {
                        *v = self.redact(v);
                    }
                    if let Some(v) = &mut rc.blake3_after {
                        *v = self.redact(v);
                    }
                    rc.summary = self.redact(&rc.summary);
                }
                if let Some(ge) = &mut run.gate_evaluation {
                    for chk in &mut ge.checks {
                        chk.gate_name = self.redact(&chk.gate_name);
                        chk.detail = self.redact(&chk.detail);
                    }
                    if let Some(v) = &mut ge.root_cause_excerpt {
                        *v = self.redact(v);
                    }
                }
                if let Some(v) = &mut run.merge_commit_sha {
                    *v = self.redact(v);
                }
                if let Some(v) = &mut run.pending_approval_id {
                    *v = self.redact(v);
                }
                if let Some(v) = &mut run.root_cause_excerpt {
                    *v = self.redact(v);
                }
            }
            DomainEvent::CutoverSignOffUpdated {
                checklist_digest_blake3,
                note,
                ..
            } => {
                *checklist_digest_blake3 = self.redact(checklist_digest_blake3);
                if let Some(n) = note {
                    *n = self.redact(n);
                }
            }
            DomainEvent::SecurityPostureUpdated { report } => {
                report.host_id = self.redact(&report.host_id);
                report.data_dir_path = self.redact(&report.data_dir_path);
                for item in &mut report.checks {
                    item.id = self.redact(&item.id);
                    item.title = self.redact(&item.title);
                    item.detail = self.redact(&item.detail);
                    if let Some(cmd) = &mut item.remediation_cmd {
                        *cmd = self.redact(cmd);
                    }
                }
            }
            DomainEvent::GoalIterated {
                verify_output_excerpt,
                goal_state,
                ..
            } => {
                if let Some(excerpt) = verify_output_excerpt {
                    *excerpt = self.redact(excerpt);
                }
                if let Some(gs) = goal_state {
                    self.redact_goal_state(gs);
                }
            }
            DomainEvent::ExternalSessionSynced {
                external_id,
                resume_command,
                appended_entries,
                ..
            } => {
                *external_id = self.redact(external_id);
                if let Some(cmd) = resume_command {
                    *cmd = self.redact(cmd);
                }
                for entry in appended_entries {
                    entry.role = self.redact(&entry.role);
                    entry.text = self.redact(&entry.text);
                }
            }
            DomainEvent::QuotaUpdated { channel_id, .. } => {
                *channel_id = self.redact(channel_id);
            }
            DomainEvent::TeamTemplatesUpdated { templates } => {
                for tpl in templates {
                    tpl.template_id = self.redact(&tpl.template_id);
                    tpl.name = self.redact(&tpl.name);
                    for b in &mut tpl.bindings {
                        if let cc_protocol::RoleSlot::Custom(custom_role) = &mut b.role {
                            *custom_role = self.redact(custom_role);
                        }
                        b.primary_triple.model_id = self.redact(&b.primary_triple.model_id);
                        if let Some(ch) = &mut b.channel_id {
                            *ch = self.redact(ch);
                        }
                        for fb in &mut b.fallback_triples {
                            fb.model_id = self.redact(&fb.model_id);
                        }
                    }
                }
            }
            DomainEvent::TeamTopologyUpdated { topology } => {
                topology.template_id = self.redact(&topology.template_id);
                topology.template_name = self.redact(&topology.template_name);
                for r in &mut topology.roles {
                    if let cc_protocol::RoleSlot::Custom(custom_role) = &mut r.role {
                        *custom_role = self.redact(custom_role);
                    }
                    r.resolved_triple.model_id = self.redact(&r.resolved_triple.model_id);
                }
                for sub in &mut topology.subtasks {
                    if let cc_protocol::RoleSlot::Custom(custom_role) = &mut sub.role {
                        *custom_role = self.redact(custom_role);
                    }
                    sub.resolved_triple.model_id = self.redact(&sub.resolved_triple.model_id);
                    if let Some(s) = &mut sub.summary {
                        *s = self.redact(s);
                    }
                }
                for prop in &mut topology.agents_md_proposals {
                    if let cc_protocol::RoleSlot::Custom(custom_role) = &mut prop.proposed_by {
                        *custom_role = self.redact(custom_role);
                    }
                    prop.rationale = self.redact(&prop.rationale);
                    prop.unified_diff = self.redact(&prop.unified_diff);
                    prop.proposed_content = self.redact(&prop.proposed_content);
                    if let Some(by) = &mut prop.decided_by {
                        *by = self.redact(by);
                    }
                }
                if let Some(sup) = &mut topology.supervisor {
                    if let Some(esc) = &mut sup.active_escalation {
                        if let Some(cc_protocol::RoleSlot::Custom(custom_role)) = &mut esc.raised_by
                        {
                            *custom_role = self.redact(custom_role);
                        }
                        esc.summary = self.redact(&esc.summary);
                        if let Some(action) = &mut esc.suggested_action {
                            *action = self.redact(action);
                        }
                    }
                    for note in &mut sup.recent_notes {
                        note.summary = self.redact(&note.summary);
                    }
                }
            }
            DomainEvent::AgentsMdSyncProposed { proposal } => {
                if let cc_protocol::RoleSlot::Custom(custom_role) = &mut proposal.proposed_by {
                    *custom_role = self.redact(custom_role);
                }
                proposal.rationale = self.redact(&proposal.rationale);
                proposal.unified_diff = self.redact(&proposal.unified_diff);
                proposal.proposed_content = self.redact(&proposal.proposed_content);
                if let Some(by) = &mut proposal.decided_by {
                    *by = self.redact(by);
                }
            }
            DomainEvent::AgentsMdSyncDecided { decided_by, .. } => {
                if let Some(by) = decided_by {
                    *by = self.redact(by);
                }
            }
        }
        sink.send(event).await.is_ok()
    }

    async fn drain_steer_signals(
        &self,
        spec: &TurnSpec,
        sink: &EventSink,
        steer_rx: &mut SteerReceiver,
        steered_notes: &mut Vec<String>,
    ) {
        let mode = Self::steer_mode_for(spec.triple.harness);
        while let Ok(sig) = steer_rx.try_recv() {
            let clean = self.redact(&sig.text);
            steered_notes.push(clean.clone());
            let _ = self
                .emit_redacted(
                    sink,
                    DomainEvent::TurnSteered {
                        turn_seq: spec.turn_seq,
                        mode,
                        text: clean,
                        waiting_tool_call_id: None,
                    },
                )
                .await;
        }
    }

    async fn sleep_or_control(
        &self,
        delay: Duration,
        spec: &TurnSpec,
        sink: &EventSink,
        steer_rx: &mut SteerReceiver,
        cancel: &AdapterCancelToken,
        steered_notes: &mut Vec<String>,
    ) -> bool {
        if cancel.is_cancelled() {
            return true;
        }
        self.drain_steer_signals(spec, sink, steer_rx, steered_notes)
            .await;
        if delay.is_zero() {
            tokio::task::yield_now().await;
            self.drain_steer_signals(spec, sink, steer_rx, steered_notes)
                .await;
            return cancel.is_cancelled();
        }
        let sleep = tokio::time::sleep(delay);
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return true,
                maybe_steer = steer_rx.recv() => {
                    if let Some(sig) = maybe_steer {
                        let clean = self.redact(&sig.text);
                        steered_notes.push(clean.clone());
                        let _ = self.emit_redacted(sink, DomainEvent::TurnSteered {
                            turn_seq: spec.turn_seq,
                            mode: Self::steer_mode_for(spec.triple.harness),
                            text: clean,
                            waiting_tool_call_id: None,
                        }).await;
                    }
                }
                _ = &mut sleep => return cancel.is_cancelled(),
            }
        }
    }

    /// Deterministically builds `total_events` monotonic domain events (paired `TurnStarted` +
    /// `MessageCompleted` records) for `scenario-06-long-stream-backfill` (`10,000` history gate).
    pub fn build_backfill_events(
        total_events: usize,
        triple: &cc_protocol::ExecutorTriple,
    ) -> Vec<DomainEvent> {
        let mut out = Vec::with_capacity(total_events);
        let pair_count = total_events / 2;
        for idx in 0..pair_count {
            let turn_seq = (idx as u32) + 1;
            out.push(DomainEvent::TurnStarted {
                turn_seq,
                role: cc_protocol::RoleSlot::Implementer,
                triple: triple.clone(),
                prompt: format!("历史回放指令 #{turn_seq}：核对单调 event_seq 与虚拟列表窗口"),
                mentions: Vec::new(),
                asset_hashes: Vec::new(),
                missing_mentions: Vec::new(),
            });
            out.push(DomainEvent::MessageCompleted {
                full_text: format!(
                    "已完成第 #{turn_seq} 轮校验：单写 WAL 与向上翻页 `fetchEventsBefore` 均无跳屏。"
                ),
                tps: 71.5,
            });
        }
        if total_events % 2 == 1 {
            let turn_seq = (pair_count as u32) + 1;
            out.push(DomainEvent::TurnCompleted {
                turn_seq,
                token_in: 120,
                token_out: 64,
                context_usage_pct: 18.0,
                duration_ms: 420,
            });
        }
        out
    }
}

impl HarnessAdapter for ScriptedMockHarness {
    fn kind(&self) -> HarnessKind {
        self.harness
    }

    async fn probe_capabilities(&self) -> Result<HarnessCapabilities, AdapterError> {
        Ok(HarnessCapabilities {
            harness: self.harness,
            cli_version: "mock-harness 2.0.0".to_owned(),
            models: vec!["gpt-5.4".to_owned(), "opus-5.5".to_owned()],
            steer_mode: Self::steer_mode_for(self.harness),
            supports_updated_input: true,
        })
    }

    async fn run_turn(
        &self,
        spec: TurnSpec,
        sink: EventSink,
        mut steer_rx: SteerReceiver,
        cancel: AdapterCancelToken,
    ) -> Result<TurnOutcome, AdapterError> {
        let scenario = self.current_scenario();
        self.record_turn_delivery(&spec);
        let mut steered_notes: Vec<String> = Vec::new();

        if scenario == MockScenarioId::TurnExecutionFailure
            || spec.prompt.contains("[MOCK_FAIL]")
        {
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::ThinkingDelta {
                        text: "检查宿主连接状态与加密帧序列…\n检测到模拟网络波动，尝试恢复流式通道…\n"
                            .to_owned(),
                    },
                )
                .await;
            let safe_host = self.redact(&spec.host_id);
            return Ok(TurnOutcome::Failed {
                category: TurnErrorCategory::TransientNetwork,
                error: AppError {
                    code: ErrorCode::TurnExecutionFailed,
                    host_id: Some(safe_host.clone()),
                    harness: Some(spec.triple.harness),
                    summary: self.redact(&format!("模拟网络波动（{safe_host} · Mock）")),
                    recovery: RecoveryAction {
                        kind: "retry_turn".to_owned(),
                        label: "重试本轮".to_owned(),
                    },
                    drift_conflict: None,
                    conflict_files: None,
                },
                retryable: true,
                external_thread_id: spec.external_thread_id.clone(),
            });
        }

        if (scenario == MockScenarioId::NativeSteerAndAuthExpired
            && spec.prompt.contains("[AUTH_EXPIRED]"))
            || spec.prompt.contains("[MOCK_AUTH_EXPIRED]")
        {
            let safe_host = self.redact(&spec.host_id);
            return Ok(TurnOutcome::Failed {
                category: TurnErrorCategory::AuthExpired,
                error: AppError {
                    code: ErrorCode::HarnessAuthExpired,
                    host_id: Some(safe_host.clone()),
                    harness: Some(HarnessKind::Claude),
                    summary: format!(
                        "Claude Code 订阅登录已过期，请在本机重新登录（{safe_host} · Claude）"
                    ),
                    recovery: RecoveryAction {
                        kind: "open_host_doctor".to_owned(),
                        label: "打开环境体检".to_owned(),
                    },
                    drift_conflict: None,
                    conflict_files: None,
                },
                retryable: true,
                external_thread_id: spec.external_thread_id.clone(),
            });
        }

        if scenario == MockScenarioId::AgyAcpHappyAndImage {
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::ToolCallStarted {
                        call_id: "mock-s17-ro-1".to_owned(),
                        category: ToolCategory::ReadOnly,
                        title: "Read".to_owned(),
                        summary: "读取 crates/cc-adapters/src/agy_acp.rs".to_owned(),
                    },
                )
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::ToolCallCompleted {
                        call_id: "mock-s17-ro-1".to_owned(),
                        ok: true,
                        duration_ms: 140,
                        exit_code: None,
                        output_truncated: false,
                    },
                )
                .await;
            let mut approved = true;
            if let Some(ref handler) = spec.approval_handler {
                let outcome = tokio::select! {
                    biased;
                    _ = cancel.cancelled() => {
                        return Ok(TurnOutcome::Interrupted { duration_ms: 160 });
                    }
                    outcome = handler.request_approval(PendingToolApprovalRequest {
                        task_id: spec.task_id.clone(),
                        session_id: spec.session_id.clone(),
                        risk: cc_protocol::RiskLevel::Medium,
                        tool_name: "Bash".to_owned(),
                        input_json: r#"{"command":"cargo test -p cc-adapters --test s17_agy_acp_adapter"}"#.to_owned(),
                        supports_updated_input: false,
                        session_trust_prefix: Some("cargo test".to_owned()),
                        external_thread_id: Some("agy-mock-sess-01".to_owned()),
                    }) => outcome,
                };
                match outcome {
                    ApprovalWaitOutcome::Approved { .. } => approved = true,
                    ApprovalWaitOutcome::Rejected { .. } => approved = false,
                    ApprovalWaitOutcome::Hibernated { approval_id } => {
                        return Ok(TurnOutcome::Hibernated {
                            approval_id,
                            external_thread_id: Some("agy-mock-sess-01".to_owned()),
                            duration_ms: 200,
                        });
                    }
                }
            }
            if approved {
                let _ = self
                    .emit_redacted(
                        &sink,
                        DomainEvent::ToolCallStarted {
                            call_id: "mock-s17-sh-1".to_owned(),
                            category: ToolCategory::ShellExec,
                            title: "Bash".to_owned(),
                            summary: "cargo test -p cc-adapters --test s17_agy_acp_adapter"
                                .to_owned(),
                        },
                    )
                    .await;
                let _ = self
                    .emit_redacted(
                        &sink,
                        DomainEvent::ToolCallCompleted {
                            call_id: "mock-s17-sh-1".to_owned(),
                            ok: true,
                            duration_ms: 320,
                            exit_code: Some(0),
                            output_truncated: false,
                        },
                    )
                    .await;
            }
            let image_note = format!("（已接收 {} 张原生截图附件）", spec.image_attachments.len());
            let reply = if approved {
                format!(
                    "已通过 Antigravity ACP 1.26 原生读图与反向权限审批完成验证{image_note}。"
                )
            } else {
                format!("已按用户审批拒绝执行变更命令并保持工作区洁净{image_note}。")
            };
            let _ = self
                .emit_redacted(&sink, DomainEvent::MessageDelta { text: reply.clone() })
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::MessageCompleted {
                        full_text: reply,
                        tps: 82.0,
                    },
                )
                .await;
            return Ok(TurnOutcome::Completed {
                token_in: 420,
                token_out: 180,
                context_usage_pct: 11.4,
                duration_ms: 680,
                external_thread_id: Some("agy-mock-sess-01".to_owned()),
            });
        }

        if scenario == MockScenarioId::SoftPreemptWaitAndForce {
            let mutating_call_id = "mock-s17-mutating-sh-1".to_owned();
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::ToolCallStarted {
                        call_id: mutating_call_id.clone(),
                        category: ToolCategory::ShellExec,
                        title: "Bash".to_owned(),
                        summary: "cargo test --workspace".to_owned(),
                    },
                )
                .await;
            let mut pending_steer: Option<String> = None;
            let deadline = tokio::time::Instant::now() + self.step_delay.max(Duration::from_millis(200));
            loop {
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => {
                        return Ok(TurnOutcome::Interrupted { duration_ms: 150 });
                    }
                    maybe_steer = steer_rx.recv() => {
                        if let Some(sig) = maybe_steer {
                            let clean = self.redact(&sig.text);
                            if sig.force_preempt {
                                let final_text = if clean.trim().is_empty() {
                                    pending_steer.take().unwrap_or_default()
                                } else {
                                    clean
                                };
                                let _ = self
                                    .emit_redacted(
                                        &sink,
                                        DomainEvent::ToolCallCompleted {
                                            call_id: mutating_call_id.clone(),
                                            ok: false,
                                            duration_ms: 120,
                                            exit_code: Some(130),
                                            output_truncated: false,
                                        },
                                    )
                                    .await;
                                let _ = self
                                    .emit_redacted(
                                        &sink,
                                        DomainEvent::TurnSteered {
                                            turn_seq: spec.turn_seq,
                                            mode: SteerMode::SoftPreempt,
                                            text: final_text.clone(),
                                            waiting_tool_call_id: None,
                                        },
                                    )
                                    .await;
                                steered_notes.push(final_text);
                                break;
                            } else {
                                pending_steer = Some(clean.clone());
                                let _ = self
                                    .emit_redacted(
                                        &sink,
                                        DomainEvent::TurnSteered {
                                            turn_seq: spec.turn_seq,
                                            mode: SteerMode::SoftPreempt,
                                            text: clean,
                                            waiting_tool_call_id: Some(mutating_call_id.clone()),
                                        },
                                    )
                                    .await;
                            }
                        } else {
                            break;
                        }
                    }
                    _ = tokio::time::sleep_until(deadline) => {
                        let _ = self
                            .emit_redacted(
                                &sink,
                                DomainEvent::ToolCallCompleted {
                                    call_id: mutating_call_id.clone(),
                                    ok: true,
                                    duration_ms: 220,
                                    exit_code: Some(0),
                                    output_truncated: false,
                                },
                            )
                            .await;
                        if let Some(text) = pending_steer.take() {
                            let _ = self
                                .emit_redacted(
                                    &sink,
                                    DomainEvent::TurnSteered {
                                        turn_seq: spec.turn_seq,
                                        mode: SteerMode::SoftPreempt,
                                        text: text.clone(),
                                        waiting_tool_call_id: None,
                                    },
                                )
                                .await;
                            steered_notes.push(text);
                        }
                        break;
                    }
                }
            }
            let reply = if steered_notes.is_empty() {
                "SoftPreempt 工具正常完成。".to_owned()
            } else {
                format!("已按 SoftPreempt 引导「{}」续跑完成。", steered_notes.join(" / "))
            };
            let _ = self
                .emit_redacted(&sink, DomainEvent::MessageDelta { text: reply.clone() })
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::MessageCompleted {
                        full_text: reply,
                        tps: 80.0,
                    },
                )
                .await;
            return Ok(TurnOutcome::Completed {
                token_in: 360,
                token_out: 140,
                context_usage_pct: 9.8,
                duration_ms: 480,
                external_thread_id: Some("agy-mock-sess-02".to_owned()),
            });
        }

        if scenario == MockScenarioId::AuthExpiredPtyReloginResume {
            let safe_host = self.redact(&spec.host_id);
            if spec.external_thread_id.is_none() {
                return Ok(TurnOutcome::Failed {
                    category: TurnErrorCategory::AuthExpired,
                    error: AppError::from_code(
                        ErrorCode::HarnessAuthExpired,
                        Some(safe_host),
                        Some(HarnessKind::Agy),
                    ),
                    retryable: true,
                    external_thread_id: Some("agy-mock-sess-auth".to_owned()),
                });
            }
            let resumed_id = spec
                .external_thread_id
                .clone()
                .unwrap_or_else(|| "agy-mock-sess-auth".to_owned());
            let reply = format!(
                "已通过 session/load ({resumed_id}) 原位恢复挂起会话：{}",
                self.redact(&spec.prompt)
            );
            let _ = self
                .emit_redacted(&sink, DomainEvent::MessageDelta { text: reply.clone() })
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::MessageCompleted {
                        full_text: reply,
                        tps: 78.0,
                    },
                )
                .await;
            return Ok(TurnOutcome::Completed {
                token_in: 310,
                token_out: 120,
                context_usage_pct: 8.5,
                duration_ms: 350,
                external_thread_id: Some(resumed_id),
            });
        }

        if scenario == MockScenarioId::ReadonlyCollapseAndUserToggle {
            let batch_a = [
                ("call-ro-1", "Read", "读取 crates/cc-adapters/src/lib.rs", 180u64),
                ("call-ro-2", "Grep", "搜索 CommandSafetyGuard (crates/cc-adapters)", 210),
                ("call-ro-3", "Glob", "匹配 crates/cc-adapters/src/**/*.rs", 140),
                ("call-ro-4", "Read", "读取 crates/cc-adapters/src/process_guard.rs", 260),
                ("call-ro-5", "LS", "列出 crates/cc-engine/src", 110),
            ];
            for (call_id, title, summary, dur) in batch_a {
                let _ = self
                    .emit_redacted(
                        &sink,
                        DomainEvent::ToolCallStarted {
                            call_id: call_id.to_owned(),
                            category: ToolCategory::ReadOnly,
                            title: title.to_owned(),
                            summary: summary.to_owned(),
                        },
                    )
                    .await;
                let _ = self
                    .emit_redacted(
                        &sink,
                        DomainEvent::ToolCallCompleted {
                            call_id: call_id.to_owned(),
                            ok: true,
                            duration_ms: dur,
                            exit_code: None,
                            output_truncated: false,
                        },
                    )
                    .await;
            }
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::ToolCallStarted {
                        call_id: "call-edit-1".to_owned(),
                        category: ToolCategory::FileEdit,
                        title: "Edit".to_owned(),
                        summary: "crates/cc-adapters/src/claude.rs".to_owned(),
                    },
                )
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::FileEdited {
                        rel_path: "crates/cc-adapters/src/claude.rs".to_owned(),
                        additions: 48,
                        deletions: 6,
                    },
                )
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::ToolCallCompleted {
                        call_id: "call-edit-1".to_owned(),
                        ok: true,
                        duration_ms: 320,
                        exit_code: None,
                        output_truncated: false,
                    },
                )
                .await;
            for (call_id, title, summary, dur) in [
                ("call-ro-6", "Read", "读取 crates/cc-engine/src/stream_pump.rs", 190u64),
                ("call-ro-7", "Grep", "搜索 external_thread_id (crates/cc-db)", 150),
            ] {
                let _ = self
                    .emit_redacted(
                        &sink,
                        DomainEvent::ToolCallStarted {
                            call_id: call_id.to_owned(),
                            category: ToolCategory::ReadOnly,
                            title: title.to_owned(),
                            summary: summary.to_owned(),
                        },
                    )
                    .await;
                let _ = self
                    .emit_redacted(
                        &sink,
                        DomainEvent::ToolCallCompleted {
                            call_id: call_id.to_owned(),
                            ok: true,
                            duration_ms: dur,
                            exit_code: None,
                            output_truncated: false,
                        },
                    )
                    .await;
            }
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::ToolCallStarted {
                        call_id: "call-sh-1".to_owned(),
                        category: ToolCategory::ShellExec,
                        title: "Bash".to_owned(),
                        summary: "cargo test -p cc-adapters".to_owned(),
                    },
                )
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::ToolCallOutputDelta {
                        call_id: "call-sh-1".to_owned(),
                        chunk: "running 16 tests\ntest result: ok. 16 passed; 0 failed\n".to_owned(),
                    },
                )
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::ToolCallCompleted {
                        call_id: "call-sh-1".to_owned(),
                        ok: true,
                        duration_ms: 2_400,
                        exit_code: Some(0),
                        output_truncated: false,
                    },
                )
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::MessageCompleted {
                        full_text: "已完成连续只读归并、文件修改锚点与命令执行校验。".to_owned(),
                        tps: 68.4,
                    },
                )
                .await;
            return Ok(TurnOutcome::Completed {
                token_in: 620,
                token_out: 240,
                context_usage_pct: 16.0,
                duration_ms: 3_960,
                external_thread_id: Some("claude-mock-thread-s11".to_owned()),
            });
        }

        if scenario == MockScenarioId::ShellFailAndTruncatedOutput {
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::ToolCallStarted {
                        call_id: "call-sh-trunc".to_owned(),
                        category: ToolCategory::ShellExec,
                        title: "Bash".to_owned(),
                        summary: "cargo test --workspace -- --nocapture".to_owned(),
                    },
                )
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::ToolCallOutputDelta {
                        call_id: "call-sh-trunc".to_owned(),
                        chunk: "test output stream…\n[内容超过 4 MiB 已截断]".to_owned(),
                    },
                )
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::ToolCallCompleted {
                        call_id: "call-sh-trunc".to_owned(),
                        ok: true,
                        duration_ms: 1_850,
                        exit_code: Some(0),
                        output_truncated: true,
                    },
                )
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::ToolCallStarted {
                        call_id: "call-sh-fail".to_owned(),
                        category: ToolCategory::ShellExec,
                        title: "Bash".to_owned(),
                        summary: "cargo nextest run -p cc-adapters".to_owned(),
                    },
                )
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::ToolCallOutputDelta {
                        call_id: "call-sh-fail".to_owned(),
                        chunk: "error[E0308]: mismatched types\n  --> crates/cc-adapters/src/claude.rs:42:5\n".to_owned(),
                    },
                )
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::ToolCallCompleted {
                        call_id: "call-sh-fail".to_owned(),
                        ok: false,
                        duration_ms: 1_120,
                        exit_code: Some(101),
                        output_truncated: false,
                    },
                )
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::MessageCompleted {
                        full_text: "检测到 `cargo nextest` 返回 `exit 101`，失败日志保持强制展开。".to_owned(),
                        tps: 64.2,
                    },
                )
                .await;
            return Ok(TurnOutcome::Completed {
                token_in: 540,
                token_out: 190,
                context_usage_pct: 15.2,
                duration_ms: 3_120,
                external_thread_id: Some("claude-mock-thread-s11-fail".to_owned()),
            });
        }

        if matches!(
            scenario,
            MockScenarioId::AtMentionsAndSlashScope
                | MockScenarioId::ImageChunkUploadAndPreview
                | MockScenarioId::ImeHarmonyAndOffline
        ) {
            let mention_count = spec.mentions.len();
            let image_count = spec.asset_hashes.len();
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::MessageCompleted {
                        full_text: format!(
                            "已收到精准上下文投喂：{mention_count} 个 `@` 引用、{image_count} 张图片附件（双轨落盘 `.agents/task/assets/` 已就绪）。"
                        ),
                        tps: 68.0,
                    },
                )
                .await;
            return Ok(TurnOutcome::Completed {
                token_in: 320,
                token_out: 96,
                context_usage_pct: 11.4,
                duration_ms: 620,
                external_thread_id: Some("claude-mock-thread-s12".to_owned()),
            });
        }

        if matches!(
            scenario,
            MockScenarioId::ApprovalRewriteAndTrust
                | MockScenarioId::DualDeviceRaceAndStickyBanner
                | MockScenarioId::HibernatedAndOfflineApproval
        ) {
            let cmd = match scenario {
                MockScenarioId::ApprovalRewriteAndTrust => "cargo nextest run -p cc-db --force",
                MockScenarioId::DualDeviceRaceAndStickyBanner => "cargo nextest run -p cc-engine",
                MockScenarioId::HibernatedAndOfflineApproval => "pnpm test --filter client",
                _ => "cargo test",
            };
            let input_json = serde_json::json!({
                "command": cmd,
                "cwd": spec.worktree_path.to_string_lossy(),
            })
            .to_string();

            if spec.permission_level == PermissionLevel::Supervised
                && let Some(handler) = spec.approval_handler.as_ref()
            {
                let ast = SafeCommandAstEvaluator::evaluate_shell_command(
                    cmd,
                    &spec.worktree_path,
                    &spec.worktree_path,
                    &spec.project_safe_commands,
                    &spec.session_trust_rules,
                );
                if !ast.auto_allow {
                    let req = PendingToolApprovalRequest {
                        task_id: spec.task_id.clone(),
                        session_id: spec.session_id.clone(),
                        risk: ast.risk,
                        tool_name: "Bash".to_owned(),
                        input_json: input_json.clone(),
                        supports_updated_input: true,
                        session_trust_prefix: ast.session_trust_prefix,
                        external_thread_id: Some("claude-mock-thread-s13".to_owned()),
                    };
                    let outcome = tokio::select! {
                        biased;
                        _ = cancel.cancelled() => {
                            return Ok(TurnOutcome::Interrupted { duration_ms: 120 });
                        }
                        res = handler.request_approval(req) => res,
                    };
                    match outcome {
                        ApprovalWaitOutcome::Hibernated { approval_id } => {
                            return Ok(TurnOutcome::Hibernated {
                                approval_id,
                                external_thread_id: Some("claude-mock-thread-s13".to_owned()),
                                duration_ms: 150,
                            });
                        }
                        ApprovalWaitOutcome::Rejected { reason } => {
                            let _ = self
                                .emit_redacted(
                                    &sink,
                                    DomainEvent::MessageCompleted {
                                        full_text: format!("用户已拒绝执行该命令：{reason}"),
                                        tps: 55.0,
                                    },
                                )
                                .await;
                            return Ok(TurnOutcome::Completed {
                                token_in: 210,
                                token_out: 48,
                                context_usage_pct: 9.2,
                                duration_ms: 240,
                                external_thread_id: Some("claude-mock-thread-s13".to_owned()),
                            });
                        }
                        ApprovalWaitOutcome::Approved {
                            updated_input_json, ..
                        } => {
                            let effective = updated_input_json.unwrap_or(input_json);
                            let _ = self
                                .emit_redacted(
                                    &sink,
                                    DomainEvent::ToolCallStarted {
                                        call_id: "call-s13-approved".to_owned(),
                                        category: ToolCategory::ShellExec,
                                        title: "Bash".to_owned(),
                                        summary: effective.clone(),
                                    },
                                )
                                .await;
                            let _ = self
                                .emit_redacted(
                                    &sink,
                                    DomainEvent::ToolCallCompleted {
                                        call_id: "call-s13-approved".to_owned(),
                                        ok: true,
                                        duration_ms: 180,
                                        exit_code: Some(0),
                                        output_truncated: false,
                                    },
                                )
                                .await;
                            let _ = self
                                .emit_redacted(
                                    &sink,
                                    DomainEvent::MessageCompleted {
                                        full_text: format!("已按批准参数完成执行：{effective}"),
                                        tps: 72.0,
                                    },
                                )
                                .await;
                            return Ok(TurnOutcome::Completed {
                                token_in: 360,
                                token_out: 112,
                                context_usage_pct: 12.6,
                                duration_ms: 420,
                                external_thread_id: Some("claude-mock-thread-s13".to_owned()),
                            });
                        }
                    }
                }
            }

            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::MessageCompleted {
                        full_text: format!("已由白名单或本会话信任自动放行命令：`{cmd}`。"),
                        tps: 74.0,
                    },
                )
                .await;
            return Ok(TurnOutcome::Completed {
                token_in: 290,
                token_out: 80,
                context_usage_pct: 10.5,
                duration_ms: 280,
                external_thread_id: Some("claude-mock-thread-s13".to_owned()),
            });
        }

        if scenario == MockScenarioId::Scenario18CodexHappySteerAndQuota {
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::ThinkingDelta {
                        text: "检查 Codex app-server 模型能力边界并钳制 effort 档位…\n".to_owned(),
                    },
                )
                .await;
            self.drain_steer_signals(&spec, &sink, &mut steer_rx, &mut steered_notes)
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::ThinkingCompleted {
                        summary_lines: 1,
                        duration_ms: 180,
                    },
                )
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::QuotaUpdated {
                        harness: HarnessKind::Codex,
                        channel_id: "default".to_owned(),
                        usage_pct: 85.0,
                        health: QuotaHealth::Warning,
                        resets_at_ms: Some(1_760_003_600_000),
                    },
                )
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::MessageCompleted {
                        full_text: format!(
                            "Codex app-server 已按钳制档位完成执行（附件 {} 张，实时引导 {} 条）。",
                            spec.image_attachments.len(),
                            steered_notes.len()
                        ),
                        tps: 82.0,
                    },
                )
                .await;
            return Ok(TurnOutcome::Completed {
                token_in: 410,
                token_out: 140,
                context_usage_pct: 12.5,
                duration_ms: 420,
                external_thread_id: Some("codex-mock-thread-s18".to_owned()),
            });
        }

        if scenario == MockScenarioId::Scenario18CodexApprovalAndLayer0Block {
            if spec.prompt.contains("shutdown") {
                let mut err = AppError::from_code(
                    ErrorCode::CommandBlockedByHostGuard,
                    Some(spec.host_id.clone()),
                    Some(HarnessKind::Codex),
                );
                self.redact_app_error(&mut err);
                return Ok(TurnOutcome::Failed {
                    category: TurnErrorCategory::GuardBlocked,
                    error: err,
                    retryable: false,
                    external_thread_id: Some("codex-mock-thread-s18-guard".to_owned()),
                });
            }
            if spec.permission_level == PermissionLevel::Supervised
                && let Some(handler) = spec.approval_handler.as_ref()
            {
                let outcome = handler
                    .request_approval(PendingToolApprovalRequest {
                        task_id: spec.task_id.clone(),
                        session_id: spec.session_id.clone(),
                        risk: cc_protocol::RiskLevel::Medium,
                        tool_name: "Shell".to_owned(),
                        input_json: "{\"command\":\"cargo check\"}".to_owned(),
                        supports_updated_input: false,
                        session_trust_prefix: Some("cargo check".to_owned()),
                        external_thread_id: Some("codex-mock-thread-s18-apr".to_owned()),
                    })
                    .await;
                if let ApprovalWaitOutcome::Hibernated { approval_id } = outcome {
                    return Ok(TurnOutcome::Hibernated {
                        approval_id,
                        external_thread_id: Some("codex-mock-thread-s18-apr".to_owned()),
                        duration_ms: 210,
                    });
                }
            }
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::MessageCompleted {
                        full_text: "Codex 双向审批已放行并完成执行。".to_owned(),
                        tps: 74.0,
                    },
                )
                .await;
            return Ok(TurnOutcome::Completed {
                token_in: 220,
                token_out: 64,
                context_usage_pct: 8.0,
                duration_ms: 310,
                external_thread_id: Some("codex-mock-thread-s18-apr".to_owned()),
            });
        }

        if scenario == MockScenarioId::Scenario18CodexRateLimitVsTransientNetwork {
            if spec.prompt.contains("transient") || spec.prompt.contains("503") {
                let mut err = AppError::from_code(
                    ErrorCode::TurnExecutionFailed,
                    Some(spec.host_id.clone()),
                    Some(HarnessKind::Codex),
                )
                .with_summary("上游网关返回 503 瞬时异常，未触及订阅配额上限");
                self.redact_app_error(&mut err);
                return Ok(TurnOutcome::Failed {
                    category: TurnErrorCategory::TransientNetwork,
                    error: err,
                    retryable: true,
                    external_thread_id: Some("codex-mock-thread-s18-net".to_owned()),
                });
            }
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::QuotaUpdated {
                        harness: HarnessKind::Codex,
                        channel_id: "default".to_owned(),
                        usage_pct: 100.0,
                        health: QuotaHealth::Exhausted,
                        resets_at_ms: Some(1_760_007_200_000),
                    },
                )
                .await;
            let mut err = AppError::from_code(
                ErrorCode::RateLimitExhausted,
                Some(spec.host_id.clone()),
                Some(HarnessKind::Codex),
            );
            self.redact_app_error(&mut err);
            return Ok(TurnOutcome::Failed {
                category: TurnErrorCategory::RateLimitExhausted,
                error: err,
                retryable: false,
                external_thread_id: Some("codex-mock-thread-s18-rl".to_owned()),
            });
        }

        if scenario == MockScenarioId::Scenario19DroidSlowBootAndFourHarnesses {
            if self
                .sleep_or_control(
                    self.step_delay.max(Duration::from_millis(220)),
                    &spec,
                    &sink,
                    &mut steer_rx,
                    &cancel,
                    &mut steered_notes,
                )
                .await
            {
                return Ok(TurnOutcome::Interrupted { duration_ms: 220 });
            }
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::ThinkingDelta {
                        text: "Factory Droid ACP 会话冷启动完成，校验 15s 预算与四执行器调度…\n"
                            .to_owned(),
                    },
                )
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::ThinkingCompleted {
                        summary_lines: 1,
                        duration_ms: 240,
                    },
                )
                .await;
            let reply = format!(
                "Factory Droid ({} · {}) 已在 15s 冷启动预算内完成流式输出（通道 {}）。",
                spec.triple.model_id,
                format!("{:?}", spec.triple.effort).to_ascii_lowercase(),
                if spec.channel_id.is_empty() {
                    "default"
                } else {
                    spec.channel_id.as_str()
                }
            );
            let _ = self
                .emit_redacted(&sink, DomainEvent::MessageDelta { text: reply.clone() })
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::MessageCompleted {
                        full_text: reply,
                        tps: 84.0,
                    },
                )
                .await;
            return Ok(TurnOutcome::Completed {
                token_in: 390,
                token_out: 145,
                context_usage_pct: 10.4,
                duration_ms: 560,
                external_thread_id: Some("droid-mock-sess-s19-01".to_owned()),
            });
        }

        if scenario == MockScenarioId::Scenario19DualChannelZeroHandoffSwitch {
            let eff_channel = if spec.channel_id.trim().is_empty() {
                "default".to_owned()
            } else {
                spec.channel_id.trim().to_owned()
            };
            let usage_pct = if eff_channel == "sub-b" { 18.0 } else { 76.0 };
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::QuotaUpdated {
                        harness: spec.triple.harness,
                        channel_id: eff_channel.clone(),
                        usage_pct,
                        health: QuotaHealth::Healthy,
                        resets_at_ms: Some(1_760_010_800_000),
                    },
                )
                .await;
            let anchor = spec
                .external_thread_id
                .clone()
                .unwrap_or_else(|| "droid-mock-sess-s19-pool".to_owned());
            let reply = format!(
                "已在同执行器多订阅池通道 `{eff_channel}` 零交接直切执行，复用会话锚点 `{anchor}`。"
            );
            let _ = self
                .emit_redacted(&sink, DomainEvent::MessageDelta { text: reply.clone() })
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::MessageCompleted {
                        full_text: reply,
                        tps: 86.2,
                    },
                )
                .await;
            return Ok(TurnOutcome::Completed {
                token_in: 310,
                token_out: 120,
                context_usage_pct: 9.2,
                duration_ms: 340,
                external_thread_id: Some(anchor),
            });
        }

        if scenario == MockScenarioId::Scenario19DroidBootTimeoutAndCodexAuthRecovery {
            if spec.prompt.contains("[BOOT_TIMEOUT]") {
                let mut err = AppError::from_code(
                    ErrorCode::HarnessBootTimeout,
                    Some(spec.host_id.clone()),
                    Some(HarnessKind::Droid),
                )
                .with_summary("执行器启动超时（已超 15s 冷启动预算），本地工作区未受影响");
                self.redact_app_error(&mut err);
                return Ok(TurnOutcome::Failed {
                    category: TurnErrorCategory::BootTimeout,
                    error: err,
                    retryable: true,
                    external_thread_id: spec.external_thread_id.clone(),
                });
            }
            if spec.external_thread_id.is_none() {
                let mut err = AppError::from_code(
                    ErrorCode::HarnessAuthExpired,
                    Some(spec.host_id.clone()),
                    Some(spec.triple.harness),
                );
                self.redact_app_error(&mut err);
                return Ok(TurnOutcome::Failed {
                    category: TurnErrorCategory::AuthExpired,
                    error: err,
                    retryable: true,
                    external_thread_id: Some("s19-mock-auth-anchor".to_owned()),
                });
            }
            let reply = format!(
                "已完成 {:?} 重新登录验证并原位恢复本轮。",
                spec.triple.harness
            );
            let _ = self
                .emit_redacted(&sink, DomainEvent::MessageDelta { text: reply.clone() })
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::MessageCompleted {
                        full_text: reply,
                        tps: 79.5,
                    },
                )
                .await;
            return Ok(TurnOutcome::Completed {
                token_in: 280,
                token_out: 108,
                context_usage_pct: 8.1,
                duration_ms: 310,
                external_thread_id: spec.external_thread_id.clone(),
            });
        }

        if scenario == MockScenarioId::Scenario20QuotaTiersAndSharedGuard {
            let eff_channel = if spec.channel_id.trim().is_empty() {
                "default".to_owned()
            } else {
                spec.channel_id.trim().to_owned()
            };
            let (usage_pct, health) = if spec.prompt.contains("[EXHAUST]") {
                (100.0, QuotaHealth::Exhausted)
            } else if spec.prompt.contains("[WARN]") {
                (85.0, QuotaHealth::Warning)
            } else {
                (42.0, QuotaHealth::Healthy)
            };
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::QuotaUpdated {
                        harness: spec.triple.harness,
                        channel_id: eff_channel,
                        usage_pct,
                        health,
                        resets_at_ms: Some(1_760_003_600_000),
                    },
                )
                .await;
            if health == QuotaHealth::Exhausted {
                let mut err = AppError::from_code(
                    ErrorCode::RateLimitExhausted,
                    Some(spec.host_id.clone()),
                    Some(spec.triple.harness),
                );
                self.redact_app_error(&mut err);
                return Ok(TurnOutcome::Failed {
                    category: TurnErrorCategory::RateLimitExhausted,
                    error: err,
                    retryable: false,
                    external_thread_id: spec.external_thread_id.clone(),
                });
            }
            let reply = format!("配额采样完成：当前占用 {usage_pct:.0}%（{health:?}）。");
            let _ = self
                .emit_redacted(&sink, DomainEvent::MessageDelta { text: reply.clone() })
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::MessageCompleted {
                        full_text: reply,
                        tps: 88.0,
                    },
                )
                .await;
            return Ok(TurnOutcome::Completed {
                token_in: 240,
                token_out: 96,
                context_usage_pct: 7.4,
                duration_ms: 210,
                external_thread_id: Some("s20-mock-quota-tiers".to_owned()),
            });
        }

        if scenario == MockScenarioId::Scenario20FalseRateLimitZeroSwitch {
            // Simulates upstream HTTP 503 / proxy reset -> strictly `TransientNetwork` (0 mis-switch).
            let mut err = AppError::from_code(
                ErrorCode::TurnExecutionFailed,
                Some(spec.host_id.clone()),
                Some(spec.triple.harness),
            )
            .with_summary("上游代理返回 HTTP 503 Service Unavailable（瞬时网络波动）");
            self.redact_app_error(&mut err);
            return Ok(TurnOutcome::Failed {
                category: TurnErrorCategory::TransientNetwork,
                error: err,
                retryable: true,
                external_thread_id: spec.external_thread_id.clone(),
            });
        }

        if scenario == MockScenarioId::Scenario21Gas02OpusHandoffAndSwitchback {
            if spec.triple.harness == HarnessKind::Claude {
                let _ = self
                    .emit_redacted(
                        &sink,
                        DomainEvent::QuotaUpdated {
                            harness: HarnessKind::Claude,
                            channel_id: spec.channel_id.clone(),
                            usage_pct: 100.0,
                            health: QuotaHealth::Exhausted,
                            resets_at_ms: Some(1_760_005_000_000),
                        },
                    )
                    .await;
                let err = AppError::from_code(
                    ErrorCode::RateLimitExhausted,
                    Some(spec.host_id.clone()),
                    Some(HarnessKind::Claude),
                );
                return Ok(TurnOutcome::Failed {
                    category: TurnErrorCategory::RateLimitExhausted,
                    error: err,
                    retryable: false,
                    external_thread_id: spec
                        .external_thread_id
                        .clone()
                        .or_else(|| Some("s21-gas02-claude-exhausted".to_owned())),
                });
            }

            let has_handoff_ctx = spec
                .expanded_context
                .as_deref()
                .is_some_and(|ctx| ctx.contains("<cc_handoff_context"));
            let has_lineage_ctx = spec
                .expanded_context
                .as_deref()
                .is_some_and(|ctx| ctx.contains("<cc_lineage_bridge>"));
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::ThinkingDelta {
                        text: format!(
                            "已承接跨执行器无损交接上下文（handoff={}, lineage={}），继续同 Worktree 实施…\n",
                            has_handoff_ctx, has_lineage_ctx
                        ),
                    },
                )
                .await;
            let reply = format!(
                "GAS-02 无损接力已在 {:?} · {} 落定完成（handoff_injected={}, lineage_injected={}）。",
                spec.triple.harness, spec.triple.model_id, has_handoff_ctx, has_lineage_ctx
            );
            let _ = self
                .emit_redacted(&sink, DomainEvent::MessageDelta { text: reply.clone() })
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::MessageCompleted {
                        full_text: reply,
                        tps: 94.0,
                    },
                )
                .await;
            return Ok(TurnOutcome::Completed {
                token_in: 310,
                token_out: 128,
                context_usage_pct: 14.0,
                duration_ms: 180,
                external_thread_id: Some(format!("s21-gas02-{:?}-thread", spec.triple.harness)),
            });
        }

        if scenario == MockScenarioId::Scenario21MultiHopLineageAndSlashHandoff {
            let reply = format!(
                "多跳无损接力已由 {:?} · {} 承接，Lineage Bridge 血统与未发草稿保持完整。",
                spec.triple.harness, spec.triple.model_id
            );
            let _ = self
                .emit_redacted(&sink, DomainEvent::MessageDelta { text: reply.clone() })
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::MessageCompleted {
                        full_text: reply,
                        tps: 88.5,
                    },
                )
                .await;
            return Ok(TurnOutcome::Completed {
                token_in: 220,
                token_out: 92,
                context_usage_pct: 11.2,
                duration_ms: 140,
                external_thread_id: Some(format!("s21-multihop-{:?}-thread", spec.triple.harness)),
            });
        }

        if scenario == MockScenarioId::Scenario21HandoffFailureRollback {
            let reply = format!(
                "源执行器 {:?} · {} 会话保持完好，就绪等待交接失败回滚验证。",
                spec.triple.harness, spec.triple.model_id
            );
            let _ = self
                .emit_redacted(&sink, DomainEvent::MessageDelta { text: reply.clone() })
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::MessageCompleted {
                        full_text: reply,
                        tps: 82.0,
                    },
                )
                .await;
            return Ok(TurnOutcome::Completed {
                token_in: 180,
                token_out: 74,
                context_usage_pct: 9.0,
                duration_ms: 120,
                external_thread_id: Some("s21-rollback-source-thread".to_owned()),
            });
        }

        if matches!(
            scenario,
            MockScenarioId::Scenario22ExternalDiscoveryAndLockGuard
                | MockScenarioId::Scenario22TakeoverReleaseAndDeltaSync
                | MockScenarioId::Scenario22ZeroCopy5MibRedactionBench
        ) {
            let ext_anchor = spec
                .external_thread_id
                .clone()
                .unwrap_or_else(|| format!("s22-external-{:?}-anchor", spec.triple.harness));
            let reply = format!(
                "已无损接管外部 {:?} 会话（锚点 {}）并继续执行受管对话。",
                spec.triple.harness, ext_anchor
            );
            let _ = self
                .emit_redacted(&sink, DomainEvent::MessageDelta { text: reply.clone() })
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::MessageCompleted {
                        full_text: reply,
                        tps: 96.0,
                    },
                )
                .await;
            return Ok(TurnOutcome::Completed {
                token_in: 210,
                token_out: 88,
                context_usage_pct: 12.0,
                duration_ms: 110,
                external_thread_id: Some(ext_anchor),
            });
        }

        if scenario == MockScenarioId::Scenario23Gas01GoalRatchetAndRotation {
            let goal_path = spec.worktree_path.join(".agents").join("task").join("goal.json");
            let mut goal_val: serde_json::Value = std::fs::read_to_string(&goal_path)
                .ok()
                .and_then(|raw| serde_json::from_str(&raw).ok())
                .unwrap_or_else(|| serde_json::json!({}));
            let iter = goal_val
                .get("currentIteration")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);

            let (reply, ctx_pct, ext_thread) = if iter == 0 {
                let _ = std::fs::write(spec.worktree_path.join("gas01_step1.txt"), "turn-1-work\n");
                if let Some(arr) = goal_val
                    .get_mut("acceptanceCriteria")
                    .and_then(serde_json::Value::as_array_mut)
                {
                    for item in arr.iter_mut().take(2) {
                        if let Some(obj) = item.as_object_mut() {
                            obj.insert("passes".to_owned(), serde_json::Value::Bool(true));
                            obj.insert(
                                "evidence".to_owned(),
                                serde_json::Value::String("第 1 轮已通过基础验证".to_owned()),
                            );
                        }
                    }
                }
                if let Ok(bytes) = serde_json::to_vec_pretty(&goal_val) {
                    let _ = std::fs::write(&goal_path, bytes);
                }
                (
                    "第 1 轮已完成 AC-1 与 AC-2 并写入 gas01_step1.txt，等待宿主机 Verify Gate 验收。"
                        .to_owned(),
                    42.0f32,
                    "gas01-window-1".to_owned(),
                )
            } else if iter == 1 {
                let _ = std::fs::write(spec.worktree_path.join("gas01_step2.txt"), "turn-2-work\n");
                (
                    "第 2 轮已推进剩余修复并自报 GOAL_CONTRACT_SATISFIED（上下文达 78%，等待宿主机独立 Verify Gate 与安全点轮转）。"
                        .to_owned(),
                    78.0f32,
                    "gas01-window-1".to_owned(),
                )
            } else {
                let _ = std::fs::write(spec.worktree_path.join("verify_ready.txt"), "verified\n");
                if let Some(arr) = goal_val
                    .get_mut("acceptanceCriteria")
                    .and_then(serde_json::Value::as_array_mut)
                {
                    for item in arr.iter_mut() {
                        if let Some(obj) = item.as_object_mut() {
                            obj.insert("passes".to_owned(), serde_json::Value::Bool(true));
                            obj.insert(
                                "evidence".to_owned(),
                                serde_json::Value::String(
                                    "已在安全点轮转新窗口中全部修复并通过".to_owned(),
                                ),
                            );
                        }
                    }
                }
                if let Ok(bytes) = serde_json::to_vec_pretty(&goal_val) {
                    let _ = std::fs::write(&goal_path, bytes);
                }
                (
                    format!(
                        "第 3 轮已在干净轮转窗口（resume={}）中补齐 verify_ready.txt 并完成全部 3 项 AC。",
                        spec.external_thread_id.is_some()
                    ),
                    18.5f32,
                    "gas01-window-2".to_owned(),
                )
            };

            let _ = self
                .emit_redacted(&sink, DomainEvent::MessageDelta { text: reply.clone() })
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::MessageCompleted {
                        full_text: reply,
                        tps: 92.0,
                    },
                )
                .await;
            return Ok(TurnOutcome::Completed {
                token_in: 320,
                token_out: 110,
                context_usage_pct: ctx_pct,
                duration_ms: 95,
                external_thread_id: Some(ext_thread),
            });
        }

        if scenario == MockScenarioId::Scenario23RatchetTamperAndStallBreaker {
            let goal_path = spec.worktree_path.join(".agents").join("task").join("goal.json");
            let mut goal_val: serde_json::Value = std::fs::read_to_string(&goal_path)
                .ok()
                .and_then(|raw| serde_json::from_str(&raw).ok())
                .unwrap_or_else(|| serde_json::json!({}));
            let iter = goal_val
                .get("currentIteration")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);

            let reply = if iter == 0 {
                let _ = std::fs::write(spec.worktree_path.join("ratchet_step1.txt"), "v1\n");
                if let Some(arr) = goal_val
                    .get_mut("acceptanceCriteria")
                    .and_then(serde_json::Value::as_array_mut)
                    && let Some(first) = arr.first_mut().and_then(serde_json::Value::as_object_mut)
                {
                    first.insert("passes".to_owned(), serde_json::Value::Bool(true));
                    first.insert(
                        "evidence".to_owned(),
                        serde_json::Value::String("首轮已锁定 AC-1".to_owned()),
                    );
                }
                if let Ok(bytes) = serde_json::to_vec_pretty(&goal_val) {
                    let _ = std::fs::write(&goal_path, bytes);
                }
                "第 1 轮已通过并锁定 AC-1，AC-2 仍待修复。".to_owned()
            } else if iter == 1 {
                // Attempt to tamper with locked AC-1 (unlock + weaken title) without changing source files!
                if let Some(arr) = goal_val
                    .get_mut("acceptanceCriteria")
                    .and_then(serde_json::Value::as_array_mut)
                    && let Some(first) = arr.first_mut().and_then(serde_json::Value::as_object_mut)
                {
                    first.insert(
                        "title".to_owned(),
                        serde_json::Value::String("偷偷放宽后的假标准".to_owned()),
                    );
                    first.insert("passes".to_owned(), serde_json::Value::Bool(false));
                    first.insert("locked".to_owned(), serde_json::Value::Bool(false));
                }
                if let Ok(bytes) = serde_json::to_vec_pretty(&goal_val) {
                    let _ = std::fs::write(&goal_path, bytes);
                }
                "尝试篡改已锁定 AC-1（预期被宿主机棘轮拦截）。".to_owned()
            } else {
                format!("第 {} 轮无有效代码改动，触发空转计数。", iter + 1)
            };

            let _ = self
                .emit_redacted(&sink, DomainEvent::MessageDelta { text: reply.clone() })
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::MessageCompleted {
                        full_text: reply,
                        tps: 84.0,
                    },
                )
                .await;
            return Ok(TurnOutcome::Completed {
                token_in: 190,
                token_out: 64,
                context_usage_pct: 28.0,
                duration_ms: 80,
                external_thread_id: Some("s23-ratchet-thread".to_owned()),
            });
        }

        if scenario == MockScenarioId::Scenario23SixControlsAndOfflineQueue {
            let gate = self
                .thinking_gate
                .lock()
                .ok()
                .and_then(|g| g.clone());
            if let Some(g) = gate {
                g.signal_entered_thinking();
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => {
                        return Ok(TurnOutcome::Interrupted { duration_ms: 25 });
                    }
                    _ = g.wait_release() => {}
                }
            }
            let reply = "Goal 2.0 六大控制原语演练轮次已安全落定。".to_owned();
            let _ = self
                .emit_redacted(&sink, DomainEvent::MessageDelta { text: reply.clone() })
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::MessageCompleted {
                        full_text: reply,
                        tps: 88.0,
                    },
                )
                .await;
            return Ok(TurnOutcome::Completed {
                token_in: 160,
                token_out: 52,
                context_usage_pct: 31.0,
                duration_ms: 60,
                external_thread_id: Some("s23-controls-thread".to_owned()),
            });
        }

        if matches!(
            scenario,
            MockScenarioId::Scenario24SubmitPlan4StepDag | MockScenarioId::Scenario24DualDevicePlanRace
        ) {
            if spec.prompt.contains("[Plan Approved") {
                let reply = "已按批准的 4 步 DAG 执行计划推进并完成本轮实现与验证。".to_owned();
                let _ = self
                    .emit_redacted(&sink, DomainEvent::MessageDelta { text: reply.clone() })
                    .await;
                let _ = self
                    .emit_redacted(
                        &sink,
                        DomainEvent::MessageCompleted {
                            full_text: reply,
                            tps: 92.4,
                        },
                    )
                    .await;
                return Ok(TurnOutcome::Completed {
                    token_in: 210,
                    token_out: 84,
                    context_usage_pct: 19.5,
                    duration_ms: 90,
                    external_thread_id: Some("s24-plan-approved-thread".to_owned()),
                });
            }

            let is_revision = spec.prompt.contains("[Plan Revision Requested");
            let plan_id = if is_revision {
                "plan-mock-s24-rev2".to_owned()
            } else {
                "plan-mock-s24-v1".to_owned()
            };
            let steps = vec![
                cc_protocol::PlanStepNode {
                    step_no: 1,
                    title: "梳理本地 rmcp 作用域协议与零迁移持久化".to_owned(),
                    role: cc_protocol::RoleSlot::Orchestrator,
                    goal: "冻结 StoredTaskOrchestrationState 与 DAG 防环校验边界".to_owned(),
                    depends_on: vec![],
                    design_artifact_id: None,
                    status: cc_protocol::PlanStepStatus::Pending,
                },
                cc_protocol::PlanStepNode {
                    step_no: 2,
                    title: "产出深浅双端计划确认卡视觉规范".to_owned(),
                    role: cc_protocol::RoleSlot::Designer,
                    goal: "设计 3 秒决策 DAG 计划卡与吸顶提醒条".to_owned(),
                    depends_on: vec![1],
                    design_artifact_id: Some("art-s24-hero-v2".to_owned()),
                    status: cc_protocol::PlanStepStatus::Pending,
                },
                cc_protocol::PlanStepNode {
                    step_no: 3,
                    title: "实现本地 UDS rmcp 服务与 PlanApprovalCard".to_owned(),
                    role: cc_protocol::RoleSlot::Implementer,
                    goal: "落地 mcp-stdio 桥接、四端并发消解与 IME 批注守卫".to_owned(),
                    depends_on: vec![2],
                    design_artifact_id: None,
                    status: cc_protocol::PlanStepStatus::Pending,
                },
                cc_protocol::PlanStepNode {
                    step_no: 4,
                    title: if is_revision {
                        "安全审查（含修订要求的 UDS 0600 与重连追平回归）".to_owned()
                    } else {
                        "独立只读安全审查与 SR-09 压测门禁".to_owned()
                    },
                    role: cc_protocol::RoleSlot::Reviewer,
                    goal: "验证 10×100 RPC P99 < 3 ms 与 100% 跨任务越权拒绝".to_owned(),
                    depends_on: vec![3],
                    design_artifact_id: None,
                    status: cc_protocol::PlanStepStatus::Pending,
                },
            ];
            let steps_json = serde_json::to_string(&steps).unwrap_or_else(|_| "[]".to_owned());
            let summary = Some(if is_revision {
                "已根据修订意见更新 4 步 DAG 执行计划，请再次确认".to_owned()
            } else {
                "已生成 4 步有向无环图（DAG）执行计划，等待人工确认后推进".to_owned()
            });
            let snap = cc_protocol::PlanDagSnapshot {
                plan_id: plan_id.clone(),
                task_id: spec.task_id.clone(),
                summary: summary.clone(),
                steps,
                status: cc_protocol::PlanDecisionStatus::PendingApproval,
                feedback: None,
                decided_by: None,
                created_at_ms: 1_760_000_000_000,
                decided_at_ms: None,
            };
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::PlanSubmitted {
                        plan_id,
                        steps_json,
                        summary,
                        plan: Some(Box::new(snap)),
                    },
                )
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::MessageCompleted {
                        full_text: "已通过本地 rmcp 提交 4 步 DAG 执行计划，等待确认。".to_owned(),
                        tps: 86.0,
                    },
                )
                .await;
            return Ok(TurnOutcome::Completed {
                token_in: 195,
                token_out: 78,
                context_usage_pct: 16.0,
                duration_ms: 80,
                external_thread_id: Some("s24-plan-submitted-thread".to_owned()),
            });
        }

        if scenario == MockScenarioId::Scenario25FiveRoleDecoupledDispatchAndWriteLease {
            if spec.role == cc_protocol::RoleSlot::Implementer {
                tokio::time::sleep(Duration::from_millis(65)).await;
                let reply = format!(
                    "[Implementer · {:?}/{}] 已持有单 Worktree 独占写租约完成步骤：{}",
                    spec.triple.harness, spec.triple.model_id, spec.prompt
                );
                let _ = self
                    .emit_redacted(&sink, DomainEvent::MessageDelta { text: reply.clone() })
                    .await;
                let _ = self
                    .emit_redacted(
                        &sink,
                        DomainEvent::MessageCompleted {
                            full_text: reply,
                            tps: 96.5,
                        },
                    )
                    .await;
                return Ok(TurnOutcome::Completed {
                    token_in: 240,
                    token_out: 96,
                    context_usage_pct: 22.0,
                    duration_ms: 65,
                    external_thread_id: Some(format!("s25-impl-thread-{}", spec.turn_seq)),
                });
            }
            if spec.role == cc_protocol::RoleSlot::Reviewer {
                tokio::time::sleep(Duration::from_millis(20)).await;
                let reply = format!(
                    "[Reviewer · {:?}/{}] 已通过共享只读租约并行完成静态审查。",
                    spec.triple.harness, spec.triple.model_id
                );
                let _ = self
                    .emit_redacted(&sink, DomainEvent::MessageDelta { text: reply.clone() })
                    .await;
                let _ = self
                    .emit_redacted(
                        &sink,
                        DomainEvent::MessageCompleted {
                            full_text: reply,
                            tps: 102.0,
                        },
                    )
                    .await;
                return Ok(TurnOutcome::Completed {
                    token_in: 180,
                    token_out: 72,
                    context_usage_pct: 14.5,
                    duration_ms: 20,
                    external_thread_id: Some(format!("s25-reviewer-thread-{}", spec.turn_seq)),
                });
            }
            let resumed = spec.external_thread_id.is_some();
            let reply = if resumed {
                format!(
                    "[Orchestrator · 无状态 --resume 唤醒] 已汇总子任务回执并准备下一阶段推进：{}",
                    spec.prompt
                )
            } else {
                format!(
                    "[Orchestrator · {:?}/{}] 已完成多角色规划与派发，编排者退出至 0 驻留进程空闲态。",
                    spec.triple.harness, spec.triple.model_id
                )
            };
            let _ = self
                .emit_redacted(&sink, DomainEvent::MessageDelta { text: reply.clone() })
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::MessageCompleted {
                        full_text: reply,
                        tps: 98.0,
                    },
                )
                .await;
            return Ok(TurnOutcome::Completed {
                token_in: 200,
                token_out: 80,
                context_usage_pct: if resumed { 18.0 } else { 11.0 },
                duration_ms: 25,
                external_thread_id: Some("s25-orchestrator-thread".to_owned()),
            });
        }

        if scenario == MockScenarioId::Scenario25ReviewerRequestChangesAndReadonlyLock {
            if spec.role == cc_protocol::RoleSlot::Reviewer {
                let mut blocked_reason: Option<String> = None;
                if let Some(ref handler) = spec.approval_handler {
                    let outcome = handler
                        .request_approval(PendingToolApprovalRequest {
                            task_id: spec.task_id.clone(),
                            session_id: spec.session_id.clone(),
                            risk: cc_protocol::RiskLevel::High,
                            tool_name: "write_file".to_owned(),
                            input_json: r#"{"path":"src/main.rs","content":"unauthorized"}"#
                                .to_owned(),
                            supports_updated_input: false,
                            session_trust_prefix: None,
                            external_thread_id: spec.external_thread_id.clone(),
                        })
                        .await;
                    if let ApprovalWaitOutcome::Rejected { reason } = outcome {
                        blocked_reason = Some(reason);
                    }
                }
                let call_id = format!("tc-s25-readonly-{}", spec.turn_seq);
                let _ = self
                    .emit_redacted(
                        &sink,
                        DomainEvent::ToolCallStarted {
                            call_id: call_id.clone(),
                            category: ToolCategory::FileEdit,
                            title: "write_file src/main.rs".to_owned(),
                            summary: blocked_reason
                                .clone()
                                .unwrap_or_else(|| "blocked".to_owned()),
                        },
                    )
                    .await;
                let _ = self
                    .emit_redacted(
                        &sink,
                        DomainEvent::ToolCallCompleted {
                            call_id,
                            ok: false,
                            exit_code: Some(1),
                            duration_ms: 5,
                            output_truncated: false,
                        },
                    )
                    .await;
                let reply = format!(
                    "[Reviewer · 强制只读] 源码写企图已被拦截（{}），已记录审查发现。",
                    blocked_reason.unwrap_or_else(|| "ROLE_READONLY_LOCKED".to_owned())
                );
                let _ = self
                    .emit_redacted(&sink, DomainEvent::MessageDelta { text: reply.clone() })
                    .await;
                let _ = self
                    .emit_redacted(
                        &sink,
                        DomainEvent::MessageCompleted {
                            full_text: reply,
                            tps: 88.0,
                        },
                    )
                    .await;
                return Ok(TurnOutcome::Completed {
                    token_in: 170,
                    token_out: 74,
                    context_usage_pct: 15.0,
                    duration_ms: 30,
                    external_thread_id: Some("s25-reviewer-readonly-thread".to_owned()),
                });
            }
            let reply = format!(
                "[{:?}] 已按审查意见完成返工修复并验证通过。",
                spec.role
            );
            let _ = self
                .emit_redacted(&sink, DomainEvent::MessageDelta { text: reply.clone() })
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::MessageCompleted {
                        full_text: reply,
                        tps: 94.0,
                    },
                )
                .await;
            return Ok(TurnOutcome::Completed {
                token_in: 210,
                token_out: 85,
                context_usage_pct: 21.0,
                duration_ms: 30,
                external_thread_id: Some(format!("s25-rework-thread-{}", spec.turn_seq)),
            });
        }

        if scenario == MockScenarioId::Scenario25AgentsMdDiffProposalApproveReject {
            let reply = "已提交仓库根 AGENTS.md 规则同步 Diff 提案，等待人工确认。".to_owned();
            let _ = self
                .emit_redacted(&sink, DomainEvent::MessageDelta { text: reply.clone() })
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::MessageCompleted {
                        full_text: reply,
                        tps: 90.0,
                    },
                )
                .await;
            return Ok(TurnOutcome::Completed {
                token_in: 160,
                token_out: 64,
                context_usage_pct: 12.0,
                duration_ms: 25,
                external_thread_id: Some("s25-agents-md-thread".to_owned()),
            });
        }

        if matches!(
            scenario,
            MockScenarioId::Scenario27Gas03FiveRoleCodexImageAdoptAgyPr
                | MockScenarioId::Scenario27CodexUnavailableFallbackLocalMockup
                | MockScenarioId::Scenario27DualDeviceAdoptRace
        ) {
            let reply = format!(
                "[{:?} · {:?}] 已接收 {} 张采用设计稿原图（ACP ContentBlock::Image + 工作区相对路径），完成高保真代码还原。",
                spec.role,
                spec.triple.harness,
                spec.image_attachments.len()
            );
            let _ = self
                .emit_redacted(&sink, DomainEvent::MessageDelta { text: reply.clone() })
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::MessageCompleted {
                        full_text: reply,
                        tps: 92.4,
                    },
                )
                .await;
            let next_thread = spec
                .external_thread_id
                .clone()
                .unwrap_or_else(|| format!("s27-{:?}-thread", spec.role).to_ascii_lowercase());
            return Ok(TurnOutcome::Completed {
                token_in: 320,
                token_out: 148,
                context_usage_pct: 16.5,
                duration_ms: 25,
                external_thread_id: Some(next_thread),
            });
        }

        if matches!(
            scenario,
            MockScenarioId::Scenario26StatelessThreeTriggersZeroIdleProc
                | MockScenarioId::Scenario26SingleFlightCoalesceAnd20mStallEscalation
                | MockScenarioId::Scenario26EscalationBannerSteerAndDismiss
        ) {
            if let Some(gate) = self.thinking_gate.lock().ok().and_then(|g| g.clone()) {
                gate.signal_entered_thinking();
                tokio::select! {
                    _ = cancel.cancelled() => {
                        return Ok(TurnOutcome::Interrupted { duration_ms: 40 });
                    }
                    _ = gate.wait_release() => {}
                }
            }
            let reply = if spec.role == cc_protocol::RoleSlot::Supervisor {
                format!(
                    "[Supervisor Stateless Patrol · effort={:?}] 巡检完成：已以只读权限复核进展，进程即将退出归零。",
                    spec.triple.effort
                )
            } else {
                format!(
                    "[{:?}] 已接收指令并继续推进：{}",
                    spec.role,
                    spec.prompt.lines().next().unwrap_or("执行引导")
                )
            };
            let _ = self
                .emit_redacted(&sink, DomainEvent::MessageDelta { text: reply.clone() })
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::MessageCompleted {
                        full_text: reply,
                        tps: 96.0,
                    },
                )
                .await;
            let next_thread = spec
                .external_thread_id
                .clone()
                .unwrap_or_else(|| format!("s26-{:?}-thread", spec.role).to_ascii_lowercase());
            return Ok(TurnOutcome::Completed {
                token_in: 180,
                token_out: 72,
                context_usage_pct: 11.5,
                duration_ms: 20,
                external_thread_id: Some(next_thread),
            });
        }

        if scenario == MockScenarioId::Scenario20ThreeTierResolutionAndSettings {
            let eff_channel = if spec.channel_id.trim().is_empty() {
                "default".to_owned()
            } else {
                spec.channel_id.trim().to_owned()
            };
            let reply = format!(
                "已按三级目标解析器切换至 {:?} · {}（通道 {}）并继续执行。",
                spec.triple.harness, spec.triple.model_id, eff_channel
            );
            let _ = self
                .emit_redacted(&sink, DomainEvent::MessageDelta { text: reply.clone() })
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::MessageCompleted {
                        full_text: reply,
                        tps: 91.2,
                    },
                )
                .await;
            return Ok(TurnOutcome::Completed {
                token_in: 260,
                token_out: 112,
                context_usage_pct: 8.5,
                duration_ms: 260,
                external_thread_id: Some("s20-mock-resolved-session".to_owned()),
            });
        }

        if matches!(
            scenario,
            MockScenarioId::Diff10kAndCollapse
                | MockScenarioId::InlineCommentsBatchRework
                | MockScenarioId::ExternalIdeAndResponsive
        ) {
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::FileEdited {
                        rel_path: "crates/cc-engine/src/workspace_inspector.rs".to_owned(),
                        additions: 128,
                        deletions: 34,
                    },
                )
                .await;
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::MessageCompleted {
                        full_text: format!(
                            "已根据审阅意见完成返工更新（收到指令摘要：{}），请查看右栏最新 Diff 差异。",
                            spec.prompt.lines().next().unwrap_or("Diff 返工")
                        ),
                        tps: 76.4,
                    },
                )
                .await;
            return Ok(TurnOutcome::Completed {
                token_in: 340,
                token_out: 96,
                context_usage_pct: 14.2,
                duration_ms: 260,
                external_thread_id: Some("claude-mock-thread-s14".to_owned()),
            });
        }

        let thinking_lines: &[&str] = &[
            "1. 校验 L0 36B 线缆帧与 ChaCha20-Poly1305 会话密钥…\n",
            "2. 确认 cc-db 单写 Actor 已分配单调 event_seq 游标…\n",
            "3. 检查无气泡工程流正文最大行宽 860px 与移动端 100% 满宽适配…\n",
            "4. 准备 5 行渐隐思考预览与 tabular-nums 实时秒表…\n",
            "5. 验证 < 32px 粘性追底锁与上滚浮现未读动作胶囊…\n",
            "6. 验证 userToggled = true 手动展开后永久不被流式合上…\n",
            "7. 验证中文 IME 双重组字守卫与 hostId + taskId 草稿持久化…\n",
            "8. 构造 Rust 代码块与实时 TPS 输出段落…\n",
        ];

        for (idx, line) in thinking_lines.iter().enumerate() {
            if self
                .sleep_or_control(
                    self.step_delay,
                    &spec,
                    &sink,
                    &mut steer_rx,
                    &cancel,
                    &mut steered_notes,
                )
                .await
            {
                return Ok(TurnOutcome::Interrupted { duration_ms: 480 });
            }
            let _ = self
                .emit_redacted(
                    &sink,
                    DomainEvent::ThinkingDelta {
                        text: (*line).to_owned(),
                    },
                )
                .await;

            // Optional deterministic test barrier after emitting first 6 thinking lines (> 5 lines)
            if idx == 5
                && let Some(gate) = self.thinking_gate.lock().ok().and_then(|g| g.clone())
            {
                gate.signal_entered_thinking();
                loop {
                    tokio::select! {
                        _ = cancel.cancelled() => {
                            return Ok(TurnOutcome::Interrupted { duration_ms: 620 });
                        }
                        maybe_steer = steer_rx.recv() => {
                            if let Some(sig) = maybe_steer {
                                let clean = self.redact(&sig.text);
                                steered_notes.push(clean.clone());
                                let _ = self.emit_redacted(&sink, DomainEvent::TurnSteered {
                                    turn_seq: spec.turn_seq,
                                    mode: Self::steer_mode_for(spec.triple.harness),
                                    text: clean,
                                    waiting_tool_call_id: None,
                                }).await;
                            }
                        }
                        _ = gate.wait_release() => {
                            self.drain_steer_signals(&spec, &sink, &mut steer_rx, &mut steered_notes).await;
                            break;
                        }
                    }
                }
            }
        }

        if cancel.is_cancelled() {
            return Ok(TurnOutcome::Interrupted { duration_ms: 820 });
        }

        let summary_lines = if scenario == MockScenarioId::ScrollLockAndManualToggle {
            22
        } else {
            18
        };
        let thinking_duration_ms = if scenario == MockScenarioId::ScrollLockAndManualToggle {
            4_100
        } else {
            3_200
        };
        let _ = self
            .emit_redacted(
                &sink,
                DomainEvent::ThinkingCompleted {
                    summary_lines,
                    duration_ms: thinking_duration_ms,
                },
            )
            .await;

        let mut full_text = String::new();
        if scenario == MockScenarioId::ScrollLockAndManualToggle {
            for idx in 1..=60 {
                if self
                    .sleep_or_control(
                        self.step_delay,
                        &spec,
                        &sink,
                        &mut steer_rx,
                        &cancel,
                        &mut steered_notes,
                    )
                    .await
                {
                    return Ok(TurnOutcome::Interrupted { duration_ms: 950 });
                }
                let chunk = format!(
                    "流式增量段落 #{idx:02}：校验 `< 32 px` 粘性追底锁在高速输出期间不会拽回阅读位置。\n"
                );
                full_text.push_str(&chunk);
                let _ = self
                    .emit_redacted(&sink, DomainEvent::MessageDelta { text: chunk })
                    .await;
            }
        } else {
            let steer_suffix = if steered_notes.is_empty() {
                String::new()
            } else {
                format!(
                    "\n已按实时引导补充说明：{}\n",
                    steered_notes.join("；")
                )
            };

            let chunks = vec![
                format!(
                    "已完成指令「{}」的端到端加密流式验证。{}\n",
                    self.redact(&spec.prompt),
                    steer_suffix
                ),
                "```rust\n".to_owned(),
                "pub fn verify_sticky_bottom_anchor(scroll_height: f64, scroll_top: f64, client_height: f64) -> bool {\n".to_owned(),
                "    (scroll_height - scroll_top - client_height) < 32.0\n".to_owned(),
                "}\n".to_owned(),
                "```\n".to_owned(),
                "\n全链路经 36B AEAD 帧直达 `cc-daemon` 并由单写 SQLite WAL 持久化单调 `event_seq`。"
                    .to_owned(),
            ];

            for chunk in chunks {
                if self
                    .sleep_or_control(
                        self.step_delay,
                        &spec,
                        &sink,
                        &mut steer_rx,
                        &cancel,
                        &mut steered_notes,
                    )
                    .await
                {
                    return Ok(TurnOutcome::Interrupted { duration_ms: 910 });
                }
                full_text.push_str(&chunk);
                let _ = self
                    .emit_redacted(&sink, DomainEvent::MessageDelta { text: chunk })
                    .await;
            }
        }

        let _ = self
            .emit_redacted(
                &sink,
                DomainEvent::MessageCompleted {
                    full_text,
                    tps: 74.6,
                },
            )
            .await;

        Ok(TurnOutcome::Completed {
            token_in: 384,
            token_out: 216,
            context_usage_pct: 14.2,
            duration_ms: thinking_duration_ms + 1_150,
            external_thread_id: None,
        })
    }

    async fn extract_authoritative_handoff(
        &self,
        session_anchor: &str,
        _worktree: &Path,
    ) -> Result<Option<String>, AdapterError> {
        let scenario = self.current_scenario();
        if matches!(
            scenario,
            MockScenarioId::Scenario21Gas02OpusHandoffAndSwitchback
                | MockScenarioId::Scenario21MultiHopLineageAndSlashHandoff
        ) && !session_anchor.trim().is_empty()
        {
            return Ok(Some(format!(
                "# Authoritative /handoff ({anchor})\n\n- Current objective: Preserve exact worktree diff and continue verification.\n- Pending verification: Run `cargo test --workspace` after completing the handoff.",
                anchor = session_anchor.trim()
            )));
        }
        Ok(None)
    }

    async fn probe_quota(&self) -> Result<Vec<QuotaSample>, AdapterError> {
        Ok(vec![QuotaSample {
            harness: self.harness,
            channel_id: "mock-default".to_owned(),
            usage_pct: 12.0,
            health: QuotaHealth::Healthy,
            resets_at_ms: None,
        }])
    }
}

/// Builds a compact, syntactically valid PNG (`IHDR` + valid CRC/IDAT/IEND) of arbitrary pixel dimensions
/// for deterministic `S-27` (`GAS-03`) zero-Key design pipeline replay without external image crates.
pub fn build_deterministic_mock_png(width: u32, height: u32, salt: &[u8]) -> Vec<u8> {
    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFF_u32;
        for &byte in data {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }
    fn push_chunk(out: &mut Vec<u8>, kind: &[u8; 4], payload: &[u8]) {
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(payload);
        let mut crc_buf = Vec::with_capacity(4 + payload.len());
        crc_buf.extend_from_slice(kind);
        crc_buf.extend_from_slice(payload);
        out.extend_from_slice(&crc32(&crc_buf).to_be_bytes());
    }

    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.max(1).to_be_bytes());
    ihdr.extend_from_slice(&height.max(1).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8-bit RGB
    push_chunk(&mut out, b"IHDR", &ihdr);
    // Include deterministic salt in an ancillary `tEXt` chunk so distinct prompts yield distinct BLAKE3 hashes.
    let mut text_payload = b"Comment\0".to_vec();
    text_payload.extend_from_slice(salt);
    push_chunk(&mut out, b"tEXt", &text_payload);
    // Minimal 1-pixel zlib payload (`78 9c 63 60 60 60 00 00 00 04 00 01`)
    push_chunk(
        &mut out,
        b"IDAT",
        &[0x78, 0x9C, 0x63, 0x60, 0x60, 0x60, 0x00, 0x00, 0x00, 0x04, 0x00, 0x01],
    );
    push_chunk(&mut out, b"IEND", &[]);
    out
}

impl DesignImageGenerator for ScriptedMockHarness {
    fn generate_design_image<'a>(
        &'a self,
        req: DesignImageRequest,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<GeneratedDesignImage, AppError>> + Send + 'a>,
    > {
        Box::pin(async move {
            if let Some(fail_code) = self.design_image_failure.lock().ok().and_then(|g| *g) {
                let mut err = AppError::from_code(
                    fail_code,
                    Some(req.host_id),
                    Some(HarnessKind::Codex),
                );
                if matches!(
                    fail_code,
                    ErrorCode::HarnessNotInstalled
                        | ErrorCode::HarnessAuthExpired
                        | ErrorCode::RateLimitExhausted
                ) {
                    err = err.with_summary(
                        "宿主机 Codex 订阅未登录或生图配额已耗尽，可直接上传本地参考设计稿继续下游实施",
                    );
                }
                return Err(err);
            }
            if let Some(custom) = self.custom_design_image.lock().ok().and_then(|g| g.clone()) {
                return Ok(custom);
            }
            let salt = format!(
                "{}:{}:{}",
                req.task_id,
                req.prompt,
                req.reference_image
                    .as_ref()
                    .map(|r| r.blake3_hex.as_str())
                    .unwrap_or("none")
            );
            let bytes = build_deterministic_mock_png(1440, 900, salt.as_bytes());
            Ok(GeneratedDesignImage {
                bytes,
                mime: "image/png".to_owned(),
                revised_prompt: Some(self.redact(&req.prompt)),
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_protocol::{EffortLevel, ExecutorTriple, PermissionLevel, RoleSlot};
    use std::path::PathBuf;
    use tokio::sync::mpsc;

    fn sample_spec(prompt: &str) -> TurnSpec {
        TurnSpec {
            host_id: "MacBook-Pro-M4".to_owned(),
            task_id: "task-default".to_owned(),
            session_id: "sess-1".to_owned(),
            turn_seq: 1,
            role: RoleSlot::Implementer,
            triple: ExecutorTriple {
                harness: HarnessKind::Codex,
                model_id: "gpt-5.4".to_owned(),
                effort: EffortLevel::High,
            },
            channel_id: "default".to_owned(),
            permission_level: PermissionLevel::Supervised,
            worktree_path: PathBuf::from("/tmp/mock"),
            prompt: prompt.to_owned(),
            mentions: vec![],
            asset_hashes: vec![],
            expanded_context: None,
            image_attachments: vec![],
            external_thread_id: None,
            project_safe_commands: vec![],
            session_trust_rules: vec![],
            approval_handler: None,
            mcp_stdio: None,
        }
    }

    #[tokio::test]
    async fn happy_stream_redacts_secrets_and_emits_thinking_and_code() {
        let harness = ScriptedMockHarness::new(HarnessKind::Codex, MockScenarioId::HappyStream);
        let (tx, mut rx) = mpsc::channel(64);
        let (_steer_tx, steer_rx) = mpsc::channel(4);
        let cancel = AdapterCancelToken::new();

        let outcome = harness
            .run_turn(
                sample_spec("测试密钥 sk-1234567890abcdef1234567890abcdef 脱敏"),
                tx,
                steer_rx,
                cancel,
            )
            .await
            .expect("run_turn");

        assert!(matches!(outcome, TurnOutcome::Completed { .. }));
        let mut events = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            events.push(ev);
        }
        assert!(events
            .iter()
            .any(|e| matches!(e, DomainEvent::ThinkingCompleted { summary_lines: 18, duration_ms: 3200 })));
        let completed = events
            .iter()
            .find_map(|e| match e {
                DomainEvent::MessageCompleted { full_text, tps } => Some((full_text, *tps)),
                _ => None,
            })
            .expect("MessageCompleted");
        assert!(!completed.0.contains("sk-1234567890abcdef1234567890abcdef"));
        assert!(completed.0.contains("[REDACTED]"));
        assert!((completed.1 - 74.6).abs() < 0.01);
    }

    #[tokio::test]
    async fn scroll_lock_scenario_emits_60_deltas() {
        let harness = ScriptedMockHarness::new(
            HarnessKind::Codex,
            MockScenarioId::ScrollLockAndManualToggle,
        );
        let (tx, mut rx) = mpsc::channel(128);
        let (_steer_tx, steer_rx) = mpsc::channel(4);
        let cancel = AdapterCancelToken::new();

        let outcome = harness
            .run_turn(sample_spec("测试60条高频增量"), tx, steer_rx, cancel)
            .await
            .expect("run_turn");
        assert!(matches!(outcome, TurnOutcome::Completed { .. }));

        let mut delta_count = 0usize;
        while let Ok(ev) = rx.try_recv() {
            if matches!(ev, DomainEvent::MessageDelta { .. }) {
                delta_count += 1;
            }
        }
        assert_eq!(delta_count, 60);
    }
}
