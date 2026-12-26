import { validatePairingCodeOrUri } from '../features/pairing/pairingValidation';
import {
  deriveDefaultCloneDirName,
  hitsLayer0DangerGuard,
  normalizeDisplayRepoPath,
  validateBranchName,
  validateCloneRepoUrl,
  validateDeployCommand,
  validateSafeCommandEntry,
  validateTargetDirName,
} from '../features/projects/projectValidation';
import {
  isValidHhmm,
  isValidRelayUrl,
} from '../features/settings/settingsValidation';
import {
  deriveBranchPreview,
  findActiveMainDirWriteTask,
  isCancellableTaskStatus,
  validateTaskBaseBranch,
  validateTaskTitle,
} from '../features/tasks/taskValidation';
import {
  DEFAULT_QUOTA_WARNING_PCT,
  MAX_QUOTA_WARNING_PCT,
  MIN_QUOTA_WARNING_PCT,
  clampEffortForHarness,
  cloneBuiltinEquivalenceGroups,
  cloneDefaultProjectFallbackChain,
  computeEffectiveQuotaHealth,
  normalizeChannelId,
} from '../features/quota/quotaResolution';
import {
  GOAL_DEFAULT_COMPLETION_PROMISE,
  isDangerousVerifyCommand,
} from '../features/goal/goalValidation';
import {
  BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID,
  cloneTeamTemplate,
  createBuiltinFlagshipTemplate,
  isForcedReadOnlyRole,
  sanitizeTemplateForSubmit,
  validateTeamTemplateDraft,
} from '../features/team/teamValidation';
import {
  CRON_DEFAULT_RUN_ONCE_GRACE_MS,
  CRON_MAX_RECENT_RUNS,
  evaluateLocalFiveFieldCronPreview,
  findNextLocalCronFireMs,
  sortCronJobsForDisplay,
} from '../features/cron/cronValidation';
import { synthesizeUnifiedInboxItems } from '../features/inbox/inboxModel';
import {
  buildMatchedSnippet,
  extractSearchableEventText,
  mergeHybridSearchHits,
} from '../features/palette/paletteModel';
import {
  NATIVE_SHELL_WINDOW_ID,
  postNativeShellBroadcast,
  trayBadgeEquals,
} from '../features/native-shell/nativeShellModel';
import { S06StreamScenarioEngine, type StreamFixtureController } from './fixture';
import type {
  AgentsMdSyncProposalDto,
  AppError,
  AuthorizedClientSummary,
  BurnInCutoverReport,
  BurnInMetricRow,
  ChangedFileSummary,
  ClientCommand,
  ClientForm,
  ConnectionHostEvent,
  CronJobSummary,
  CronRunRecord,
  CronSchedulePreview,
  DiffCommentItem,
  DiffViewport,
  EffectiveSettings,
  EquivalenceGroup,
  EventEnvelope,
  ExecutorTriple,
  ExternalPreviewEntry,
  ExternalSessionPreview,
  ExternalSessionSummary,
  ExternalTakeoverInfo,
  FeatureMicroSpecCardDto,
  FoundationBridgeSummaryDto,
  FourGateEvaluationDto,
  GoalContractDto,
  GoalStateSnapshot,
  GoldenScenarioSignoff,
  HostConnectionSnapshot,
  HostDoctorReport,
  HarnessChannelDescriptor,
  HarnessKind,
  HarnessModelDescriptor,
  HostSettingsPatch,
  HostSummary,
  HostToolAuthState,
  HostToolProbeItem,
  LearningItemDto,
  LearningRevisionDto,
  NativeTrayBadgeState,
  OfflineQueueItem,
  OptimizationConsoleSnapshotDto,
  OptimizationDiffResultDto,
  OptimizationFindingDto,
  OptimizationFindingSeverity,
  OptimizationRunDto,
  ProjectFeatureNodeDto,
  ProjectOptimizationConfigDto,
  ScheduleSelectionDto,
  StartOptimizationRunInput,
  PairingChallenge,
  PairingHostEvent,
  PendingApprovalSummary,
  PlanDagSnapshot,
  PlanStepNode,
  ProjectPathPreflight,
  ProjectSummary,
  QuotaSnapshotDto,
  RoleSessionRuntimeSummary,
  RouteTier,
  SafeSwitchbackState,
  SearchHit,
  SecurityCheckItem,
  SecurityPostureReport,
  SelfEvolutionSnapshotDto,
  SlashCommandItem,
  SubtaskDispatchSummary,
  SupervisorEscalationDto,
  SupervisorNoteEntry,
  SupervisorStatusSnapshot,
  TaskAssetSummary,
  TaskDetail,
  TaskTeamTopologySnapshot,
  TeamTemplateDto,
  UnifiedInboxItem,
  V1ProjectImportCandidate,
  V1ProjectImportPreview,
  WorkspaceFileMatch,
  WorktreeGcCandidate,
} from './generated';
import type { ClientBridge, LocalDaemonDescriptor, OpenPtyOptions, PtySessionHandle } from './types';

export type S05TierScenarioStep =
  | 'tier0'
  | 'reconnecting'
  | 'tier2_p2p'
  | 'tier3_wss'
  | 'vps_stopped_on_tier0';

export type S05MailboxScenarioStep =
  | 'offline_2_items'
  | 'mark_next_revoke_consumed'
  | 'quota_full_8mib';

export type S05SkewScenarioStep = 'skipped_with_draft' | 'major_mismatch' | 'minor_skew';

export type S32LanTransitionStep =
  | 'wss_initial'
  | 'str0m_lan_direct'
  | 'fallback_5g_wss'
  | 'ap_isolated_timeout'
  | 'legacy_no_str0m';

export interface PairingFixtureController {
  // S-04 pairing & revocation controls
  confirmHostSas(): void;
  rejectHostSas(): void;
  revokeCurrentDevice(hostId?: string): void;
  probeCommandAfterRevoke(hostId?: string): Promise<AppError['code'] | 'OK'>;
  seedPairedState(): void;
  reset(): void;
  setLatencyMs(ms: number): void;
  setSlowDelayMs(ms: number): void;
  // S-05 four-tier transport, offline mailbox, & version-skew controls
  setReconnectLatencyMs(ms: number): void;
  setRevokeLatencyMs(ms: number): void;
  runScenarioTierSwitchAndOfflineVps(step: S05TierScenarioStep): void;
  runScenarioMailboxQueueAndFull(step: S05MailboxScenarioStep): void;
  runScenarioOfflineSkippedAndSkew(step: S05SkewScenarioStep): void;
  // S-07 Host Doctor & Unified Settings deterministic scenarios
  runScenarioS07DoctorPartialMissing(opts?: { allHarnessesMissing?: boolean }): void;
  runScenarioS07DoctorEmpty(): void;
  runScenarioS07DoctorTimeout(failNext: boolean): void;
  setDoctorCheckLatencyMs(ms: number): void;
  setSettingsSaveLatencyMs(ms: number): void;
  simulateRemoteHostSettingsUpdated(patch: HostSettingsPatch, hostId?: string): void;
  // S-08 Project registry, remote streaming clone & project settings deterministic scenarios
  seedVirtualHostFs(
    entries: Array<{ path: string; exists: boolean; isGitRepo: boolean; branch?: string }>,
    hostId?: string,
  ): void;
  setNextPickedDirectory(path: string | null): void;
  setCloneScenarioMode(mode: 'auto_complete' | 'pause_at_35' | 'fail_git_auth'): void;
  advancePausedCloneToComplete(cloneJobId?: string): void;
  resetProjectsForHost(hostId?: string): void;
  // S-09 Task lifecycle, isolated Worktree & main_dir write mutex deterministic scenarios
  simulateRemoteTaskCancelled(taskId: string, hostId?: string, reason?: string): void;
  seedUnseenMainDirWriteTask(projectId: string, title: string, hostId?: string): TaskDetail;
  seedTaskHistory(taskId: string, pairsCount: number, emitLive?: boolean, hostId?: string): void;
  setTaskCreateLatencyMs(ms: number): void;
  setTaskCancelLatencyMs(ms: number): void;
  resetTasksForHost(hostId?: string): void;
  // S-12 context mentions, slash commands & 256 KiB chunked image upload controls
  setAssetUploadChunkDelayMs(ms: number): void;
  setFailNextAssetUpload(fail: boolean): void;
  // S-15 emergency PTY workspace cleaned guard simulation
  setTaskWorktreeCleaned(taskId: string, cleaned: boolean, hostId?: string): void;
  // S-17/S-19 4-Harness dynamic auth readiness, discovered models & multi-subscription channel pool controls
  setHarnessAuthState(
    harness: HarnessKind,
    authState: HostToolAuthState,
    installed?: boolean,
    hostId?: string,
  ): void;
  setDiscoveredModels(models: HarnessModelDescriptor[], hostId?: string): void;
  setHarnessChannels(
    harness: HarnessKind,
    channels: HarnessChannelDescriptor[],
    hostId?: string,
  ): void;
  setChannelSwitchLatencyMs(ms: number): void;
  setFailNextChannelSwitch(fail: boolean): void;
  // S-20 quota snapshots, Shared Quota Guard & Equivalence Group / Fallback Chain controls
  setQuotaSnapshots(quotas: QuotaSnapshotDto[], hostId?: string): void;
  emitQuotaUpdated(
    snapshot: Omit<QuotaSnapshotDto, 'updatedAtMs'> & { updatedAtMs?: number },
    hostId?: string,
  ): void;
  // S-21 lossless /handoff, multi-hop Lineage Bridge & Safe-Point Switchback controls
  setFailNextHandoffSwitch(fail: boolean): void;
  setHandoffSwitchLatencyMs(ms: number): void;
  addTaskLineageItems(taskId: string, items: string[], hostId?: string): void;
  getTaskSafeSwitchback(hostId: string, taskId: string): SafeSwitchbackState | null;
  // S-22 external CLI incremental discovery, lock guard, takeover/release & cursor delta sync controls
  seedExternalSessions(
    sessions: Array<{
      summary: Omit<ExternalSessionSummary, 'takenOverTaskId'> & {
        takenOverTaskId?: string | null;
      };
      entries: ExternalPreviewEntry[];
      resumeCommand?: string;
      truncated?: boolean;
    }>,
    hostId?: string,
  ): void;
  setExternalSessionLocked(externalId: string, locked: boolean, hostId?: string): void;
  appendExternalSessionEntries(
    externalId: string,
    entries: ExternalPreviewEntry[],
    deltaBytes?: number,
    hostId?: string,
  ): void;
  setExternalScanLatencyMs(ms: number): void;
  setExternalActionLatencyMs(ms: number): void;
  setFailNextExternalScan(fail: boolean): void;
  setForceRaceLockOnNextTakeover(externalId: string | null): void;
  // S-23 Goal Mode 2.0 ratchet, Verify Gate, 75% auto-rotation & stall circuit breaker controls
  setGoalControlLatencyMs(ms: number): void;
  setFailNextGoalControl(code: AppError['code'] | null): void;
  simulateRemoteGoalStateUpdated(
    taskId: string,
    goalState: GoalStateSnapshot,
    opts?: { rotated?: boolean; circuitBroken?: boolean; taskStatus?: TaskDetail['status'] },
    hostId?: string,
  ): void;
  runScenarioS23Gas01Cycle(taskId?: string, hostId?: string): void;
  runScenarioS23RatchetTamperAndStall(taskId?: string, hostId?: string): void;
  // S-24 local rmcp 3.16 scoped server & 4-step DAG PlanApprovalCard controls
  setPlanDecisionLatencyMs(ms: number): void;
  setFailNextPlanDecision(code: AppError['code'] | null): void;
  runScenarioS24SubmitPlan4StepDag(
    taskId?: string,
    hostId?: string,
    opts?: { seedScrollablePrecedingTurns?: boolean; planId?: string },
  ): void;
  runScenarioS24RemoteIphoneApprovePlan(planId?: string, taskId?: string, hostId?: string): void;
  runScenarioS24OfflinePlanAlreadyDecided(restoredDraft?: string, hostId?: string): void;
  // S-25 5-role decoupled team templates, dispatch topology & AGENTS.md confirmation card controls
  setTeamTemplateLatencyMs(ms: number): void;
  setAgentsMdDecisionLatencyMs(ms: number): void;
  setFailNextAgentsMdDecision(code: AppError['code'] | null): void;
  seedManyTeamTemplates(count: number, hostId?: string): void;
  runScenarioS25FiveRoleDispatchAndLease(
    taskId?: string,
    hostId?: string,
    opts?: { subtaskCount?: number },
  ): void;
  runScenarioS25ProposeAgentsMdSync(
    taskId?: string,
    hostId?: string,
    opts?: { seedScrollablePrecedingTurns?: boolean; proposalId?: string },
  ): void;
  runScenarioS25RemoteIphoneApproveAgentsMd(
    proposalId?: string,
    taskId?: string,
    hostId?: string,
  ): void;
  // S-26 Stateless Read-Only Supervisor controls & deterministic replay scenarios
  setSupervisorTriggerLatencyMs(ms: number): void;
  setFailNextSupervisorTrigger(code: AppError['code'] | null): void;
  setEscalationResolveLatencyMs(ms: number): void;
  setFailNextEscalationResolve(code: AppError['code'] | null): void;
  runScenarioS26ThreeTriggersAndQuotaThrottle(
    taskId?: string,
    hostId?: string,
    opts?: { noteCount?: number; sharedQuotaThrottled?: boolean },
  ): void;
  runScenarioS26SingleFlightCoalesceAndStallEscalation(
    taskId?: string,
    hostId?: string,
    opts?: { seedScrollableTurns?: boolean; escalationId?: string; coalescedPending?: number },
  ): void;
  runScenarioS26EmitNormalNote(note: string, taskId?: string, hostId?: string): void;
  runScenarioS26RemoteResolveEscalation(
    escalationId?: string,
    opts?: { pauseTask?: boolean },
    taskId?: string,
    hostId?: string,
  ): void;
  // S-27 Zero-Key Multimodal Design Pipeline controls & deterministic replay scenarios (`GAS-03`)
  setDesignGenerateLatencyMs(ms: number): void;
  setFailNextDesignGenerate(code: AppError['code'] | null): void;
  setDesignAdoptLatencyMs(ms: number): void;
  setFailNextDesignAdopt(code: AppError['code'] | null): void;
  seedManyDesignAssets(count: number, taskId?: string, hostId?: string): void;
  runScenarioS27Gas03FiveRoleCodexImageAdoptAgyPr(
    taskId?: string,
    hostId?: string,
    opts?: { seedScrollableTurns?: boolean },
  ): void;
  runScenarioS27CodexUnavailableFallbackLocalMockup(taskId?: string, hostId?: string): void;
  runScenarioS27DualDeviceAdoptRace(
    blake3Hex?: string,
    adopt?: boolean,
    taskId?: string,
    hostId?: string,
  ): void;
  // S-28 Host-Local Cron Automation & Zero-Avalanche Compensation (`M3 6/6`)
  setCronSaveLatencyMs(ms: number): void;
  setFailNextCronCommand(code: AppError['code'] | null): void;
  seedManyCronJobs(count: number, hostId?: string): void;
  simulateRemoteCronJobMutated(
    cronId: string,
    action: 'updated' | 'deleted',
    hostId?: string,
  ): void;
  runScenarioS28CronCrudPreviewAndManualTrial(hostId?: string): void;
  runScenarioS28MissedWindowCoalesceZeroAvalanche(opts?: {
    sleepHours?: number;
    hostId?: string;
  }): void;
  runScenarioS28M3MilestoneExitAudit(hostId?: string, taskId?: string): void;
  // S-29 Multi-Host Concurrent Pool, Unified Pending Inbox & Per-Task Mute (`M4 1/4`)
  setHostOfflineForHost(hostId: string, offline: boolean): void;
  setInboxDecisionLatencyMs(ms: number): void;
  setFailNextInboxCommand(code: AppError['code'] | null): void;
  simulateRemoteInboxItemResolved(itemId: string, decidedBy?: string): void;
  seedManyInboxItems(count: number, hostId?: string): void;
  runScenarioS29DualHostPoolZeroSplitBrain(opts?: { win11Offline?: boolean }): void;
  runScenarioS29UnifiedInboxCrossHostDecisionAndJump(): void;
  runScenarioS29TaskMuteAndDndSuppression(hostId?: string): void;
  // S-30 Cross-Host 7-Column Global Kanban, Global Quota Dashboard, ArchiveTask & Dirty-Protected Worktree GC (`M4 2/4`)
  setWorktreeGcScanLatencyMs(ms: number): void;
  setWorktreeGcExecuteLatencyMs(ms: number): void;
  setArchiveTaskLatencyMs(ms: number): void;
  setFailNextWorktreeGcScan(code: AppError['code'] | null): void;
  setFailNextWorktreeGcCommand(code: AppError['code'] | null): void;
  setFailNextArchiveCommand(code: AppError['code'] | null): void;
  markWorktreeDirtyToctou(hostId: string, taskId: string, reason?: string): void;
  seedManyKanbanTasks(count: number, status?: TaskDetail['status'], hostId?: string): void;
  runScenarioS30GlobalKanban7ColumnsAndQuotaOverview(opts?: { win11Offline?: boolean }): void;
  runScenarioS30ArchiveTaskAndReversibleFilter(): void;
  runScenarioS30WorktreeGcDirtyProtectionAndToctou(): void;
  // S-31 Cmd/Ctrl+K Global Command & Async FTS5 (<10ms) Palette + Desktop Vibrancy/Tray/Quick Approval (`M4 3/4`)
  setSearchGlobalLatencyMs(ms: number): void;
  setFailNextSearchGlobal(code: AppError['code'] | null): void;
  setSearchGlobalRemoteFallback(mode: 'none' | 'timeout' | 'disconnect'): void;
  getLastTrayBadgeState(): NativeTrayBadgeState | null;
  runScenarioS31CmdkFts5100kUnder10msAndJump(): void;
  runScenarioS31IosOfflinePartialSearch(): void;
  runScenarioS31DesktopVibrancyTrayAndQuickApproval(): void;
  // S-32 iOS LAN str0m WebRTC Direct Upgrade & Client-Local WebAuthn / Face ID Lock (`M4 4/4`)
  setLanProbeLatencyMs(ms: number): void;
  setLanDirectAvailable(available: boolean): void;
  transitionS32LanState(step: S32LanTransitionStep): void;
  runScenarioS32Str0mLanDirectUpgradeAnd5gFallback(): void;
  runScenarioS32WebauthnFaceIdLockAndDraftPreservation(): void;
  runScenarioS32M4MilestoneExitAudit(): void;
  // S-33 Host Security Posture Audit, Data-Dir Tighten & Full-Surface 4-Quadrant A11y (`M5 1/2`)
  setSecurityAuditLatencyMs(ms: number): void;
  setFailNextTightenWithChmod(fail: boolean): void;
  setFailNextSecurityAudit(fail: boolean): void;
  setSecurityDataDirTight(hostId: string, tight: boolean): void;
  simulateRemoteDeviceRevokedForSecurity(hostId?: string): void;
  runScenarioS33SecurityPostureWarnAndTighten(): void;
  runScenarioS33FullSurfaceA11yAndEscapeIsolation(): void;
  setV1ImportLatencyMs(ms: number): void;
  setCutoverTelemetryLatencyMs(ms: number): void;
  setNextV1PreviewError(code: 'V1_MANIFEST_NOT_FOUND' | 'V1_MANIFEST_INVALID' | null): void;
  setCutoverGateBlocked(hostId: string, blocked: boolean): void;
  setFailNextBurnInRefresh(fail: boolean): void;
  simulateRemoteCutoverSignOff(hostId?: string, note?: string): void;
  runScenarioS34V1ReadonlyImportAndGuardStrip(): void;
  runScenarioS34BurninTelemetryGas0104AndCutoverSignoff(): void;
  runScenarioS34FinalProjectExit34Of34(): void;
  // S-37 Tauri v2 Desktop local same-machine cc-daemon Tier-0 IPC attach scenarios
  setLocalDaemonScenario(
    mode: 'none' | 'ready' | 'unreachable' | 'slow',
    delayMs?: number,
  ): void;
  // S-42 System 1 + System 2 M7 Tier-3 E2E deterministic scenarios
  setOptimizerScenario(
    mode: 'ready' | 'empty' | 'approval' | 'gate_failed' | 'cooldown' | 'readonly_mutated',
  ): void;
  runScenarioS42SeedFullM7Suite(opts?: {
    emptyFeatureTree?: boolean;
    withSandboxApproval?: boolean;
    hostId?: string;
    projectId?: string;
  }): void;
  simulateRemoteOptimizationProposalSettled(
    runId: string,
    disposition: 'merged' | 'discarded',
    decidedBy?: string,
    hostId?: string,
  ): void;
}

interface PendingPairingState {
  sessionId: string;
  hostId: string;
  hostAlias: string;
  deviceAlias: string;
  clientForm: ClientForm;
  slotKey: string | null;
  token: string;
  sasCode: string;
  expiresAtMs: number;
}

const VALID_SHORT_CODE = '4K9M7P2X';
const EXPIRED_SHORT_CODE = 'EXPRD008';
const UNREACHABLE_SHORT_CODE = 'N0H0ST08';
const SLOW_SHORT_CODE = 'S10W5500';

const DEFAULT_HOST_ID = 'host-mac-studio-01';
const DEFAULT_HOST_ALIAS = 'MacBook-Pro-M4';
const WIN11_HOST_ID = 'host-win11-workstation-02';
const WIN11_HOST_ALIAS = 'Win11-Workstation';
const MAILBOX_QUOTA_BYTES = 8 * 1024 * 1024;
const MAILBOX_TTL_MS = 7 * 24 * 60 * 60 * 1000;

const CURRENT_PUBKEY = '7f3c91a4e2b850d6c4f18e920a5b73d16e4c82f09a13b5d74c8e0f126a9b3c41';
const SIBLING_PUBKEY = '4b82e6c019f73a5d8e2c40b17f6a93d25c0e84a71b39f2d68e4c1a057b9d2e14';
const THIRD_PUBKEY = '9c15d0a83e6274fb1a8c50e3d94b72f60e8a13c57b24d9f06a3e81c45d7b90f2';

function makeError(
  code: AppError['code'],
  summary: string,
  kind: string,
  label: string,
  hostId: string | null = DEFAULT_HOST_ALIAS,
): AppError {
  return {
    code,
    hostId,
    harness: null,
    summary,
    recovery: { kind, label },
  };
}

function delay(ms: number): Promise<void> {
  if (ms <= 0) return Promise.resolve();
  return new Promise((resolve) => {
    window.setTimeout(resolve, ms);
  });
}

function defaultClientsFor(currentAlias: string, currentForm: ClientForm): AuthorizedClientSummary[] {
  const now = Date.now();
  const siblingIsMobile = currentForm === 'desktop_native';
  return [
    {
      clientPubkeyHex: CURRENT_PUBKEY,
      x25519PubkeyHex: '1a'.repeat(32),
      deviceAlias:
        currentAlias || (siblingIsMobile ? 'Mac Studio · 主力桌面端' : 'iPhone 16 Pro · 主屏幕 PWA'),
      clientForm: currentForm,
      pairedAtMs: now - 15_000,
      revokedAtMs: null,
      isCurrentDevice: true,
    },
    {
      clientPubkeyHex: SIBLING_PUBKEY,
      x25519PubkeyHex: '2b'.repeat(32),
      deviceAlias: siblingIsMobile ? 'iPhone 16 Pro · 通勤 PWA' : 'Mac Studio · 桌面原生端',
      clientForm: siblingIsMobile ? 'mobile_pwa' : 'desktop_native',
      pairedAtMs: now - 86_400_000,
      revokedAtMs: null,
      isCurrentDevice: false,
    },
    {
      clientPubkeyHex: THIRD_PUBKEY,
      x25519PubkeyHex: '3c'.repeat(32),
      deviceAlias: 'iPad Pro · 评审端',
      clientForm: 'mobile_pwa',
      pairedAtMs: now - 3 * 86_400_000,
      revokedAtMs: null,
      isCurrentDevice: false,
    },
  ];
}

function detectInitialForm(): ClientForm {
  if (typeof window !== 'undefined' && typeof window.matchMedia === 'function') {
    if (window.matchMedia('(max-width: 767px), (pointer: coarse)').matches) {
      return 'mobile_pwa';
    }
  }
  return 'desktop_native';
}

function makeHealthyDoctorTools(): HostToolProbeItem[] {
  return [
    {
      tool: 'claude',
      installed: true,
      binaryPath: '/opt/homebrew/bin/claude',
      version: '2.1.40',
      authState: 'ready',
      installHint: null,
      authHint: null,
    },
    {
      tool: 'codex',
      installed: true,
      binaryPath: '/opt/homebrew/bin/codex',
      version: '0.171.0',
      authState: 'ready',
      installHint: null,
      authHint: null,
    },
    {
      tool: 'agy',
      installed: true,
      binaryPath: '/usr/local/bin/agy',
      version: '1.8.2',
      authState: 'ready',
      installHint: null,
      authHint: null,
    },
    {
      tool: 'droid',
      installed: true,
      binaryPath: '/Users/gordon/.local/bin/droid',
      version: '0.228.0',
      authState: 'ready',
      installHint: null,
      authHint: null,
    },
    {
      tool: 'git',
      installed: true,
      binaryPath: '/opt/homebrew/bin/git',
      version: '2.49.0',
      authState: 'not_applicable',
      installHint: null,
      authHint: null,
    },
    {
      tool: 'gh',
      installed: true,
      binaryPath: '/opt/homebrew/bin/gh',
      version: '2.67.0',
      authState: 'ready',
      installHint: null,
      authHint: null,
    },
  ];
}

function makePartialMissingDoctorTools(allHarnessesMissing = false): HostToolProbeItem[] {
  return [
    {
      tool: 'claude',
      installed: !allHarnessesMissing,
      binaryPath: allHarnessesMissing ? null : '/opt/homebrew/bin/claude',
      version: allHarnessesMissing ? null : '2.1.40',
      authState: allHarnessesMissing ? 'auth_required' : 'ready',
      installHint: allHarnessesMissing ? 'npm install -g @anthropic-ai/claude-code' : null,
      authHint: allHarnessesMissing ? 'claude login' : null,
    },
    {
      tool: 'codex',
      installed: false,
      binaryPath: null,
      version: null,
      authState: 'auth_required',
      installHint: 'npm install -g @openai/codex',
      authHint: 'codex login',
    },
    {
      tool: 'agy',
      installed: false,
      binaryPath: null,
      version: null,
      authState: 'auth_required',
      installHint: 'brew install --cask antigravity',
      authHint: 'agy login',
    },
    {
      tool: 'droid',
      installed: false,
      binaryPath: null,
      version: null,
      authState: 'auth_required',
      installHint: 'curl -fsSL https://app.factory.ai/cli | sh',
      authHint: 'droid login',
    },
    {
      tool: 'git',
      installed: true,
      binaryPath: '/opt/homebrew/bin/git',
      version: '2.49.0',
      authState: 'not_applicable',
      installHint: null,
      authHint: null,
    },
    {
      tool: 'gh',
      installed: true,
      binaryPath: '/opt/homebrew/bin/gh',
      version: '2.67.0',
      authState: 'auth_required',
      installHint: null,
      authHint: 'gh auth login',
    },
  ];
}

function makeDefaultDiscoveredModels(agyReady = true): HarnessModelDescriptor[] {
  const models: HarnessModelDescriptor[] = [
    {
      harness: 'claude',
      canonicalId: 'claude-sonnet-4-6',
      displayName: 'Claude Sonnet 4.6',
      aliases: ['sonnet', 'claude-sonnet'],
      supportedEfforts: ['low', 'medium', 'high', 'max'],
      supportsImages: true,
    },
    {
      harness: 'claude',
      canonicalId: 'claude-opus-4-6',
      displayName: 'Claude Opus 4.6',
      aliases: ['opus', 'claude-opus'],
      supportedEfforts: ['low', 'medium', 'high', 'max'],
      supportsImages: true,
    },
    {
      harness: 'claude',
      canonicalId: 'claude-opus-5-5',
      displayName: 'Claude Opus 5.5',
      aliases: ['claude-opus-5'],
      supportedEfforts: ['low', 'medium', 'high', 'max'],
      supportsImages: true,
    },
    {
      harness: 'codex',
      canonicalId: 'gpt-6.2-sol',
      displayName: 'GPT-6.2 Sol',
      aliases: ['gpt-6-2-sol', 'sol'],
      supportedEfforts: ['low', 'medium', 'high', 'xhigh'],
      supportsImages: true,
    },
    {
      harness: 'codex',
      canonicalId: 'gpt-5.4',
      displayName: 'GPT-5.4',
      aliases: ['gpt-5-4'],
      supportedEfforts: ['low', 'medium', 'high', 'xhigh'],
      supportsImages: true,
    },
    {
      harness: 'codex',
      canonicalId: 'o3',
      displayName: 'o3',
      aliases: ['openai-o3'],
      supportedEfforts: ['low', 'medium', 'high'],
      supportsImages: true,
    },
    {
      harness: 'droid',
      canonicalId: 'claude-opus-5-5',
      displayName: 'Opus 5.5',
      aliases: ['claude-opus'],
      supportedEfforts: ['low', 'medium', 'high', 'xhigh', 'max'],
      supportsImages: true,
    },
    {
      harness: 'droid',
      canonicalId: 'gpt-5.6-sol',
      displayName: 'GPT-5.6 Sol',
      aliases: ['gpt-5-6-sol'],
      supportedEfforts: ['low', 'medium', 'high', 'xhigh', 'max'],
      supportsImages: true,
    },
    {
      harness: 'droid',
      canonicalId: 'claude-sonnet-4-6',
      displayName: 'Sonnet 4.6',
      aliases: ['sonnet-4.6'],
      supportedEfforts: ['low', 'medium', 'high', 'max'],
      supportsImages: true,
    },
    {
      harness: 'droid',
      canonicalId: 'gemini-3.1-pro-preview',
      displayName: 'Gemini 3.1 Pro',
      aliases: ['gemini-3.1-pro'],
      supportedEfforts: ['low', 'medium', 'high'],
      supportsImages: true,
    },
  ];
  if (agyReady) {
    models.push(
      {
        harness: 'agy',
        canonicalId: 'claude-opus-4-6',
        displayName: 'Antigravity · Claude Opus 4.6',
        aliases: ['opus', 'claude-4.6-opus'],
        supportedEfforts: ['low', 'medium', 'high', 'xhigh', 'max'],
        supportsImages: true,
      },
      {
        harness: 'agy',
        canonicalId: 'claude-opus-5-5-high',
        displayName: 'Antigravity · Claude Opus 5.5 High',
        aliases: ['claude-opus-5'],
        supportedEfforts: ['low', 'medium', 'high', 'xhigh', 'max'],
        supportsImages: true,
      },
      {
        harness: 'agy',
        canonicalId: 'gemini-4-carbon',
        displayName: 'Antigravity · Gemini 4 Carbon',
        aliases: ['gemini-carbon'],
        supportedEfforts: ['low', 'medium', 'high', 'xhigh'],
        supportsImages: true,
      },
      {
        harness: 'agy',
        canonicalId: 'gemini-2.5-pro',
        displayName: 'Antigravity · Gemini 2.5 Pro',
        aliases: ['gemini-pro'],
        supportedEfforts: ['low', 'medium', 'high', 'xhigh', 'max'],
        supportsImages: true,
      },
      {
        harness: 'agy',
        canonicalId: 'gemini-2.5-flash',
        displayName: 'Antigravity · Gemini 2.5 Flash',
        aliases: ['gemini-flash'],
        supportedEfforts: ['low', 'medium', 'high'],
        supportsImages: true,
      },
    );
  }
  return models;
}

function makeDefaultChannels(): HarnessChannelDescriptor[] {
  return (['claude', 'codex', 'agy', 'droid'] as const).map((harness) => ({
    harness,
    channelId: 'default',
    displayName: '默认订阅 (default)',
    isDefault: true,
  }));
}

function makeDefaultEffectiveSettings(hostId: string): EffectiveSettings {
  return {
    hostId,
    defaultTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
    permissionLevel: 'supervised',
    disposalPolicy: 'create_pr',
    relayUrl: 'wss://relay.cc-agent.local/ws/e2ee',
    managedCloneRoot: '~/.cc-agent-rs/repos',
    dndStartHhmm: '23:00',
    dndEndHhmm: '08:00',
    dndTimezone: 'Asia/Shanghai',
    equivalenceGroups: cloneBuiltinEquivalenceGroups(),
    quotaWarningPct: DEFAULT_QUOTA_WARNING_PCT,
  };
}

function makeHealthySnapshot(
  hostId: string,
  hostAlias: string,
  routeTier: RouteTier = 'tier0_ipc',
  rttUs: number | null = 100,
): HostConnectionSnapshot {
  return {
    hostId,
    hostAlias,
    phase: routeTier === 'offline' ? 'offline' : 'ready',
    routeTier,
    rttUs,
    clientProtocolMajor: 2,
    clientProtocolMinor: 0,
    capabilities: {
      protocolMajor: 2,
      protocolMinor: 0,
      supportsTurnRollback: true,
      supportsRemoteClone: true,
      supportsRmcpTeam: true,
      supportsStr0mLan: true,
    },
    relayReachable: true,
    offlineQueuedCount: 0,
    offlineUsedBytes: 0,
    offlineQuotaBytes: MAILBOX_QUOTA_BYTES,
    lastEventSeq: 48,
    statusError: null,
  };
}

/**
 * Deterministic `PlaywrightFixtureBridge` for `S-04` + `S-05` (`CS-11`).
 * Tree-shaken to 0 bytes in production builds (`!import.meta.env.DEV && VITE_CC_LAB !== '1'`).
 */
export function createFixtureBridge(): ClientBridge {
  let hosts: HostSummary[] = [];
  const clientsByHost = new Map<string, AuthorizedClientSummary[]>();
  const snapshotsByHost = new Map<string, HostConnectionSnapshot>();
  const queueByHost = new Map<string, OfflineQueueItem[]>();
  const doctorByHost = new Map<string, HostDoctorReport>();
  const securityPostureByHost = new Map<string, SecurityPostureReport>();
  const revokedDeviceCountByHost = new Map<string, number>();
  const burnInReportByHost = new Map<string, BurnInCutoverReport>();
  const burnInBlockedByHost = new Map<string, boolean>();
  const burnInSignOffByHost = new Map<
    string,
    { signedOffAtMs: number; note: string | null }
  >();
  const selfEvolutionByHost = new Map<string, SelfEvolutionSnapshotDto>();
  const learningRevisionsByHostItem = new Map<string, LearningRevisionDto[]>();
  const optimizationByHostProject = new Map<string, OptimizationConsoleSnapshotDto>();
  const optimizationRunProjectByHostRun = new Map<string, string>();
  const optimizationDiffByHostRun = new Map<string, OptimizationDiffResultDto>();
  let optimizerScenarioMode:
    | 'ready'
    | 'empty'
    | 'approval'
    | 'gate_failed'
    | 'cooldown'
    | 'readonly_mutated' = (() => {
    if (typeof window === 'undefined') return 'ready';
    const raw = new URLSearchParams(window.location.search).get('opt_state');
    if (
      raw === 'empty' ||
      raw === 'approval' ||
      raw === 'gate_failed' ||
      raw === 'cooldown' ||
      raw === 'readonly_mutated'
    ) {
      return raw;
    }
    return 'ready';
  })();
  let optFindingCounter = 10;
  let optRunCounter = 10;

  const buildFixtureThreeLevelFeatureTree = (
    projectId: string,
    now: number,
  ): ProjectFeatureNodeDto[] => {
    const mk = (
      nodeKey: string,
      parentKey: string | null,
      level: number,
      title: string,
      summary: string,
      surfaceKind: ProjectFeatureNodeDto['surfaceKind'],
      allowedPaths: string[],
      microSpecs: FeatureMicroSpecCardDto[],
      extras?: Partial<ProjectFeatureNodeDto>,
    ): ProjectFeatureNodeDto => ({
      projectId,
      nodeKey,
      parentKey,
      level,
      title,
      summary,
      surfaceKind,
      allowedPaths,
      microSpecs,
      coverageRuns: 0,
      consecutiveLocalPatches: 0,
      consecutiveGateFailures: 0,
      failureBlacklist: [],
      healthyCooldownUntilMs: null,
      failureCooldownUntilMs: null,
      lastRunAtMs: null,
      updatedAtMs: now,
      ...extras,
    });
    return [
      mk(
        'l1-transport-runtime',
        null,
        1,
        '零知识通信与宿主运行时',
        'L0 协议单源、ChaCha20-Poly1305 加密通道、四级路由与宿主机隔离守护。',
        'host_runtime',
        ['crates/cc-protocol/', 'crates/cc-transport/', 'crates/cc-daemon/'],
        [],
      ),
      mk(
        'l2-four-tier-transport',
        'l1-transport-runtime',
        2,
        '四级自愈传输与离线密文信箱',
        'Tier-0 IPC / iroh QUIC / str0m LAN / 盲中继 WSS 与离线撤回闭环。',
        'host_runtime',
        ['crates/cc-transport/src/', 'apps/client/src/bridge/'],
        [
          {
            cardId: 'spec-l3-lan-probe',
            l3NodeKey: 'l3-lan-probe',
            title: 'LAN 直连探测与 5G 回退',
            surfaceKind: 'host_runtime',
            allowedPaths: ['crates/cc-transport/src/router.rs'],
            neighborInvariants: ['严禁中断活跃 WSS 传输（Make-Before-Break）'],
            fastVerifyCommands: ['cargo test -p cc-transport --lib'],
          },
          {
            cardId: 'spec-l3-mailbox-revoke',
            l3NodeKey: 'l3-mailbox-revoke',
            title: '离线密文信箱 Ed25519 撤回',
            surfaceKind: 'host_runtime',
            allowedPaths: ['crates/cc-transport/src/mailbox.rs'],
            neighborInvariants: ['8 MiB 体积与 72h TTL 不可放宽'],
            fastVerifyCommands: ['cargo test -p cc-transport --lib'],
          },
        ],
      ),
      mk(
        'l3-lan-probe',
        'l2-four-tier-transport',
        3,
        'LAN 直连探测与 5G 回退',
        '1,500 ms 硬预算内完成局域网直连探测与无感切换。',
        'host_runtime',
        ['crates/cc-transport/src/router.rs'],
        [],
        { coverageRuns: 0 },
      ),
      mk(
        'l3-mailbox-revoke',
        'l2-four-tier-transport',
        3,
        '离线密文信箱 Ed25519 撤回',
        '离线密文指令撤回与跨机已消费平滑提示。',
        'host_runtime',
        ['crates/cc-transport/src/mailbox.rs'],
        [],
        {
          coverageRuns: 2,
          healthyCooldownUntilMs: now + 18 * 3_600_000,
          lastRunAtMs: now - 6 * 3_600_000,
        },
      ),
      mk(
        'l1-engine-memory',
        null,
        1,
        '自进化记忆与编排状态机',
        'System 1 14 槽微记忆核、3 层洗炼轮转与 System 2 六角色四门禁流水线。',
        'backend_state',
        ['crates/cc-db/', 'crates/cc-engine/'],
        [],
      ),
      mk(
        'l2-optimizer-pipeline',
        'l1-engine-memory',
        2,
        '单沙箱六角色流水线与四重门禁',
        'BLAKE3 只读防篡改、增量 hunk 复审与四重确定性门禁验证器。',
        'backend_state',
        ['crates/cc-engine/src/optimizer_pipeline.rs', 'crates/cc-engine/src/optimizer_gates.rs'],
        [
          {
            cardId: 'spec-l3-four-gates',
            l3NodeKey: 'l3-four-gates',
            title: '四重门禁与防死锁快速验证',
            surfaceKind: 'backend_state',
            allowedPaths: ['crates/cc-engine/src/optimizer_gates.rs'],
            neighborInvariants: ['Gate 2 严禁放行敏感密钥前缀与危险命令'],
            fastVerifyCommands: ['cargo test -p cc-engine --test s41_six_role_pipeline_and_gates'],
          },
          {
            cardId: 'spec-l3-diff-three-tier',
            l3NodeKey: 'l3-diff-three-tier',
            title: '三级离线 Diff 回看与缓存回填',
            surfaceKind: 'backend_state',
            allowedPaths: ['crates/cc-engine/src/optimizer_pipeline.rs'],
            neighborInvariants: ['脱敏快照上限 <= 256 KiB 且先脱敏后截断'],
            fastVerifyCommands: ['cargo test -p cc-engine --test s41_six_role_pipeline_and_gates'],
          },
        ],
      ),
      mk(
        'l3-four-gates',
        'l2-optimizer-pipeline',
        3,
        '四重门禁与防死锁快速验证',
        '白名单、安全扫描、变更体积上限与确定性快检闭环。',
        'backend_state',
        ['crates/cc-engine/src/optimizer_gates.rs'],
        [],
        { coverageRuns: 1, lastRunAtMs: now - 30 * 3_600_000 },
      ),
      mk(
        'l3-diff-three-tier',
        'l2-optimizer-pipeline',
        3,
        '三级离线 Diff 回看与缓存回填',
        'Tier 1 实时 Worktree → Tier 2 离线快照 → Tier 3 合并提交回填。',
        'backend_state',
        ['crates/cc-engine/src/optimizer_pipeline.rs'],
        [],
        { coverageRuns: 1, lastRunAtMs: now - 48 * 3_600_000 },
      ),
      mk(
        'l1-dual-viewport-ui',
        null,
        1,
        '双端控制台与交互体验',
        '桌面 Tauri 1440×900 与 iOS PWA 390×844 受控设计原语与零空壳闭环。',
        'ui_ux',
        ['apps/client/src/features/', 'apps/client/src/design-system/'],
        [],
      ),
      mk(
        'l2-self-evolution-and-inbox',
        'l1-dual-viewport-ui',
        2,
        '自优化控制台与统一收件箱合入提案',
        'System 2 控制台、三级 Diff 回看、内联审批与跨机收件箱 Arm-to-Confirm。',
        'ui_ux',
        ['apps/client/src/features/optimizer/', 'apps/client/src/features/inbox/'],
        [
          {
            cardId: 'spec-l3-inbox-merge-card',
            l3NodeKey: 'l3-inbox-merge-card',
            title: '统一收件箱合入提案与多端竞态',
            surfaceKind: 'ui_ux',
            allowedPaths: [
              'apps/client/src/features/inbox/UnifiedInboxOverlay.tsx',
              'apps/client/src/features/optimizer/ProjectOptimizationOverlay.tsx',
            ],
            neighborInvariants: [
              'iOS 端主按钮 >= 48px（丢弃居左、批准合入居右）',
              '多端竞态平滑降级零红框报错',
            ],
            fastVerifyCommands: [
              'node apps/client/scripts/check-ui-standards.mjs',
              'npm --prefix apps/client run typecheck',
            ],
          },
        ],
      ),
      mk(
        'l3-inbox-merge-card',
        'l2-self-evolution-and-inbox',
        3,
        '统一收件箱合入提案与多端竞态',
        'review_ready 提案置顶聚合、三级 Diff 内联展开与多端平滑结项。',
        'ui_ux',
        ['apps/client/src/features/inbox/UnifiedInboxOverlay.tsx'],
        [],
        { coverageRuns: 0 },
      ),
    ];
  };

  const computeFixtureFoundationBridge = (
    hostId: string,
    projectId: string,
  ): FoundationBridgeSummaryDto => {
    const se = ensureFixtureSelfEvolution(hostId);
    let globalPersonaCount = 0;
    let expressionDefectCount = 0;
    let guardrailCount = 0;
    let projectRuleCount = 0;
    const topGuardrailHints: string[] = [];
    for (const item of se.items) {
      if (item.scope !== 'global' && item.projectId !== projectId) continue;
      if (item.category === 'persona_style') globalPersonaCount += 1;
      else if (item.category === 'expression_defect') expressionDefectCount += 1;
      else if (item.category === 'defect_guardrail') {
        guardrailCount += 1;
        if (topGuardrailHints.length < 4) topGuardrailHints.push(item.title);
      } else if (item.category === 'project_rule' || item.category === 'project_skill') {
        projectRuleCount += 1;
        if (topGuardrailHints.length < 4) topGuardrailHints.push(item.title);
      }
    }
    const projectFrictionWeight = se.recentEpisodes
      .filter((ep) => ep.projectId === projectId || ep.projectId === null)
      .reduce((sum, ep) => sum + ep.weight, 0);
    return {
      globalPersonaCount: Math.max(globalPersonaCount, 2),
      expressionDefectCount: Math.max(expressionDefectCount, 1),
      guardrailCount: Math.max(guardrailCount, 2),
      projectRuleCount: Math.max(projectRuleCount, 1),
      projectFrictionWeight: Math.max(projectFrictionWeight, 7),
      topGuardrailHints:
        topGuardrailHints.length > 0
          ? topGuardrailHints
          : [
              '严禁在生产构建产物泄露 fixture 调试标识',
              '所有受控按钮在 iOS 视口保持 >= 44px 触控热区',
            ],
    };
  };

  const computeFixtureNextCandidate = (
    nodes: ProjectFeatureNodeDto[],
    foundationBridge: FoundationBridgeSummaryDto,
    now: number,
  ): ScheduleSelectionDto | null => {
    const eligible = nodes
      .filter(
        (n) =>
          n.level === 3 &&
          !(n.healthyCooldownUntilMs && n.healthyCooldownUntilMs > now) &&
          !(n.failureCooldownUntilMs && n.failureCooldownUntilMs > now),
      )
      .sort(
        (a, b) => a.coverageRuns - b.coverageRuns || (a.lastRunAtMs ?? 0) - (b.lastRunAtMs ?? 0),
      );
    const best = eligible[0];
    if (!best) return null;
    return {
      projectId: best.projectId,
      nodeKey: best.nodeKey,
      surfaceKind: best.surfaceKind,
      baselineState: 'synced',
      baseCommitSha: 'aca0b0ee79f8',
      archConsolidation: best.consecutiveLocalPatches >= 3,
      score: Math.round((100 / (best.coverageRuns + 1)) * 10) / 10,
      rationale: `冷区优先：${best.title}（历史覆盖 ${best.coverageRuns} 次，System 1 摩擦权重 ${foundationBridge.projectFrictionWeight}）`,
      claimedFindingIds: [],
      failureBlacklist: [...best.failureBlacklist],
      foundationBridge,
    };
  };

  const makeAllGreenFourGates = (): FourGateEvaluationDto => ({
    allPassed: true,
    productionFilesChanged: 2,
    testFilesChanged: 1,
    frontendProdFilesChanged: 2,
    netProdLoc: 49,
    totalChangedLoc: 131,
    checks: [
      {
        gateNo: 1,
        gateName: 'Gate 1 · 路径白名单与敏感文件',
        passed: true,
        detail: '全部修改路径严格位于 L3 切片白名单内（2 个文件）',
      },
      {
        gateNo: 2,
        gateName: 'Gate 2 · 零密钥与安全护栏',
        passed: true,
        detail: '零密钥前缀、零危险命令与零越权路径',
      },
      {
        gateNo: 3,
        gateName: 'Gate 3 · 变更体积与架构收敛上限',
        passed: true,
        detail: '生产代码净变更 +49 行（<= 300 行红线），测试代码免计入上限',
      },
      {
        gateNo: 4,
        gateName: 'Gate 4 · 确定性快速验证',
        passed: true,
        detail: 'check-ui-standards (0 违规) & typecheck & Vitest 全部绿灯（2.4s）',
      },
    ],
    rootCauseExcerpt: null,
  });

  const makeSixRoleGreenReceipts = (now: number): OptimizationRunDto['roleReceipts'] => [
    {
      role: 'scanner',
      status: 'passed',
      triple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'medium' },
      tierUsed: 1,
      reworkRound: 0,
      incrementalHunksOnly: false,
      blake3Before: 'b3a100001111',
      blake3After: 'b3a100001111',
      outputBytes: 1840,
      summary: '只读全量扫描完成（BLAKE3 一致），认领 1 条高优问题池条目',
      startedAtMs: now - 16_420,
      completedAtMs: now - 15_000,
    },
    {
      role: 'architect',
      status: 'passed',
      triple: { harness: 'claude', modelId: 'claude-opus-4-6', effort: 'high' },
      tierUsed: 1,
      reworkRound: 0,
      incrementalHunksOnly: false,
      blake3Before: 'b3a100001111',
      blake3After: 'b3a100001111',
      outputBytes: 2120,
      summary: '已锁定 2 个受控生产文件修改白名单（<= 4 文件红线）',
      startedAtMs: now - 14_850,
      completedAtMs: now - 13_000,
    },
    {
      role: 'implementer',
      status: 'passed',
      triple: { harness: 'codex', modelId: 'gpt-5.4', effort: 'high' },
      tierUsed: 1,
      reworkRound: 0,
      incrementalHunksOnly: false,
      blake3Before: 'b3a100001111',
      blake3After: 'b3a299998888',
      outputBytes: 4210,
      summary: '在隔离 Worktree 内实现多端竞态平滑收敛与 Diff 滚动保活',
      startedAtMs: now - 13_010,
      completedAtMs: now - 8_800,
    },
    {
      role: 'reviewer',
      status: 'passed',
      triple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
      tierUsed: 1,
      reworkRound: 0,
      incrementalHunksOnly: false,
      blake3Before: 'b3a299998888',
      blake3After: 'b3a299998888',
      outputBytes: 1640,
      summary: '只读审阅通过（BLAKE3 一致），零编码规范与交互边界违例',
      startedAtMs: now - 8_740,
      completedAtMs: now - 7_100,
    },
    {
      role: 'tester',
      status: 'passed',
      triple: { harness: 'codex', modelId: 'gpt-5.4', effort: 'medium' },
      tierUsed: 1,
      reworkRound: 0,
      incrementalHunksOnly: false,
      blake3Before: 'b3a299998888',
      blake3After: 'b3a377776666',
      outputBytes: 2980,
      summary: '补齐边界回归单测，四重门禁确定性快检 100% 绿灯',
      startedAtMs: now - 7_080,
      completedAtMs: now - 4_100,
    },
    {
      role: 'evolver',
      status: 'passed',
      triple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'medium' },
      tierUsed: 1,
      reworkRound: 0,
      incrementalHunksOnly: false,
      blake3Before: 'b3a377776666',
      blake3After: 'b3a377776666',
      outputBytes: 920,
      summary: '已将验证通过的防呆经验回写 System 1 个人自进化记忆底座',
      startedAtMs: now - 4_020,
      completedAtMs: now - 3_100,
    },
  ];

  const ensureFixtureOptimizationSnapshot = (
    hostId: string,
    projectId: string,
  ): OptimizationConsoleSnapshotDto => {
    const key = `${hostId}:${projectId}`;
    const existing = optimizationByHostProject.get(key);
    if (existing) {
      return {
        ...existing,
        foundationBridge: computeFixtureFoundationBridge(hostId, projectId),
      };
    }
    const now = Date.now();
    const foundationBridge = computeFixtureFoundationBridge(hostId, projectId);
    const hostProjects = projectsByHost.get(hostId) ?? [];
    const isSecondaryProject =
      hostProjects.length > 1 && hostProjects[0]?.projectId !== projectId;
    const startEmpty = optimizerScenarioMode === 'empty' || isSecondaryProject;

    const featureNodes = startEmpty ? [] : buildFixtureThreeLevelFeatureTree(projectId, now);
    const findings: OptimizationFindingDto[] = startEmpty
      ? []
      : [
          {
            findingId: `find-${projectId}-01`,
            projectId,
            nodeKey: 'l3-inbox-merge-card',
            filePath: 'apps/client/src/features/inbox/UnifiedInboxOverlay.tsx',
            fingerprint: 'fp-inbox-race-01',
            severity: 'high',
            source: 'broad_scan',
            title: '多端同时审阅 review_ready 提案时应平滑切换为只读已处置态',
            evidence: '桌面端与 iPhone 并发打开收件箱时，对端已合入的提案不应触发红框错误',
            status: 'claimed',
            claimedByRunId: `opt-run-${projectId}-review`,
            attemptCount: 1,
            createdAtMs: now - 3_600_000,
            updatedAtMs: now - 120_000,
          },
          {
            findingId: `find-${projectId}-02`,
            projectId,
            nodeKey: 'l3-lan-probe',
            filePath: 'crates/cc-transport/src/router.rs',
            fingerprint: 'fp-lan-probe-02',
            severity: 'medium',
            source: 'user_feedback',
            title: 'Wi-Fi 切 5G 瞬间 LAN 探测超时后增加退避抖动',
            evidence: '用户 /feedback：切出公司 Wi-Fi 瞬间偶发 1 次多余局域网探针日志',
            status: 'open',
            claimedByRunId: null,
            attemptCount: 0,
            createdAtMs: now - 7_200_000,
            updatedAtMs: now - 7_200_000,
          },
          {
            findingId: `find-${projectId}-03`,
            projectId,
            nodeKey: 'l3-four-gates',
            filePath: 'crates/cc-engine/src/optimizer_gates.rs',
            fingerprint: 'fp-gate-03',
            severity: 'low',
            source: 'broad_scan',
            title: 'Gate 3 测试代码免计入上限并保留 3 倍总变更硬顶',
            evidence: '已合并提交 84e451e9，测试覆盖率与安全边界通过验收',
            status: 'resolved',
            claimedByRunId: null,
            attemptCount: 1,
            createdAtMs: now - 86_400_000,
            updatedAtMs: now - 43_200_000,
          },
          {
            findingId: `find-${projectId}-04`,
            projectId,
            nodeKey: 'l3-diff-three-tier',
            filePath: 'crates/cc-engine/src/optimizer_pipeline.rs',
            fingerprint: 'fp-poison-04',
            severity: 'high',
            source: 'deferred_orthogonal',
            title: '外部二进制大文件差异对比导致超时（已 3 次失败隔离）',
            evidence: 'attempt_count=3 已自动移入毒丸隔离态，防止阻塞后续冷区调度',
            status: 'skipped_poison_pill',
            claimedByRunId: null,
            attemptCount: 3,
            createdAtMs: now - 172_800_000,
            updatedAtMs: now - 86_400_000,
          },
        ];

    const reviewRunId = `opt-run-${projectId}-review`;
    const mergedRunId = `opt-run-${projectId}-merged`;
    const autoMergedRunId = `opt-run-${projectId}-backfill`;
    const recentRuns: OptimizationRunDto[] = startEmpty
      ? []
      : [
          {
            runId: reviewRunId,
            projectId,
            nodeKey: 'l3-inbox-merge-card',
            parentL2Key: 'l2-self-evolution-and-inbox',
            parentL1Key: 'l1-dual-viewport-ui',
            surfaceKind: 'ui_ux',
            archConsolidation: false,
            baselineState: 'synced',
            baseCommitSha: 'aca0b0ee79f8',
            worktreeBranch: 'opt/s42-inbox-merge-card',
            disposition: 'review_ready',
            currentRole: null,
            reworkRound: 0,
            claimedFindingIds: [`find-${projectId}-01`],
            touchedPaths: [
              'apps/client/src/features/inbox/UnifiedInboxOverlay.tsx',
              'apps/client/src/features/inbox/Inbox.css',
            ],
            roleReceipts: makeSixRoleGreenReceipts(now),
            gateEvaluation: makeAllGreenFourGates(),
            hasDiffSnapshot: true,
            mergeCommitSha: null,
            pendingApprovalId: null,
            rootCauseExcerpt: null,
            errorCode: null,
            lastHeartbeatMs: now - 3_000,
            startedAtMs: now - 25_000,
            completedAtMs: now - 3_000,
          },
          {
            runId: mergedRunId,
            projectId,
            nodeKey: 'l3-four-gates',
            parentL2Key: 'l2-optimizer-pipeline',
            parentL1Key: 'l1-engine-memory',
            surfaceKind: 'backend_state',
            archConsolidation: false,
            baselineState: 'fast_forwarded',
            baseCommitSha: '045f0a112bc0',
            worktreeBranch: 'opt/s41-four-gates',
            disposition: 'merged',
            currentRole: null,
            reworkRound: 1,
            claimedFindingIds: [`find-${projectId}-03`],
            touchedPaths: ['crates/cc-engine/src/optimizer_gates.rs'],
            roleReceipts: makeSixRoleGreenReceipts(now - 43_200_000),
            gateEvaluation: makeAllGreenFourGates(),
            hasDiffSnapshot: true,
            mergeCommitSha: 'aca0b0ee79f8',
            pendingApprovalId: null,
            rootCauseExcerpt: null,
            errorCode: null,
            lastHeartbeatMs: now - 43_200_000,
            startedAtMs: now - 43_240_000,
            completedAtMs: now - 43_200_000,
          },
          {
            runId: autoMergedRunId,
            projectId,
            nodeKey: 'l3-diff-three-tier',
            parentL2Key: 'l2-optimizer-pipeline',
            parentL1Key: 'l1-engine-memory',
            surfaceKind: 'backend_state',
            archConsolidation: false,
            baselineState: 'synced',
            baseCommitSha: '370429b8a102',
            worktreeBranch: 'opt/s41-diff-three-tier',
            disposition: 'auto_merged',
            currentRole: null,
            reworkRound: 0,
            claimedFindingIds: [],
            touchedPaths: ['crates/cc-engine/src/optimizer_pipeline.rs'],
            roleReceipts: makeSixRoleGreenReceipts(now - 90_000_000),
            gateEvaluation: makeAllGreenFourGates(),
            hasDiffSnapshot: false,
            mergeCommitSha: '045f0a112bc0',
            pendingApprovalId: null,
            rootCauseExcerpt: null,
            errorCode: null,
            lastHeartbeatMs: now - 90_000_000,
            startedAtMs: now - 90_030_000,
            completedAtMs: now - 90_000_000,
          },
        ];

    if (!startEmpty) {
      optimizationRunProjectByHostRun.set(`${hostId}:${reviewRunId}`, projectId);
      optimizationRunProjectByHostRun.set(`${hostId}:${mergedRunId}`, projectId);
      optimizationRunProjectByHostRun.set(`${hostId}:${autoMergedRunId}`, projectId);

      const tier1Diff = [
        'diff --git a/apps/client/src/features/inbox/UnifiedInboxOverlay.tsx b/apps/client/src/features/inbox/UnifiedInboxOverlay.tsx',
        '--- a/apps/client/src/features/inbox/UnifiedInboxOverlay.tsx',
        '+++ b/apps/client/src/features/inbox/UnifiedInboxOverlay.tsx',
        '@@ -118,6 +118,14 @@ export function UnifiedInboxOverlay({',
        '+  // Smoothly settle remotely merged/discarded proposals with zero ErrorBanner',
        '+  const renderSettledProposalBanner = (status: "merged" | "discarded", actor: string) => (',
        '+    <div className="cc-inbox-proposal-settled" role="status">',
        '+      {status === "merged" ? `已由 ${actor} 批准合入` : `已由 ${actor} 丢弃提案`}',
        '+    </div>',
        '+  );',
        '   const [hostFilter, setHostFilter] = useState<string>("all");',
        '-  const legacyRaceError = true;',
      ].join('\n');
      optimizationDiffByHostRun.set(`${hostId}:${reviewRunId}`, {
        runId: reviewRunId,
        projectId,
        tier: 'live_worktree',
        truncated: false,
        byteLen: new TextEncoder().encode(tier1Diff).length,
        unifiedDiff: tier1Diff,
      });

      const tier2Diff = [
        'diff --git a/crates/cc-engine/src/optimizer_gates.rs b/crates/cc-engine/src/optimizer_gates.rs',
        '--- a/crates/cc-engine/src/optimizer_gates.rs',
        '+++ b/crates/cc-engine/src/optimizer_gates.rs',
        '@@ -214,4 +214,9 @@ pub fn evaluate_four_gates(',
        '+    // Exempt test LoC from 300-line prod limit while keeping 3x total ceiling',
        '+    let total_cap = max_prod_lines.saturating_mul(3);',
        '+    let volume_ok = prod_delta <= max_prod_lines && total_delta <= total_cap;',
        '     GateResult { passed: volume_ok }',
      ].join('\n');
      optimizationDiffByHostRun.set(`${hostId}:${mergedRunId}`, {
        runId: mergedRunId,
        projectId,
        tier: 'offline_snapshot',
        truncated: false,
        byteLen: new TextEncoder().encode(tier2Diff).length,
        unifiedDiff: tier2Diff,
      });

      const tier3Diff = [
        'commit 045f0a112bc0 (Tier 3 合并提交回填)',
        'diff --git a/crates/cc-engine/src/optimizer_pipeline.rs b/crates/cc-engine/src/optimizer_pipeline.rs',
        '--- a/crates/cc-engine/src/optimizer_pipeline.rs',
        '+++ b/crates/cc-engine/src/optimizer_pipeline.rs',
        '@@ -2380,4 +2380,8 @@ pub async fn get_optimization_diff(',
        '+    // Backfill SQLite diff_snapshot after first-parent merge commit lookup',
        '+    let _ = store.backfill_optimization_run_diff_snapshot(&run.run_id, unified_diff.clone()).await;',
        '     Ok(OptimizationDiffResultDto { tier: OptimizationDiffTier::MergeCommitBackfill, .. })',
      ].join('\n');
      optimizationDiffByHostRun.set(`${hostId}:${autoMergedRunId}`, {
        runId: autoMergedRunId,
        projectId,
        tier: 'merge_commit_backfill',
        truncated: false,
        byteLen: new TextEncoder().encode(tier3Diff).length,
        unifiedDiff: tier3Diff,
      });
    }

    const snap: OptimizationConsoleSnapshotDto = {
      projectId,
      config: {
        projectId,
        enabled: true,
        cronExpr: '0 3 * * *',
        autoMergeLowRisk: false,
        healthyCooldownHours: 24,
        failureCooldownHours: 18,
        maxReworkRounds: 2,
        roleOverrides: [
          {
            role: 'architect',
            triple: { harness: 'claude', modelId: 'claude-opus-4-6', effort: 'high' },
          },
          {
            role: 'implementer',
            triple: { harness: 'codex', modelId: 'gpt-5.4', effort: 'high' },
          },
        ],
        fallbackTriples: [{ harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'medium' }],
        allowHostSparePool: true,
        updatedAtMs: now,
      },
      foundationBridge,
      featureNodes,
      findings,
      recentRuns,
      nextCandidate: computeFixtureNextCandidate(featureNodes, foundationBridge, now),
      runInFlight: false,
    };
    optimizationByHostProject.set(key, snap);
    return snap;
  };

  const computeFixtureTurn1Bundle = (items: LearningItemDto[]) => {
    const sorted = [...items]
      .filter((it) => it.mountTier === 'core_turn1')
      .sort((a, b) => b.bayesianUtility - a.bayesianUtility || b.updatedAtMs - a.updatedAtMs);
    const mounted: LearningItemDto[] = [];
    let persona = 0;
    let expr = 0;
    let guardrail = 0;
    let chars = 52;
    for (const it of sorted) {
      if (persona + expr + guardrail >= 14) break;
      const add = it.title.length + it.content.length + 16;
      if (chars + add > 3200) continue;
      if (it.category === 'persona_style' && persona < 4) {
        persona += 1;
        chars += add;
        mounted.push(it);
      } else if (it.category === 'expression_defect' && expr < 5) {
        expr += 1;
        chars += add;
        mounted.push(it);
      } else if (it.category === 'defect_guardrail' && guardrail < 5) {
        guardrail += 1;
        chars += add;
        mounted.push(it);
      }
    }
    return {
      mountedItems: mounted,
      personaSlotsUsed: persona,
      expressionSlotsUsed: expr,
      guardrailSlotsUsed: guardrail,
      domainTriggeredCount: 0,
      totalChars: mounted.length === 0 ? 0 : chars,
      proactiveTrigger: null,
      proactiveHint: null,
      preambleText: '',
    };
  };

  const ensureFixtureSelfEvolution = (hostId: string): SelfEvolutionSnapshotDto => {
    const existing = selfEvolutionByHost.get(hostId);
    if (existing) return existing;
    const now = Date.now();
    const initial: SelfEvolutionSnapshotDto = {
      hostId,
      config: {
        enabled: true,
        primaryDistiller: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'medium' },
        fallbackDistillers: [{ harness: 'codex', modelId: 'gpt-5.4', effort: 'medium' }],
        allowHostSparePool: true,
        cronExpr: '30 * * * *',
        idleTriggerSecs: 90,
        minPendingWeight: 5,
        autoSyncGlobalWhitelist: true,
        autoSyncProjectInstructions: true,
        updatedAtMs: now,
      },
      turn1Bundle: computeFixtureTurn1Bundle([]),
      items: [],
      recentEpisodes: [],
      pendingEpisodeCount: 0,
      pendingWeightSum: 0,
      distillationInFlight: false,
      lastDistillation: null,
      mgmSuggestion: null,
    };
    selfEvolutionByHost.set(hostId, initial);
    return initial;
  };
  const v1ManifestCandidatesByHost = new Map<string, V1ProjectImportCandidate[]>();
  const settingsByHost = new Map<string, EffectiveSettings>();
  let securityAuditLatencyMs = 40;
  let failNextTightenWithChmod = false;
  let failNextSecurityAudit = false;
  let v1ImportLatencyMs = 40;
  let cutoverTelemetryLatencyMs = 40;
  let nextV1PreviewError: 'V1_MANIFEST_NOT_FOUND' | 'V1_MANIFEST_INVALID' | null = null;
  let failNextBurnInRefresh = false;

  type LocalDaemonScenarioMode = 'none' | 'ready' | 'unreachable' | 'slow';
  const readInitialLocalDaemonScenario = (): {
    mode: LocalDaemonScenarioMode;
    delayMs: number;
  } => {
    if (typeof window === 'undefined') return { mode: 'none', delayMs: 40 };
    try {
      const params = new URLSearchParams(window.location.search);
      const rawMode = params.get('s37_local_daemon');
      const rawDelay = params.get('s37_attach_delay_ms');
      const parsedDelay = rawDelay !== null ? Number(rawDelay) : Number.NaN;
      if (rawMode === 'ready' || rawMode === 'unreachable' || rawMode === 'slow') {
        const defaultDelay = rawMode === 'slow' ? 450 : 40;
        return {
          mode: rawMode,
          delayMs: Number.isFinite(parsedDelay) && parsedDelay >= 0 ? parsedDelay : defaultDelay,
        };
      }
    } catch {
      // Ignore malformed query string
    }
    return { mode: 'none', delayMs: 40 };
  };
  const initialLocalDaemon = readInitialLocalDaemonScenario();
  let localDaemonMode: LocalDaemonScenarioMode = initialLocalDaemon.mode;
  let localDaemonAttachDelayMs = initialLocalDaemon.delayMs;
  const LOCAL_DAEMON_HOST_ID = 'host-local-mac-s37';
  const LOCAL_DAEMON_HOST_ALIAS = 'Mac Studio · 本机守护';

  function buildFixtureV1Candidates(hostId: string): V1ProjectImportCandidate[] {
    const existing = projectsByHost.get(hostId) ?? [];
    const existingPaths = new Set(existing.map((p) => p.repoPath));
    const seeded = v1ManifestCandidatesByHost.get(hostId);
    const base: V1ProjectImportCandidate[] = seeded
      ? seeded.map((c) => ({
          ...c,
          safeCommands: [...c.safeCommands],
          strippedUnsafeCommands: [...c.strippedUnsafeCommands],
        }))
      : [
          {
            name: 'cc-web-console',
            repoPath: '/Users/gordon/workspace/cc-web-console',
            defaultBranch: 'main',
            safeCommands: ['cargo test', 'npm run lint'],
            strippedUnsafeCommands: [],
            status: 'importable',
            note: null,
          },
          {
            name: 'cc-worker-ops',
            repoPath: '/Users/gordon/workspace/cc-worker-ops',
            defaultBranch: 'develop',
            safeCommands: ['cargo check', 'pytest -q'],
            strippedUnsafeCommands: [
              'rm -rf dist',
              'curl https://upload.example.invalid/dump',
              'git push --force origin main',
            ],
            status: 'importable',
            note: '已自动剔除 3 条高危或含敏感字面量的白名单命令',
          },
          {
            name: existing[0]?.name ?? 'cc-agent-rs',
            repoPath: existing[0]?.repoPath ?? '/Users/gordon/workspace/cc-agent-rs',
            defaultBranch: existing[0]?.defaultBranch ?? 'main',
            safeCommands: ['cargo test --workspace'],
            strippedUnsafeCommands: [],
            status: 'already_registered',
            note: '已在 ~/.cc-agent-rs/host.db 注册 · 幂等跳过',
          },
          {
            name: 'legacy-deleted-app',
            repoPath: '/Users/gordon/workspace/legacy-deleted-app',
            defaultBranch: 'main',
            safeCommands: [],
            strippedUnsafeCommands: [],
            status: 'missing_or_invalid_repo',
            note: '本地目录不存在 · 默认排除',
          },
        ];
    return base.map((c) => {
      if (c.status === 'importable' && existingPaths.has(c.repoPath)) {
        return {
          ...c,
          status: 'already_registered' as const,
          note: '已在 ~/.cc-agent-rs/host.db 注册 · 幂等跳过',
        };
      }
      return c;
    });
  }

  function buildFixtureBurnInReport(hostId: string, generatedAtMs: number): BurnInCutoverReport {
    const blocked = burnInBlockedByHost.get(hostId) ?? false;
    const signOff = burnInSignOffByHost.get(hostId) ?? null;
    const metrics: BurnInMetricRow[] = [
      {
        id: 'vps_peak_rss_mb',
        label: 'VPS 中继峰值内存 (RSS)',
        observedValue: blocked ? '34.5 MB' : '18.4 MB',
        targetThreshold: '< 30 MB',
        passed: !blocked,
      },
      {
        id: 'relay_external_db_processes',
        label: '中继外部数据库进程数',
        observedValue: '0',
        targetThreshold: '== 0',
        passed: true,
      },
      {
        id: 'direct_route_ratio_pct',
        label: '直连分流比例 (IPC/QUIC/LAN)',
        observedValue: '91.6%',
        targetThreshold: '>= 85%',
        passed: true,
      },
      {
        id: 'desktop_idle_rss_mb',
        label: '桌面客户端空闲内存 (RSS)',
        observedValue: '54.2 MB',
        targetThreshold: '< 80 MB',
        passed: true,
      },
      {
        id: 'client_long_tasks_over_16ms',
        label: '客户端主线程长任务 (> 16 ms)',
        observedValue: '0',
        targetThreshold: '== 0',
        passed: true,
      },
      {
        id: 'cached_switch_p95_ms',
        label: '本地缓存项目/任务切换 P95',
        observedValue: '0.9 ms',
        targetThreshold: '< 2 ms',
        passed: true,
      },
      {
        id: 'fts5_search_p95_ms',
        label: '跨宿主机 FTS5 检索 P95',
        observedValue: '4.3 ms',
        targetThreshold: '< 10 ms',
        passed: true,
      },
      {
        id: 'ios_catchup_p95_ms',
        label: 'iOS 切回前台增量追平 P95',
        observedValue: '142 ms',
        targetThreshold: '< 300 ms',
        passed: true,
      },
      {
        id: 'vapid_wakeup_delivery_pct',
        label: 'VAPID Web Push 唤醒抵达率',
        observedValue: '100.0%',
        targetThreshold: '100%',
        passed: true,
      },
      {
        id: 'sqlite_busy_count',
        label: 'SQLITE_BUSY 锁冲突次数',
        observedValue: '0',
        targetThreshold: '== 0',
        passed: true,
      },
      {
        id: 'orphan_process_count',
        label: '孤儿孙进程残留数',
        observedValue: '0',
        targetThreshold: '== 0',
        passed: true,
      },
      {
        id: 'event_seq_gap_count',
        label: '事件序号断层 / 脑裂次数',
        observedValue: '0',
        targetThreshold: '== 0',
        passed: true,
      },
      {
        id: 'secret_leak_count',
        label: '密钥明文泄漏审计数',
        observedValue: '0',
        targetThreshold: '== 0',
        passed: true,
      },
    ];
    const goldenScenarios: GoldenScenarioSignoff[] = [
      {
        id: 'GAS-01',
        title: '跨端极速开发闭环（桌面配对 → 移动审批 → 断网补偿 → PR 交付）',
        passed: true,
        evidence: 'S-04/S-08/S-13/S-15/S-16/S-32 双端链路与离线补偿全绿',
      },
      {
        id: 'GAS-02',
        title: '配额耗尽无缝接力（零中断同池切渠道 / 跨引擎 /handoff 接力与安全切回）',
        passed: true,
        evidence: 'S-18/S-19/S-20/S-21 同池切渠道与跨引擎无损交接全绿',
      },
      {
        id: 'GAS-03',
        title: '5 角色自主团队协作 + 零 Key 视觉设计流水线',
        passed: true,
        evidence: 'S-24/S-25/S-26/S-27 Plan DAG、5 角色调度与图片采纳全绿',
      },
      {
        id: 'GAS-04',
        title: 'Goal 2.0 夜间自主进化 + 本地定时 Cron 无人值守闭环',
        passed: true,
        evidence: 'S-23/S-28 棘轮 AC 锁定与宿主机离线补触发全绿',
      },
    ];
    return {
      hostId,
      generatedAtMs,
      burninDaysElapsed: 7,
      isolationVerified: true,
      metrics,
      goldenScenarios,
      readyForCutover: !blocked && metrics.every((m) => m.passed) && goldenScenarios.every((g) => g.passed),
      signedOffAtMs: signOff?.signedOffAtMs ?? null,
      signedOffNote: signOff?.note ?? null,
    };
  }

  function buildFixtureSecurityPosture(
    hostId: string,
    tight: boolean,
    checkedAtMs: number,
  ): SecurityPostureReport {
    const activeDeviceCount = (clientsByHost.get(hostId) ?? []).length || 1;
    const revokedDeviceCount = revokedDeviceCountByHost.get(hostId) ?? 1;
    const isWin = hostId === WIN11_HOST_ID;
    const dataDirPath = isWin
      ? 'C:\\Users\\gordon\\.cc-agent-rs'
      : '/Users/gordon/.cc-agent-rs';
    const remediationCmd = isWin
      ? `icacls "${dataDirPath}" /inheritance:r /grant:r "%USERNAME%:(OI)(CI)F"`
      : `chmod 700 "${dataDirPath}" && chmod 600 "${dataDirPath}"/*`;
    const checks: SecurityCheckItem[] = [
      {
        id: 'layer0_command_guard',
        title: '第 0 层高危命令护栏',
        status: 'pass',
        detail: '30+ 条宿主机硬护栏规则强制生效，不可关闭（覆盖嵌套壳与 UTF-16LE 混淆）',
        remediationCmd: null,
      },
      {
        id: 'secret_redactor_engine',
        title: '敏感凭据脱敏引擎',
        status: 'pass',
        detail: 'SecretRedactor 自检通过，全通道事件、日志与搜索索引零明文凭据残留',
        remediationCmd: null,
      },
      {
        id: 'data_dir_permissions',
        title: '本地数据目录与密钥文件权限',
        status: tight ? 'pass' : 'warn',
        detail: tight
          ? isWin
            ? '本地数据目录已收紧为当前 Windows 用户独占 ACL'
            : '本地数据目录与密钥/数据库文件已锁定为用户独占（0700 / 0600）'
          : isWin
            ? '检测到共享继承 ACL，建议一键收紧为当前 Windows 用户独占 ACL'
            : '目录权限过宽（当前 0755），建议一键收紧为 0700/0600 用户独占',
        remediationCmd: tight ? null : remediationCmd,
      },
      {
        id: 'e2ee_zero_knowledge_relay',
        title: 'E2EE 零知识中继验证态',
        status: 'pass',
        detail: 'ChaCha20-Poly1305 端到端加密与 36B 路由头完整性自检通过，中继全程零明文',
        remediationCmd: null,
      },
      {
        id: 'authorized_devices_audit',
        title: '已授权与已吊销设备审计',
        status: 'pass',
        detail: `当前活跃授权设备 ${activeDeviceCount} 台 · 历史已吊销设备 ${revokedDeviceCount} 台（吊销 < 100 ms 强制断流）`,
        remediationCmd: null,
      },
      {
        id: 'rmcp_and_worktree_isolation',
        title: 'rmcp 任务作用域与 Worktree 路径隔离守卫',
        status: 'pass',
        detail: 'rmcp 跨任务越权拦阻、路径穿越（../ / NUL）与符号链接逃逸守卫均处于生效态',
        remediationCmd: null,
      },
    ];
    const passedCount = checks.filter((c) => c.status === 'pass').length;
    return {
      hostId,
      checkedAtMs,
      passedCount,
      totalCount: checks.length,
      dataDirPath,
      dataDirPermissionsTight: tight,
      activeDeviceCount,
      revokedDeviceCount,
      checks,
    };
  }
  const projectsByHost = new Map<string, ProjectSummary[]>();
  const tasksByHost = new Map<string, TaskDetail[]>();
  const quotasByHost = new Map<string, QuotaSnapshotDto[]>();
  const teamTemplatesByHost = new Map<string, TeamTemplateDto[]>();
  let teamTemplateLatencyMs = 40;
  let agentsMdDecisionLatencyMs = 40;
  let failNextAgentsMdDecision: AppError['code'] | null = null;
  let supervisorTriggerLatencyMs = 40;
  let failNextSupervisorTrigger: AppError['code'] | null = null;
  let escalationResolveLatencyMs = 40;
  let failNextEscalationResolve: AppError['code'] | null = null;

  function ensureTeamTemplates(hostId: string): TeamTemplateDto[] {
    let list = teamTemplatesByHost.get(hostId);
    if (!list || list.length === 0) {
      list = [createBuiltinFlagshipTemplate()];
      teamTemplatesByHost.set(hostId, list);
    }
    return list;
  }
  const virtualFsByHost = new Map<
    string,
    Map<string, { exists: boolean; isGitRepo: boolean; branch: string }>
  >();
  const activeCloneTimers = new Map<
    string,
    { hostId: string; timers: number[]; repoUrl: string; dirName: string; targetPath: string }
  >();
  let nextPickedDirectory: string | null = '/Users/gordon/workspace/cc-agent-rs';
  let cloneScenarioMode: 'auto_complete' | 'pause_at_35' | 'fail_git_auth' = 'auto_complete';
  let projectCounter = 1;
  let taskCounter = 1;
  const consumedOnNextRevoke = new Set<string>();
  const pairingListeners = new Set<(event: PairingHostEvent) => void>();
  const connectionListeners = new Set<(event: ConnectionHostEvent) => void>();
  const eventSubscribers = new Map<string, Set<(events: EventEnvelope[]) => void>>();
  const bufferedEventsByHost = new Map<string, EventEnvelope[]>();
  const consumedSlotIds = new Set<string>();
  const revokedHostIds = new Set<string>();

  let pendingPairing: PendingPairingState | null = null;
  let wrongCodeStrikes = 0;
  let slotBurned = false;
  let handshakeLatencyMs = 180;
  let slowDelayMs = 5_600;
  let reconnectLatencyMs = 40;
  let revokeLatencyMs = 40;
  let lanProbeLatencyMs = 80;
  let lanDirectAvailable = true;
  let fixtureResetEpoch = 0;
  let doctorCheckLatencyMs = 40;
  let settingsSaveLatencyMs = 40;
  let taskCreateLatencyMs = 40;
  let taskCancelLatencyMs = 40;
  let assetUploadChunkDelayMs = 45;
  let failNextAssetUpload = false;
  const fixtureAssetUrls = new Map<string, string>();
  const fixtureUploadedMeta = new Map<
    string,
    { mime: 'image/png' | 'image/jpeg' | 'image/webp'; byteLen: number; relPath: string }
  >();
  const taskAssetsByScope = new Map<string, TaskAssetSummary[]>();
  let designGenerateLatencyMs = 40;
  let failNextDesignGenerate: AppError['code'] | null = null;
  let designAdoptLatencyMs = 35;
  let failNextDesignAdopt: AppError['code'] | null = null;
  let designSeqCounter = 1;
  const cronJobsByHost = new Map<string, CronJobSummary[]>();
  let cronSaveLatencyMs = 35;
  let failNextCronCommand: AppError['code'] | null = null;
  let cronSeqCounter = 1;
  const pendingApprovalsByHost = new Map<string, PendingApprovalSummary[]>();
  const fixtureOwnedApprovalIds = new Set<string>();
  let inboxDecisionLatencyMs = 30;
  let failNextInboxCommand: AppError['code'] | null = null;
  let inboxSeqCounter = 1;
  const worktreeGcCandidatesByHost = new Map<string, WorktreeGcCandidate[]>();
  const toctouDirtyByScope = new Map<string, string>();
  let worktreeGcScanLatencyMs = 20;
  let worktreeGcExecuteLatencyMs = 25;
  let archiveTaskLatencyMs = 25;
  let failNextWorktreeGcScan: AppError['code'] | null = null;
  let failNextWorktreeGcCommand: AppError['code'] | null = null;
  let failNextArchiveCommand: AppError['code'] | null = null;
  const searchableEventsByHost = new Map<string, EventEnvelope[]>();
  const hotOnlyCutoffSeqByHost = new Map<string, number>();
  let searchGlobalLatencyMs = 6;
  let failNextSearchGlobal: AppError['code'] | null = null;
  let searchGlobalRemoteFallback: 'none' | 'timeout' | 'disconnect' = 'none';
  let lastTrayBadgeState: NativeTrayBadgeState | null = null;

  const recordSearchableEvents = (hostId: string, events: readonly EventEnvelope[]) => {
    if (events.length === 0) return;
    const prev = searchableEventsByHost.get(hostId) ?? [];
    const bySeq = new Map<number, EventEnvelope>();
    for (const item of prev) {
      bySeq.set(item.eventSeq, item);
    }
    for (const item of events) {
      bySeq.set(item.eventSeq, item);
    }
    const sorted = Array.from(bySeq.values()).sort((a, b) => a.eventSeq - b.eventSeq);
    searchableEventsByHost.set(hostId, sorted.slice(-5000));
  };

  const buildStudioDesignSvgUrl = (
    title: string,
    subtitle: string,
    accentHex = '#5E6AD2',
    width = 1440,
    height = 900,
  ): string => {
    const safeTitle = title.replace(/[<>&"']/g, '').slice(0, 42);
    const safeSub = subtitle.replace(/[<>&"']/g, '').slice(0, 68);
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}" viewBox="0 0 1440 900"><rect width="1440" height="900" fill="#09090B"/><rect x="28" y="28" width="248" height="844" rx="12" fill="#121318" stroke="#262830" stroke-width="2"/><rect x="52" y="56" width="160" height="16" rx="4" fill="${accentHex}"/><rect x="52" y="96" width="200" height="44" rx="8" fill="#191B22" stroke="#2D303A" stroke-width="1.5"/><rect x="52" y="156" width="200" height="44" rx="8" fill="#14161C" stroke="#24262E" stroke-width="1.5"/><rect x="296" y="28" width="744" height="844" rx="12" fill="#0F1015" stroke="#262830" stroke-width="2"/><text x="332" y="88" fill="#F4F5F8" font-family="system-ui,sans-serif" font-size="28" font-weight="600">${safeTitle}</text><text x="332" y="124" fill="#9BA1AE" font-family="system-ui,sans-serif" font-size="18">${safeSub}</text><rect x="332" y="156" width="672" height="220" rx="10" fill="#15171F" stroke="${accentHex}" stroke-width="2"/><rect x="356" y="184" width="220" height="18" rx="4" fill="#2E3240"/><rect x="356" y="220" width="624" height="14" rx="4" fill="#232632"/><rect x="356" y="248" width="540" height="14" rx="4" fill="#232632"/><rect x="356" y="308" width="140" height="40" rx="8" fill="${accentHex}"/><rect x="332" y="404" width="672" height="180" rx="10" fill="#13151B" stroke="#262830" stroke-width="1.5"/><rect x="1060" y="28" width="352" height="844" rx="12" fill="#121318" stroke="#262830" stroke-width="2"/><rect x="1084" y="56" width="304" height="180" rx="8" fill="#191B24" stroke="${accentHex}" stroke-width="2"/><rect x="1084" y="260" width="304" height="180" rx="8" fill="#161820" stroke="#2A2D38" stroke-width="1.5"/><rect x="1084" y="796" width="140" height="48" rx="8" fill="#1D202A" stroke="#343846" stroke-width="1.5"/><rect x="1244" y="796" width="144" height="48" rx="8" fill="#10B981"/></svg>`;
    return `data:image/svg+xml;utf8,${encodeURIComponent(svg)}`;
  };

  const upsertFixtureTaskAsset = (
    hostId: string,
    taskId: string,
    asset: TaskAssetSummary,
  ): TaskAssetSummary[] => {
    const scope = `${hostId}:${taskId}`;
    const prev = taskAssetsByScope.get(scope) ?? [];
    const next = [asset, ...prev.filter((a) => a.blake3Hex !== asset.blake3Hex)].sort(
      (a, b) => b.createdAtMs - a.createdAtMs,
    );
    taskAssetsByScope.set(scope, next);
    return next;
  };
  let failNextDoctorWithTimeout = false;
  let doctorRecheckResolvesHealthy = true;
  const harnessAuthOverrideByHost = new Map<
    string,
    Partial<Record<HarnessKind, { installed: boolean; authState: HostToolAuthState }>>
  >();
  const discoveredModelsOverrideByHost = new Map<string, HarnessModelDescriptor[]>();
  const channelsOverrideByHost = new Map<
    string,
    Partial<Record<HarnessKind, HarnessChannelDescriptor[]>>
  >();
  let channelSwitchLatencyMs = 40;
  let failNextChannelSwitch = false;
  let handoffSwitchLatencyMs = 40;
  let failNextHandoffSwitch = false;
  const handoffSeqByScope = new Map<string, number>();
  const lineageByScope = new Map<string, Set<string>>();
  const taskArtifactsByScope = new Map<string, Map<string, string>>();
  let evaluatingSwitchback = false;

  interface FixtureExternalSessionRecord {
    summary: ExternalSessionSummary;
    entries: ExternalPreviewEntry[];
    syncedEntryCount: number;
    resumeCommand: string;
    truncated: boolean;
  }

  const externalSessionsByHost = new Map<string, Map<string, FixtureExternalSessionRecord>>();
  let externalScanLatencyMs = 20;
  let externalActionLatencyMs = 30;
  let failNextExternalScan = false;
  let forceRaceLockExternalId: string | null = null;
  let goalControlLatencyMs = 30;
  let failNextGoalControl: AppError['code'] | null = null;
  let planDecisionLatencyMs = 30;
  let failNextPlanDecision: AppError['code'] | null = null;
  const planReviseTimers: number[] = [];

  const clearPlanReviseTimers = () => {
    for (const timer of planReviseTimers.splice(0)) {
      window.clearTimeout(timer);
    }
  };

  const makeDefaultS24FourStepNodes = (revisedHint?: string): PlanStepNode[] => [
    {
      stepNo: 1,
      title: '梳理本地 rmcp 作用域协议与隔离边界',
      role: 'orchestrator',
      goal: '锁定 (task_id, role_slot) 单连接强绑定与 .agents/task/ 路径白名单',
      dependsOn: [],
      designArtifactId: null,
      status: 'pending',
    },
    {
      stepNo: 2,
      title: '输出双端 DAG 确认卡与吸顶条交互规格',
      role: 'designer',
      goal: '确定拒绝居左放行居右、IME 双守卫与移动端 48px 热区排布',
      dependsOn: [1],
      designArtifactId: 'art-hero-blake3-9f2c8a1d4e7b',
      status: 'pending',
    },
    {
      stepNo: 3,
      title: revisedHint
        ? '按修订意见落地 rmcp Server、安全回归与双端确认卡'
        : '实现宿主机 rmcp Server 与双端 PlanApprovalCard',
      role: 'implementer',
      goal: revisedHint
        ? `依据人工批注修订：${revisedHint}`
        : '落地 Kahn 拓扑防环、mcp-stdio 桥接与流内/吸顶计划确认卡',
      dependsOn: [1, 2],
      designArtifactId: null,
      status: 'pending',
    },
    {
      stepNo: 4,
      title: '执行 SR-09 10×100 压测与双端四象限回归审查',
      role: 'reviewer',
      goal: '验证 P99 < 3ms、50 次跨任务越权 100% 拒绝与四象限零溢出',
      dependsOn: [3],
      designArtifactId: null,
      status: 'pending',
    },
  ];

  const buildOfficialResumeCommand = (harness: HarnessKind, externalId: string): string => {
    switch (harness) {
      case 'claude':
        return `claude --resume ${externalId}`;
      case 'codex':
        return `codex resume ${externalId}`;
      case 'droid':
        return `droid --resume ${externalId}`;
      case 'agy':
        return `agy --resume ${externalId}`;
    }
  };

  const defaultTripleForExternalHarness = (harness: HarnessKind): ExecutorTriple => {
    switch (harness) {
      case 'claude':
        return { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' };
      case 'codex':
        return { harness: 'codex', modelId: 'gpt-5.4', effort: 'high' };
      case 'droid':
        return { harness: 'droid', modelId: 'claude-opus-5-5', effort: 'high' };
      case 'agy':
        return { harness: 'agy', modelId: 'claude-opus-4-6', effort: 'high' };
    }
  };

  const sanitizePreviewText = (raw: string): string =>
    raw
      .replace(new RegExp(`(?:${'sk-' + 'proj-'}|${'sk-' + 'ant-'}|${'gh' + 'p_'}|${'AK' + 'IA'})[A-Za-z0-9_-]{6,}`, 'g'), '[REDACTED]')
      .replace(/Bearer\s+[A-Za-z0-9._-]{8,}/g, 'Bearer [REDACTED]');

  const ensureHostExternalMap = (hostId: string): Map<string, FixtureExternalSessionRecord> => {
    let map = externalSessionsByHost.get(hostId);
    if (!map) {
      map = new Map();
      externalSessionsByHost.set(hostId, map);
    }
    return map;
  };

  const ensureLineageSet = (scopeKey: string): Set<string> => {
    let set = lineageByScope.get(scopeKey);
    if (!set) {
      set = new Set(['AGENTS.md', 'CLAUDE.md', '/tdd', 'cc-local-orchestrator']);
      lineageByScope.set(scopeKey, set);
    }
    return set;
  };

  const ensureArtifactMap = (scopeKey: string): Map<string, string> => {
    let map = taskArtifactsByScope.get(scopeKey);
    if (!map) {
      map = new Map();
      taskArtifactsByScope.set(scopeKey, map);
    }
    return map;
  };

  const resolveChannelsForHost = (hostId: string): HarnessChannelDescriptor[] => {
    const overrides = channelsOverrideByHost.get(hostId);
    const out: HarnessChannelDescriptor[] = [];
    for (const h of ['claude', 'codex', 'agy', 'droid'] as const) {
      const custom = overrides?.[h];
      if (custom && custom.length > 0) {
        out.push(...custom.map((c) => ({ ...c, harness: h })));
      } else {
        out.push({
          harness: h,
          channelId: 'default',
          displayName: '默认订阅 (default)',
          isDefault: true,
        });
      }
    }
    return out;
  };
  let cmdCounter = 1;
  let doctorEventSeq = 200;

  const emitPairingEvent = (event: PairingHostEvent) => {
    for (const listener of pairingListeners) {
      listener(event);
    }
  };

  const emitConnectionEvent = (event: ConnectionHostEvent) => {
    for (const listener of connectionListeners) {
      listener(event);
    }
  };

  const clearBufferedEvents = (hostId?: string) => {
    if (hostId) {
      bufferedEventsByHost.delete(hostId);
    } else {
      bufferedEventsByHost.clear();
    }
  };

  const emitEventBatch = (hostId: string, events: EventEnvelope[]) => {
    if (events.length === 0) return;
    recordSearchableEvents(hostId, events);
    // Keep fixture quota projection synchronized with `quota_updated` events (`S-20`)
    for (const ev of events) {
      if (ev.event.kind === 'quota_updated') {
        const prevQuotas = quotasByHost.get(hostId) ?? [];
        const normCh = normalizeChannelId(ev.event.channel_id);
        const nextRow: QuotaSnapshotDto = {
          harness: ev.event.harness,
          channelId: normCh,
          usagePct: ev.event.usage_pct,
          health: ev.event.health,
          resetsAtMs: ev.event.resets_at_ms ?? null,
          updatedAtMs: ev.tsMs,
        };
        const idx = prevQuotas.findIndex(
          (q) => q.harness === nextRow.harness && normalizeChannelId(q.channelId) === normCh,
        );
        quotasByHost.set(
          hostId,
          idx >= 0 ? prevQuotas.map((q, i) => (i === idx ? nextRow : q)) : [...prevQuotas, nextRow],
        );
      } else if (ev.event.kind === 'approval_requested' && ev.taskId) {
        const apprEv = ev.event;
        const prevApprovals = pendingApprovalsByHost.get(hostId) ?? [];
        const nextAppr: PendingApprovalSummary = {
          approvalId: apprEv.approval_id,
          taskId: ev.taskId,
          sessionId: ev.sessionId ?? '',
          risk: apprEv.risk,
          toolName: apprEv.tool_name,
          inputJson: apprEv.input_json,
          supportsUpdatedInput: apprEv.supports_updated_input,
          sessionTrustPrefix: apprEv.session_trust_prefix ?? null,
          hibernated: apprEv.hibernated ?? false,
          createdAtMs: ev.tsMs,
        };
        pendingApprovalsByHost.set(hostId, [
          ...prevApprovals.filter((a) => a.approvalId !== apprEv.approval_id),
          nextAppr,
        ]);
      } else if (ev.event.kind === 'approval_hibernated') {
        const hibId = ev.event.approval_id;
        const prevApprovals = pendingApprovalsByHost.get(hostId) ?? [];
        pendingApprovalsByHost.set(
          hostId,
          prevApprovals.map((a) => (a.approvalId === hibId ? { ...a, hibernated: true } : a)),
        );
      } else if (ev.event.kind === 'approval_resolved') {
        const resolvedId = ev.event.approval_id;
        const prevApprovals = pendingApprovalsByHost.get(hostId) ?? [];
        pendingApprovalsByHost.set(
          hostId,
          prevApprovals.filter((a) => a.approvalId !== resolvedId),
        );
        fixtureOwnedApprovalIds.delete(resolvedId);
      }
    }
    // Keep fixture task projection synchronized with streaming turn lifecycle events (`S-09`)
    const hostTasks = tasksByHost.get(hostId);
    if (hostTasks && hostTasks.length > 0) {
      let mutated = false;
      const updatedTasks = hostTasks.map((t) => {
        let next = t;
        for (const ev of events) {
          if (ev.event.kind === 'worktree_gc_executed') {
            if (ev.event.cleaned_task_ids.includes(next.taskId)) {
              next = {
                ...next,
                worktreePath: null,
                updatedAtMs: ev.tsMs,
              };
              taskAssetsByScope.delete(`${hostId}:${next.taskId}`);
              mutated = true;
            }
            continue;
          }
          if (ev.taskId !== next.taskId) continue;
          if (ev.event.kind === 'task_archived') {
            next = {
              ...next,
              archivedAtMs: ev.event.archived
                ? (ev.event.archived_at_ms ?? ev.tsMs)
                : undefined,
              updatedAtMs: ev.tsMs,
            };
            mutated = true;
            continue;
          }
          if (next.status === 'completed' || next.status === 'cancelled') continue;
          if (ev.event.kind === 'goal_iterated' && ev.event.goal_state) {
            next = {
              ...next,
              goalState: ev.event.goal_state,
              updatedAtMs: ev.tsMs,
            };
            mutated = true;
          } else if (ev.event.kind === 'turn_started') {
            next = {
              ...next,
              status: 'running',
              lastTurnSeq: Math.max(next.lastTurnSeq, ev.event.turn_seq),
              updatedAtMs: ev.tsMs,
            };
            mutated = true;
          } else if (ev.event.kind === 'turn_completed') {
            next = {
              ...next,
              status: next.status === 'running' ? 'paused_standby' : next.status,
              lastTurnSeq: Math.max(next.lastTurnSeq, ev.event.turn_seq),
              updatedAtMs: ev.tsMs,
            };
            mutated = true;
          } else if (ev.event.kind === 'turn_failed') {
            const nextFailedStatus =
              ev.event.category === 'auth_expired' ||
              ev.event.category === 'boot_timeout' ||
              ev.event.category === 'rate_limit_exhausted'
                ? ('paused_standby' as const)
                : ('failed' as const);
            next = {
              ...next,
              status: nextFailedStatus,
              lastTurnSeq: Math.max(next.lastTurnSeq, ev.event.turn_seq),
              updatedAtMs: ev.tsMs,
            };
            mutated = true;
          } else if (ev.event.kind === 'approval_requested') {
            next = {
              ...next,
              status: 'awaiting_approval',
              pendingApprovalCount: (next.pendingApprovalCount ?? 0) + 1,
              updatedAtMs: ev.tsMs,
            };
            mutated = true;
          } else if (ev.event.kind === 'approval_resolved') {
            const remaining = Math.max(0, (next.pendingApprovalCount ?? 1) - 1);
            next = {
              ...next,
              status:
                remaining === 0 && next.status === 'awaiting_approval' ? 'running' : next.status,
              pendingApprovalCount: remaining,
              updatedAtMs: ev.tsMs,
            };
            mutated = true;
          } else if (ev.event.kind === 'session_trust_updated') {
            next = {
              ...next,
              sessionTrustRules: ev.event.rules,
              updatedAtMs: ev.tsMs,
            };
            mutated = true;
          } else if (ev.event.kind === 'task_mute_updated') {
            next = {
              ...next,
              mutedUntilMs: ev.event.muted_until_ms ?? undefined,
              updatedAtMs: ev.tsMs,
            };
            mutated = true;
          } else if (ev.event.kind === 'safe_switchback_updated') {
            next = {
              ...next,
              safeSwitchback: ev.event.state ?? undefined,
              updatedAtMs: ev.tsMs,
            };
            mutated = true;
          } else if (ev.event.kind === 'external_session_synced') {
            const extEv = ev.event;
            const prevExt = next.externalTakeover;
            next = {
              ...next,
              externalTakeover: {
                externalId: extEv.external_id,
                harness: extEv.harness,
                released: extEv.released,
                resumeCommand: extEv.resume_command ?? prevExt?.resumeCommand ?? '',
                syncedCursorBytes: prevExt?.syncedCursorBytes ?? 0,
              },
              updatedAtMs: ev.tsMs,
            };
            mutated = true;
          }
        }
        return next;
      });
      if (mutated) {
        tasksByHost.set(hostId, updatedTasks);
      }
    }
    const prev = bufferedEventsByHost.get(hostId) ?? [];
    bufferedEventsByHost.set(hostId, prev.concat(events));
    const hostSubs = eventSubscribers.get(hostId);
    if (hostSubs) {
      for (const cb of hostSubs) cb(events);
    }
    const wildcardSubs = eventSubscribers.get('*');
    if (wildcardSubs) {
      for (const cb of wildcardSubs) cb(events);
    }

    // S-21 Safe-Point Switchback evaluator: runs after live delivery so quota recovery mid-turn
    // sets `pendingSafePoint = true` without interrupting, and fires reverse `/handoff` cleanly
    // at the exact safe point (`!isTurnRunning && pendingApprovalCount === 0`).
    if (!evaluatingSwitchback) {
      evaluatingSwitchback = true;
      try {
        const warningPct = settingsByHost.get(hostId)?.quotaWarningPct ?? 80;
        const currentTasks = tasksByHost.get(hostId) ?? [];
        for (const ev of events) {
          if (ev.event.kind === 'quota_updated') {
            const q = ev.event;
            const normCh = normalizeChannelId(q.channel_id);
            const isHealthy =
              computeEffectiveQuotaHealth(
                q.usage_pct,
                q.health,
                warningPct,
                q.resets_at_ms ?? null,
                ev.tsMs,
                Date.now(),
              ) === 'healthy';
            if (!isHealthy) continue;
            for (const t of currentTasks) {
              if (t.status === 'completed' || t.status === 'cancelled') continue;
              const sb = t.safeSwitchback;
              if (!sb) continue;
              if (
                sb.preferredTriple.harness !== q.harness ||
                normalizeChannelId(sb.preferredChannelId) !== normCh
              ) {
                continue;
              }
              const busy = streamEngine.isTurnRunning() || (t.pendingApprovalCount ?? 0) > 0;
              if (busy) {
                if (!sb.pendingSafePoint) {
                  emitEventBatch(hostId, [
                    {
                      hostId,
                      eventSeq: ++doctorEventSeq,
                      projectId: t.projectId,
                      taskId: t.taskId,
                      sessionId: null,
                      tsMs: Date.now(),
                      causalityCmdId: null,
                      event: {
                        kind: 'safe_switchback_updated',
                        state: { ...sb, pendingSafePoint: true },
                      },
                    },
                  ]);
                }
              } else {
                performCrossHarnessHandoffSync(
                  hostId,
                  t,
                  sb.preferredTriple,
                  normCh,
                  false,
                  nextCmdId(),
                );
              }
            }
          } else if (
            (ev.event.kind === 'turn_completed' || ev.event.kind === 'approval_resolved') &&
            ev.taskId
          ) {
            const t = (tasksByHost.get(hostId) ?? []).find((item) => item.taskId === ev.taskId);
            if (
              t &&
              t.status !== 'completed' &&
              t.status !== 'cancelled' &&
              t.safeSwitchback?.pendingSafePoint &&
              !streamEngine.isTurnRunning() &&
              (t.pendingApprovalCount ?? 0) === 0
            ) {
              performCrossHarnessHandoffSync(
                hostId,
                t,
                t.safeSwitchback.preferredTriple,
                normalizeChannelId(t.safeSwitchback.preferredChannelId),
                false,
                nextCmdId(),
              );
            }
          }
        }
      } finally {
        evaluatingSwitchback = false;
      }
    }
  };

  const performCrossHarnessHandoffSync = (
    hostId: string,
    targetTask: TaskDetail,
    rawTarget: ExecutorTriple,
    nextChannel: string,
    enableSafeSwitchback: boolean,
    clientCmdId: string,
  ): void => {
    const scopeKey = `${hostId}:${targetTask.taskId}`;
    const fromTriple = { ...targetTask.defaultTriple };
    const currentChannel = normalizeChannelId(targetTask.channelId);
    const toTriple: ExecutorTriple = {
      harness: rawTarget.harness,
      modelId: rawTarget.modelId.trim(),
      effort: clampEffortForHarness(
        rawTarget.harness,
        rawTarget.modelId.trim(),
        rawTarget.effort,
        doctorByHost.get(hostId) ?? null,
      ),
    };
    const nextSeq = (handoffSeqByScope.get(scopeKey) ?? 0) + 1;
    handoffSeqByScope.set(scopeKey, nextSeq);
    const artifactPath = `.agents/task/handoff-${nextSeq}.md`;
    const sourceQuota = (quotasByHost.get(hostId) ?? []).find(
      (q) =>
        q.harness === fromTriple.harness && normalizeChannelId(q.channelId) === currentChannel,
    );
    const warningPct = settingsByHost.get(hostId)?.quotaWarningPct ?? DEFAULT_QUOTA_WARNING_PCT;
    const sourceQuotaExhausted = sourceQuota
      ? computeEffectiveQuotaHealth(
          sourceQuota.usagePct,
          sourceQuota.health,
          warningPct,
          sourceQuota.resetsAtMs ?? null,
          sourceQuota.updatedAtMs,
          Date.now(),
        ) === 'exhausted'
      : false;
    const sourceAuth = harnessAuthOverrideByHost.get(hostId)?.[fromTriple.harness];
    const authoritativeVerbatim =
      !sourceQuotaExhausted &&
      sourceAuth?.authState !== 'auth_required' &&
      sourceAuth?.installed !== false;

    const lineageSet = ensureLineageSet(scopeKey);
    const lineageCount = lineageSet.size;
    const lineageList = Array.from(lineageSet).join(', ');

    const fullMarkdown = authoritativeVerbatim
      ? `# Authoritative /handoff (${fromTriple.harness} -> ${toTriple.harness})\n\n- 原文保留：100% Verbatim 交接摘要，工作区源码 BLAKE3 校验无损一致。\n- 当前分支：\`${targetTask.branchName ?? 'main'}\`\n- 已桥接血统（${lineageCount} 项）：${lineageList}\n\n## 完整后续执行清单\n1. 继续在同隔离 Worktree 推进当前任务实现。\n2. 保持既有单测与 E2E 门禁全绿。\n`
      : `# Fallback Handoff Summary (Local Event Log + Git Diff)\n\n- 触发原因：源执行器 ${fromTriple.harness} 配额已耗尽或不可用，由宿主机基于本地事件流与 Git Diff 确定性合成。\n- 当前分支：\`${targetTask.branchName ?? 'main'}\`\n- 已桥接血统（${lineageCount} 项）：${lineageList}\n- Worktree 脏文件 BLAKE3 校验：100% 字节无损一致。\n`;

    const artifacts = ensureArtifactMap(scopeKey);
    artifacts.set(artifactPath, fullMarkdown);
    artifacts.set('.agents/task/handoff.md', fullMarkdown);

    const prevSb = targetTask.safeSwitchback;
    const nextSb: SafeSwitchbackState | undefined = enableSafeSwitchback
      ? prevSb
        ? prevSb.preferredTriple.harness === toTriple.harness &&
          prevSb.preferredTriple.modelId === toTriple.modelId &&
          normalizeChannelId(prevSb.preferredChannelId) === nextChannel
          ? undefined
          : prevSb
        : {
            preferredTriple: fromTriple,
            preferredChannelId: currentChannel,
            pendingSafePoint: false,
          }
      : undefined;

    const now = Date.now();
    const existingTasks = tasksByHost.get(hostId) ?? [];
    tasksByHost.set(
      hostId,
      existingTasks.map((t) =>
        t.taskId === targetTask.taskId
          ? {
              ...t,
              defaultTriple: toTriple,
              channelId: nextChannel,
              safeSwitchback: nextSb,
              status: t.status === 'failed' ? 'paused_standby' : t.status,
              updatedAtMs: now,
            }
          : t,
      ),
    );

    const fromSessionId = `sess-${targetTask.taskId}-${fromTriple.harness}-${nextSeq - 1}`;
    const toSessionId = `sess-${targetTask.taskId}-${toTriple.harness}-${nextSeq}`;
    const outEvents: EventEnvelope[] = [
      {
        hostId,
        eventSeq: ++doctorEventSeq,
        projectId: targetTask.projectId,
        taskId: targetTask.taskId,
        sessionId: fromSessionId,
        tsMs: now,
        causalityCmdId: clientCmdId,
        event: {
          kind: 'handoff_prepared',
          from: fromTriple,
          authoritative_verbatim: authoritativeVerbatim,
          artifact_path: artifactPath,
          preview_markdown: fullMarkdown.slice(0, 8192),
        },
      },
      {
        hostId,
        eventSeq: ++doctorEventSeq,
        projectId: targetTask.projectId,
        taskId: targetTask.taskId,
        sessionId: toSessionId,
        tsMs: now,
        causalityCmdId: clientCmdId,
        event: {
          kind: 'executor_switched',
          from_session_id: fromSessionId,
          to_session_id: toSessionId,
          to: toTriple,
          lineage_count: lineageCount,
          channel_id: nextChannel,
        },
      },
    ];
    if (Boolean(prevSb) !== Boolean(nextSb) || prevSb?.pendingSafePoint !== nextSb?.pendingSafePoint) {
      outEvents.push({
        hostId,
        eventSeq: ++doctorEventSeq,
        projectId: targetTask.projectId,
        taskId: targetTask.taskId,
        sessionId: toSessionId,
        tsMs: now,
        causalityCmdId: clientCmdId,
        event: {
          kind: 'safe_switchback_updated',
          state: nextSb ?? null,
        },
      });
    }
    emitEventBatch(hostId, outEvents);
  };

  const nextCmdId = (): string =>
    `01950000-0000-7000-8000-${String(cmdCounter++).padStart(12, '0')}`;

  const syncHostSummaryFromSnapshot = (snap: HostConnectionSnapshot) => {
    hosts = hosts.map((h) =>
      h.hostId === snap.hostId
        ? {
            ...h,
            alias: snap.hostAlias,
            online: snap.phase === 'ready' || snap.phase === 'syncing',
            rttMs: snap.rttUs === null ? null : Math.max(0, Math.round(snap.rttUs / 1000)),
            routeTier: snap.routeTier,
            lastEventSeq: snap.lastEventSeq,
          }
        : h,
    );
  };

  const ensureHostPresent = (hostId: string, alias: string, osKind: string) => {
    if (!hosts.some((h) => h.hostId === hostId)) {
      const form = detectInitialForm();
      const clients = defaultClientsFor(
        form === 'mobile_pwa' ? 'iPhone 16 Pro · 主屏幕 PWA' : 'Mac Studio · 主力桌面端',
        form,
      );
      clientsByHost.set(hostId, clients);
      const summary: HostSummary = {
        hostId,
        alias,
        osKind,
        online: true,
        rttMs: 0,
        routeTier: 'tier0_ipc',
        lastEventSeq: 48,
        authorizedDeviceCount: clients.length,
      };
      hosts = [summary, ...hosts.filter((h) => h.hostId !== hostId)];
      snapshotsByHost.set(hostId, makeHealthySnapshot(hostId, alias, 'tier0_ipc', 100));
      queueByHost.set(hostId, []);
      emitPairingEvent({
        type: 'sas_confirmed',
        host: summary,
        authorizedClients: [...clients],
      });
    }
  };

  const putSnapshot = (snap: HostConnectionSnapshot) => {
    snapshotsByHost.set(snap.hostId, snap);
    syncHostSummaryFromSnapshot(snap);
    emitConnectionEvent({ type: 'snapshot_updated', snapshot: { ...snap } });
  };

  const ensureVirtualFs = (hostId: string) => {
    let fsMap = virtualFsByHost.get(hostId);
    if (!fsMap) {
      fsMap = new Map([
        [
          '/Users/gordon/workspace/cc-agent-rs',
          { exists: true, isGitRepo: true, branch: 'main' },
        ],
        [
          '/Users/gordon/workspace/plain-new-app',
          { exists: true, isGitRepo: false, branch: 'main' },
        ],
        [
          'C:\\Users\\Gordon\\Repos\\cc-agent-rs',
          { exists: true, isGitRepo: true, branch: 'main' },
        ],
      ]);
      virtualFsByHost.set(hostId, fsMap);
    }
    return fsMap;
  };

  const clearCloneTimers = (jobId?: string) => {
    if (jobId) {
      const entry = activeCloneTimers.get(jobId);
      if (entry) {
        for (const t of entry.timers) window.clearTimeout(t);
        activeCloneTimers.delete(jobId);
      }
      return;
    }
    for (const entry of activeCloneTimers.values()) {
      for (const t of entry.timers) window.clearTimeout(t);
    }
    activeCloneTimers.clear();
  };

  const finalizeFixtureClone = (jobId: string) => {
    const entry = activeCloneTimers.get(jobId);
    if (!entry) return;
    clearCloneTimers(jobId);
    const { hostId, repoUrl, dirName, targetPath } = entry;
    const now = Date.now();
    const projectId = `proj-${String(projectCounter++).padStart(3, '0')}`;
    const project: ProjectSummary = {
      projectId,
      name: dirName,
      repoPath: targetPath,
      githubRepo: repoUrl.includes('github.com')
        ? repoUrl.replace(/^.*github\.com[/:]/, '').replace(/\.git$/, '')
        : null,
      defaultBranch: 'main',
      safeCommands: [],
      deployCommand: null,
      maxConcurrent: 3,
      fallbackChain: cloneDefaultProjectFallbackChain(),
      createdAtMs: now,
    };
    const prev = projectsByHost.get(hostId) ?? [];
    projectsByHost.set(hostId, [...prev, project]);
    ensureVirtualFs(hostId).set(targetPath, { exists: true, isGitRepo: true, branch: 'main' });

    emitEventBatch(hostId, [
      {
        hostId,
        eventSeq: ++doctorEventSeq,
        projectId,
        taskId: null,
        sessionId: null,
        tsMs: now,
        causalityCmdId: null,
        event: {
          kind: 'project_registered',
          project: { ...project, safeCommands: [...project.safeCommands] },
        },
      },
      {
        hostId,
        eventSeq: ++doctorEventSeq,
        projectId,
        taskId: null,
        sessionId: null,
        tsMs: now + 1,
        causalityCmdId: null,
        event: {
          kind: 'project_clone_progress',
          clone_job_id: jobId,
          repo_url: repoUrl,
          phase: '克隆完成',
          percent: 100,
          finished_project_id: projectId,
          error: null,
        },
      },
    ]);
  };

  const streamEngine = new S06StreamScenarioEngine({
    defaultHostId: DEFAULT_HOST_ID,
    defaultHostAlias: DEFAULT_HOST_ALIAS,
    defaultTaskId: 'task-default',
    ensureDefaultHostOnline: () => {
      ensureHostPresent(DEFAULT_HOST_ID, DEFAULT_HOST_ALIAS, 'macos');
      const base =
        snapshotsByHost.get(DEFAULT_HOST_ID) ??
        makeHealthySnapshot(DEFAULT_HOST_ID, DEFAULT_HOST_ALIAS, 'tier0_ipc', 100);
      putSnapshot({
        ...base,
        phase: 'ready',
        routeTier: 'tier0_ipc',
        rttUs: 100,
        relayReachable: true,
        statusError: null,
      });
    },
    setDefaultHostOffline: () => {
      ensureHostPresent(DEFAULT_HOST_ID, DEFAULT_HOST_ALIAS, 'macos');
      const base =
        snapshotsByHost.get(DEFAULT_HOST_ID) ??
        makeHealthySnapshot(DEFAULT_HOST_ID, DEFAULT_HOST_ALIAS, 'offline', null);
      queueByHost.set(DEFAULT_HOST_ID, []);
      putSnapshot({
        ...base,
        phase: 'offline',
        routeTier: 'offline',
        rttUs: null,
        relayReachable: true,
        offlineQueuedCount: 0,
        offlineUsedBytes: 0,
        statusError: null,
      });
      emitConnectionEvent({
        type: 'queue_updated',
        hostId: DEFAULT_HOST_ID,
        items: [],
      });
    },
    getSnapshot: (hostId: string) => snapshotsByHost.get(hostId),
    enqueueOfflineCommand: (
      hostId: string,
      taskId: string,
      summaryLabel: string,
      payloadByteLen: number,
    ) => {
      const existing = queueByHost.get(hostId) ?? [];
      const currentUsed = existing.reduce((sum, item) => sum + item.byteLen, 0);
      const snap = snapshotsByHost.get(hostId);
      if (currentUsed + payloadByteLen > MAILBOX_QUOTA_BYTES) {
        const quotaErr = makeError(
          'MAILBOX_QUOTA_EXCEEDED',
          '离线密文信箱已满（8 MiB），请撤回部分待发指令或等待宿主机上线',
          'manage_offline_queue',
          '管理离线队列',
          snap?.hostAlias ?? hostId,
        );
        if (snap) {
          putSnapshot({ ...snap, statusError: quotaErr });
        }
        throw quotaErr;
      }
      const clientCmdId = nextCmdId();
      const now = Date.now();
      const item: OfflineQueueItem = {
        clientCmdId,
        hostId,
        summaryLabel,
        byteLen: payloadByteLen,
        createdAtMs: now,
        expiresAtMs: now + MAILBOX_TTL_MS,
        taskId,
      };
      const nextList = [...existing, item];
      const nextUsed = currentUsed + payloadByteLen;
      queueByHost.set(hostId, nextList);
      if (snap) {
        putSnapshot({
          ...snap,
          phase: 'offline',
          routeTier: 'offline',
          rttUs: null,
          offlineQueuedCount: nextList.length,
          offlineUsedBytes: nextUsed,
        });
      }
      emitConnectionEvent({
        type: 'queue_updated',
        hostId,
        items: nextList.map((i) => ({ ...i })),
      });
      return { clientCmdId, item };
    },
    emitOfflineSkippedNotice: (
      hostId: string,
      restoredDraft: string,
      reason: import('./generated').OfflineSkipReason = 'turn_seq_stale',
    ) => {
      const snap = snapshotsByHost.get(hostId);
      const nextList: OfflineQueueItem[] = [];
      queueByHost.set(hostId, nextList);
      if (snap) {
        putSnapshot({
          ...snap,
          phase: 'ready',
          routeTier: 'tier0_ipc',
          rttUs: 100,
          offlineQueuedCount: 0,
          offlineUsedBytes: 0,
          statusError: null,
        });
      }
      emitConnectionEvent({
        type: 'queue_updated',
        hostId,
        items: [],
      });
      emitConnectionEvent({
        type: 'offline_command_skipped',
        notice: {
          hostId,
          hostAlias: snap?.hostAlias ?? DEFAULT_HOST_ALIAS,
          clientCmdId: nextCmdId(),
          reason,
          restoredDraft: restoredDraft || null,
          tsMs: Date.now(),
        },
      });
    },
    clearBufferedEvents,
    emitEvents: emitEventBatch,
    nextCmdId,
    getTaskMeta: (hostId: string, taskId: string) => {
      const task = (tasksByHost.get(hostId) ?? []).find((t) => t.taskId === taskId);
      if (!task) return null;
      const project = (projectsByHost.get(hostId) ?? []).find(
        (p) => p.projectId === task.projectId,
      );
      return {
        title: task.title,
        branchName: task.branchName ?? task.baseBranch ?? 'main',
        baseBranch: task.baseBranch ?? project?.defaultBranch ?? 'main',
        repoSlug: project?.githubRepo ?? 'GOD-OF-PPT/cc-agent-rs',
        deployCommand: project?.deployCommand ?? null,
      };
    },
    markTaskCompleted: (hostId: string, taskId: string) => {
      const list = tasksByHost.get(hostId) ?? [];
      if (!list.some((t) => t.taskId === taskId)) return;
      const now = Date.now();
      tasksByHost.set(
        hostId,
        list.map((t) => (t.taskId === taskId ? { ...t, status: 'completed' as const, updatedAtMs: now } : t)),
      );
    },
    getTaskTriple: (hostId: string, taskId: string) => {
      const task = (tasksByHost.get(hostId) ?? []).find((t) => t.taskId === taskId);
      return task ? { ...task.defaultTriple } : null;
    },
    isHarnessAuthReady: (hostId: string, harness: 'claude' | 'agy') => {
      const override = harnessAuthOverrideByHost.get(hostId)?.[harness];
      if (override) {
        return override.installed && override.authState === 'ready';
      }
      const existing = doctorByHost.get(hostId);
      if (!existing) return true;
      try {
        const items = JSON.parse(existing.toolsJson) as HostToolProbeItem[];
        const found = items.find((i) => i.tool === harness);
        return found ? found.installed && found.authState === 'ready' : false;
      } catch {
        return true;
      }
    },
    setHarnessAuthState: (
      hostId: string,
      harness: HarnessKind,
      authState: HostToolAuthState,
      installed = true,
    ) => {
      applyHarnessAuthOverride(hostId, harness, authState, installed);
    },
    setHarnessChannels: (
      hostId: string,
      harness: HarnessKind,
      channels: HarnessChannelDescriptor[],
    ) => {
      applyHarnessChannelsOverride(hostId, harness, channels);
    },
  });

  function applyHarnessChannelsOverride(
    hostId: string,
    harness: HarnessKind,
    channels: HarnessChannelDescriptor[],
  ): void {
    const map = channelsOverrideByHost.get(hostId) ?? {};
    map[harness] = channels.map((c) => ({ ...c, harness }));
    channelsOverrideByHost.set(hostId, map);

    const existing = doctorByHost.get(hostId);
    const now = Date.now();
    const resolvedChannels = resolveChannelsForHost(hostId);
    const nextReport: HostDoctorReport = {
      hostId,
      serviceActive: existing?.serviceActive ?? true,
      toolsJson: existing?.toolsJson ?? JSON.stringify(makeHealthyDoctorTools()),
      checkedAtMs: now,
      discoveredModels:
        existing?.discoveredModels ??
        discoveredModelsOverrideByHost.get(hostId) ??
        makeDefaultDiscoveredModels(true),
      channels: resolvedChannels,
    };
    doctorByHost.set(hostId, nextReport);
    emitEventBatch(hostId, [
      {
        hostId,
        eventSeq: ++doctorEventSeq,
        projectId: null,
        taskId: null,
        sessionId: null,
        tsMs: now,
        causalityCmdId: null,
        event: {
          kind: 'host_doctor_updated',
          tools_json: nextReport.toolsJson,
          service_active: nextReport.serviceActive,
          discovered_models: nextReport.discoveredModels,
          channels: resolvedChannels,
        },
      },
    ]);
  }

  function applyHarnessAuthOverride(
    hostId: string,
    harness: HarnessKind,
    authState: HostToolAuthState,
    installed = true,
  ): void {
    const hostOverrides = harnessAuthOverrideByHost.get(hostId) ?? {};
    hostOverrides[harness] = { installed, authState };
    harnessAuthOverrideByHost.set(hostId, hostOverrides);

    const existing = doctorByHost.get(hostId);
    const baseTools: HostToolProbeItem[] = (() => {
      if (existing?.toolsJson) {
        try {
          const parsed = JSON.parse(existing.toolsJson) as HostToolProbeItem[];
          if (Array.isArray(parsed) && parsed.length > 0) return parsed;
        } catch {
          // Fallback to healthy defaults
        }
      }
      return makeHealthyDoctorTools();
    })();
    const binaryByHarness: Record<HarnessKind, string> = {
      claude: '/opt/homebrew/bin/claude',
      codex: '/opt/homebrew/bin/codex',
      agy: '/usr/local/bin/agy',
      droid: '/Users/gordon/.local/bin/droid',
    };
    const versionByHarness: Record<HarnessKind, string> = {
      claude: '2.1.40',
      codex: '0.171.0',
      agy: '1.8.2',
      droid: '0.228.0',
    };
    const installHintByHarness: Record<HarnessKind, string> = {
      claude: 'npm install -g @anthropic-ai/claude-code',
      codex: 'npm install -g @openai/codex',
      agy: 'brew install --cask antigravity',
      droid: 'curl -fsSL https://app.factory.ai/cli | sh',
    };
    const authHintByHarness: Record<HarnessKind, string> = {
      claude: 'claude login',
      codex: 'codex login',
      agy: 'agy login',
      droid: 'droid login',
    };
    const updatedTools = baseTools.map((item) => {
      if (item.tool !== harness) return item;
      return {
        ...item,
        installed,
        binaryPath: installed ? item.binaryPath ?? binaryByHarness[harness] : null,
        version: installed ? item.version ?? versionByHarness[harness] : null,
        authState,
        installHint: installed ? null : installHintByHarness[harness],
        authHint: authState === 'ready' ? null : authHintByHarness[harness],
      };
    });
    const agyEntry = updatedTools.find((t) => t.tool === 'agy');
    const agyReady = Boolean(agyEntry?.installed && agyEntry.authState === 'ready');
    const discoveredModels =
      discoveredModelsOverrideByHost.get(hostId) ?? makeDefaultDiscoveredModels(agyReady);
    const resolvedChannels = resolveChannelsForHost(hostId);
    const now = Date.now();
    const nextReport: HostDoctorReport = {
      hostId,
      serviceActive: true,
      toolsJson: JSON.stringify(updatedTools),
      checkedAtMs: now,
      discoveredModels,
      channels: resolvedChannels,
    };
    doctorByHost.set(hostId, nextReport);
    emitEventBatch(hostId, [
      {
        hostId,
        eventSeq: ++doctorEventSeq,
        projectId: null,
        taskId: null,
        sessionId: null,
        tsMs: now,
        causalityCmdId: null,
        event: {
          kind: 'host_doctor_updated',
          tools_json: nextReport.toolsJson,
          service_active: nextReport.serviceActive,
          discovered_models: discoveredModels,
          channels: resolvedChannels,
        },
      },
    ]);
  }

  const bridge: ClientBridge = {
    mode: detectInitialForm() === 'mobile_pwa' ? 'mobile_pwa' : 'desktop_tauri',

    async listHosts(): Promise<HostSummary[]> {
      return hosts.map((h) => ({ ...h }));
    },

    async getHostDoctor(hostId: string): Promise<HostDoctorReport> {
      const existing = doctorByHost.get(hostId);
      if (existing) {
        return {
          ...existing,
          discoveredModels: existing.discoveredModels.map((m) => ({
            ...m,
            aliases: [...m.aliases],
            supportedEfforts: [...m.supportedEfforts],
          })),
          channels: (existing.channels ?? resolveChannelsForHost(hostId)).map((c) => ({ ...c })),
        };
      }
      const initial: HostDoctorReport = {
        hostId,
        serviceActive: true,
        toolsJson: JSON.stringify(makeHealthyDoctorTools()),
        checkedAtMs: Date.now() - 60_000,
        discoveredModels: discoveredModelsOverrideByHost.get(hostId) ?? makeDefaultDiscoveredModels(true),
        channels: resolveChannelsForHost(hostId),
      };
      doctorByHost.set(hostId, initial);
      return { ...initial };
    },

    async getSecurityPosture(hostId: string): Promise<SecurityPostureReport> {
      await delay(securityAuditLatencyMs);
      if (failNextSecurityAudit) {
        failNextSecurityAudit = false;
        throw makeError(
          'PAIRING_HOST_UNREACHABLE',
          '无法联系宿主机完成实时安全基线核验，请确认守护进程在线后重试',
          'retry_security_audit',
          '重试自检',
          snapshotsByHost.get(hostId)?.hostAlias ?? hostId,
        );
      }
      const existing = securityPostureByHost.get(hostId);
      const tight = existing ? existing.dataDirPermissionsTight : true;
      const snap = snapshotsByHost.get(hostId);
      const isOfflineHost = snap?.routeTier === 'offline' || snap?.phase === 'offline';
      const checkedAtMs = isOfflineHost && existing ? existing.checkedAtMs : Date.now();
      const report = buildFixtureSecurityPosture(hostId, tight, checkedAtMs);
      securityPostureByHost.set(hostId, report);
      return {
        ...report,
        checks: report.checks.map((c) => ({ ...c })),
      };
    },

    async previewV1ProjectImport(
      hostId: string,
      manifestPath: string,
    ): Promise<V1ProjectImportPreview> {
      const snap = snapshotsByHost.get(hostId);
      if (snap?.phase === 'incompatible_major') {
        throw makeError(
          'PROTOCOL_MAJOR_MISMATCH',
          '宿主机主版本不兼容，请先升级两端后再执行只读导入',
          'open_upgrade_guide',
          '查看升级指引',
          snap.hostAlias,
        );
      }
      if (snap?.routeTier === 'offline' || snap?.phase === 'offline') {
        throw makeError(
          'PAIRING_HOST_UNREACHABLE',
          '宿主机离线，恢复在线后可执行只读导入与切流签署',
          'retry_pairing_connect',
          '重试连接',
          snap.hostAlias,
        );
      }
      await delay(v1ImportLatencyMs);
      const trimmed = manifestPath.trim();
      const forcedErr = nextV1PreviewError;
      nextV1PreviewError = null;
      if (forcedErr === 'V1_MANIFEST_NOT_FOUND' || !trimmed || trimmed.includes('missing')) {
        throw makeError(
          'V1_MANIFEST_NOT_FOUND',
          '未找到指定的只读 v1 清单文件，请核对路径后重试',
          'edit_manifest_path',
          '修改路径',
          snap?.hostAlias ?? hostId,
        );
      }
      if (
        forcedErr === 'V1_MANIFEST_INVALID' ||
        trimmed.includes('corrupt') ||
        trimmed.includes('invalid')
      ) {
        throw makeError(
          'V1_MANIFEST_INVALID',
          'v1 项目清单 JSON 格式无效，请检查文件内容后重试',
          'edit_manifest_path',
          '修改路径',
          snap?.hostAlias ?? hostId,
        );
      }
      return {
        hostId,
        manifestPath: trimmed,
        readOnlyVerified: true,
        candidates: buildFixtureV1Candidates(hostId),
      };
    },

    async getBurnInCutoverReport(hostId: string): Promise<BurnInCutoverReport> {
      await delay(cutoverTelemetryLatencyMs);
      if (failNextBurnInRefresh) {
        failNextBurnInRefresh = false;
        throw makeError(
          'PAIRING_HOST_UNREACHABLE',
          '刷新 7 天影子压测遥测失败，请确认宿主机在线后重试',
          'retry_burnin_refresh',
          '重试刷新',
          snapshotsByHost.get(hostId)?.hostAlias ?? hostId,
        );
      }
      const snap = snapshotsByHost.get(hostId);
      const isOfflineHost = snap?.routeTier === 'offline' || snap?.phase === 'offline';
      const existing = burnInReportByHost.get(hostId);
      const ts = isOfflineHost && existing ? existing.generatedAtMs : Date.now();
      const report = buildFixtureBurnInReport(hostId, ts);
      burnInReportByHost.set(hostId, report);
      return {
        ...report,
        metrics: report.metrics.map((m) => ({ ...m })),
        goldenScenarios: report.goldenScenarios.map((g) => ({ ...g })),
      };
    },

    async getSelfEvolutionSnapshot(
      hostId: string,
      projectId?: string,
    ): Promise<SelfEvolutionSnapshotDto> {
      const snap = ensureFixtureSelfEvolution(hostId);
      const items = projectId
        ? snap.items.filter((it) => it.scope === 'global' || it.projectId === projectId)
        : snap.items;
      return {
        ...snap,
        config: {
          ...snap.config,
          primaryDistiller: snap.config.primaryDistiller ? { ...snap.config.primaryDistiller } : null,
          fallbackDistillers: snap.config.fallbackDistillers.map((t) => ({ ...t })),
        },
        items: items.map((it) => ({ ...it, triggerGlobs: [...it.triggerGlobs] })),
        recentEpisodes: snap.recentEpisodes.map((ep) => ({ ...ep })),
        turn1Bundle: computeFixtureTurn1Bundle(items),
        lastDistillation: snap.lastDistillation ? { ...snap.lastDistillation } : null,
        mgmSuggestion: snap.mgmSuggestion
          ? {
              ...snap.mgmSuggestion,
              recommendedTriple: { ...snap.mgmSuggestion.recommendedTriple },
            }
          : null,
      };
    },

    async listLearningRevisions(hostId: string, itemId: string): Promise<LearningRevisionDto[]> {
      return (learningRevisionsByHostItem.get(`${hostId}:${itemId}`) ?? []).map((r) => ({ ...r }));
    },

    async getOptimizationConsoleSnapshot(
      hostId: string,
      projectId: string,
    ): Promise<OptimizationConsoleSnapshotDto> {
      const snap = ensureFixtureOptimizationSnapshot(hostId, projectId);
      return {
        ...snap,
        config: {
          ...snap.config,
          roleOverrides: snap.config.roleOverrides.map((ro) => ({
            ...ro,
            triple: { ...ro.triple },
          })),
          fallbackTriples: snap.config.fallbackTriples.map((t) => ({ ...t })),
        },
        foundationBridge: {
          ...snap.foundationBridge,
          topGuardrailHints: [...snap.foundationBridge.topGuardrailHints],
        },
        featureNodes: snap.featureNodes.map((n) => ({
          ...n,
          allowedPaths: [...n.allowedPaths],
          failureBlacklist: [...n.failureBlacklist],
          microSpecs: n.microSpecs.map((s) => ({
            ...s,
            allowedPaths: [...s.allowedPaths],
            neighborInvariants: [...s.neighborInvariants],
            fastVerifyCommands: [...s.fastVerifyCommands],
          })),
        })),
        findings: snap.findings.map((f) => ({ ...f })),
        recentRuns: snap.recentRuns.map((r) => ({
          ...r,
          claimedFindingIds: [...r.claimedFindingIds],
          touchedPaths: [...r.touchedPaths],
          roleReceipts: r.roleReceipts.map((rc) => ({ ...rc, triple: { ...rc.triple } })),
        })),
        nextCandidate: snap.nextCandidate
          ? {
              ...snap.nextCandidate,
              claimedFindingIds: [...snap.nextCandidate.claimedFindingIds],
              failureBlacklist: [...snap.nextCandidate.failureBlacklist],
              foundationBridge: {
                ...snap.nextCandidate.foundationBridge,
                topGuardrailHints: [...snap.nextCandidate.foundationBridge.topGuardrailHints],
              },
            }
          : null,
      };
    },

    async initOptimizationFeatureTree(
      hostId: string,
      projectId: string,
      options?: { preferOfflineMailbox?: boolean },
    ): Promise<{ clientCmdId: string; queuedOffline: boolean }> {
      return bridge.sendCommand(
        hostId,
        { type: 'init_optimization_feature_tree', project_id: projectId },
        options,
      );
    },

    async updateOptimizationConfig(
      hostId: string,
      config: ProjectOptimizationConfigDto,
      options?: { preferOfflineMailbox?: boolean },
    ): Promise<{ clientCmdId: string; queuedOffline: boolean }> {
      return bridge.sendCommand(
        hostId,
        { type: 'update_optimization_config', config },
        options,
      );
    },

    async startOptimizationRun(
      hostId: string,
      input: StartOptimizationRunInput,
      options?: { preferOfflineMailbox?: boolean },
    ): Promise<{ clientCmdId: string; queuedOffline: boolean }> {
      return bridge.sendCommand(
        hostId,
        { type: 'start_optimization_run', input },
        options,
      );
    },

    async getOptimizationDiff(
      hostId: string,
      runId: string,
    ): Promise<OptimizationDiffResultDto> {
      const existing = optimizationDiffByHostRun.get(`${hostId}:${runId}`);
      if (existing) return { ...existing };
      const pid = optimizationRunProjectByHostRun.get(`${hostId}:${runId}`) ?? '';
      return {
        runId,
        projectId: pid,
        tier: 'offline_snapshot',
        truncated: false,
        byteLen: 0,
        unifiedDiff: '',
      };
    },

    async approveOptimizationMerge(
      hostId: string,
      runId: string,
      options?: { projectId?: string; preferOfflineMailbox?: boolean },
    ): Promise<{ clientCmdId: string; queuedOffline: boolean }> {
      const resolvedProjectId =
        options?.projectId ??
        optimizationRunProjectByHostRun.get(`${hostId}:${runId}`) ??
        (projectsByHost.get(hostId) ?? [])[0]?.projectId ??
        'proj-001';
      return bridge.sendCommand(
        hostId,
        {
          type: 'approve_optimization_merge',
          project_id: resolvedProjectId,
          run_id: runId,
        },
        options ? { preferOfflineMailbox: options.preferOfflineMailbox } : undefined,
      );
    },

    async discardOptimizationRun(
      hostId: string,
      runId: string,
      reason?: string,
      options?: { projectId?: string; preferOfflineMailbox?: boolean },
    ): Promise<{ clientCmdId: string; queuedOffline: boolean }> {
      const resolvedProjectId =
        options?.projectId ??
        optimizationRunProjectByHostRun.get(`${hostId}:${runId}`) ??
        (projectsByHost.get(hostId) ?? [])[0]?.projectId ??
        'proj-001';
      return bridge.sendCommand(
        hostId,
        {
          type: 'discard_optimization_run',
          project_id: resolvedProjectId,
          run_id: runId,
          reason: reason ?? null,
        },
        options ? { preferOfflineMailbox: options.preferOfflineMailbox } : undefined,
      );
    },

    async submitOptimizationFeedback(
      hostId: string,
      projectId: string,
      body: string,
      options?: {
        nodeKey?: string | null;
        filePath?: string | null;
        severity?: OptimizationFindingSeverity | null;
        preferOfflineMailbox?: boolean;
      },
    ): Promise<{ clientCmdId: string; queuedOffline: boolean }> {
      return bridge.sendCommand(
        hostId,
        {
          type: 'submit_optimization_feedback',
          project_id: projectId,
          node_key: options?.nodeKey ?? null,
          file_path: options?.filePath ?? null,
          severity: options?.severity ?? null,
          body,
        },
        options ? { preferOfflineMailbox: options.preferOfflineMailbox } : undefined,
      );
    },

    async getEffectiveSettings(hostId: string): Promise<EffectiveSettings> {
      const existing = settingsByHost.get(hostId);
      if (existing) return { ...existing, defaultTriple: { ...existing.defaultTriple } };
      const initial = makeDefaultEffectiveSettings(hostId);
      settingsByHost.set(hostId, initial);
      return { ...initial, defaultTriple: { ...initial.defaultTriple } };
    },

    async getTaskDetail(hostId: string, taskId: string): Promise<TaskDetail> {
      const hit = (tasksByHost.get(hostId) ?? []).find((t) => t.taskId === taskId);
      if (hit) {
        return { ...hit, defaultTriple: { ...hit.defaultTriple } };
      }
      throw makeError(
        'INTERNAL_ERROR',
        `未找到任务 ${taskId}`,
        'retry_operation',
        '重试操作',
        hostId,
      );
    },

    async listTasks(hostId: string, projectId?: string): Promise<TaskDetail[]> {
      const list = tasksByHost.get(hostId) ?? [];
      const filtered = projectId ? list.filter((t) => t.projectId === projectId) : list;
      return filtered.map((t) => ({ ...t, defaultTriple: { ...t.defaultTriple } }));
    },

    async listProjects(hostId: string): Promise<ProjectSummary[]> {
      return (projectsByHost.get(hostId) ?? []).map((p) => ({
        ...p,
        safeCommands: [...p.safeCommands],
        fallbackChain: (p.fallbackChain ?? []).map((t) => ({ ...t })),
      }));
    },

    async listQuotas(hostId: string): Promise<QuotaSnapshotDto[]> {
      return (quotasByHost.get(hostId) ?? []).map((q) => ({ ...q }));
    },

    async listTeamTemplates(hostId: string): Promise<TeamTemplateDto[]> {
      return ensureTeamTemplates(hostId).map((t) => cloneTeamTemplate(t));
    },

    async preflightProjectPath(hostId: string, rawPath: string): Promise<ProjectPathPreflight> {
      await delay(30);
      const expanded = rawPath.trim().startsWith('~/')
        ? `/Users/gordon/${rawPath.trim().slice(2)}`
        : rawPath.trim();
      const normalized = normalizeDisplayRepoPath(expanded);
      const fsMap = ensureVirtualFs(hostId);
      const entry = fsMap.get(normalized);
      const existing = (projectsByHost.get(hostId) ?? []).find((p) => p.repoPath === normalized);
      const suggestedName = normalized.split(/[\\/]/).filter(Boolean).pop() ?? null;
      return {
        normalizedPath: normalized,
        exists: Boolean(entry?.exists),
        isGitRepo: Boolean(entry?.isGitRepo),
        detectedBranch: entry?.isGitRepo ? entry.branch : null,
        existingProjectId: existing?.projectId ?? null,
        suggestedName,
      };
    },

    async pickHostLocalDirectory(): Promise<string | null> {
      return nextPickedDirectory;
    },

    async startPairingHandshake(
      codeOrUri: string,
      deviceAlias: string,
      clientForm: ClientForm,
    ): Promise<PairingChallenge> {
      const check = validatePairingCodeOrUri(codeOrUri);
      if (!check.valid || !check.parsed) {
        throw makeError(
          'PAIRING_TOKEN_EXPIRED',
          '请输入 8 位短配对码或完整 cc-agent://pair 链接',
          'reenter_pairing_code',
          '重新输入配对码',
          '目标宿主机',
        );
      }

      const token = check.parsed.normalizedToken;
      const errHostLabel = check.parsed.hostAlias ?? check.parsed.hostId ?? DEFAULT_HOST_ALIAS;
      const explicitSlotId = check.parsed.pairingSlotId ?? null;

      if (token === SLOW_SHORT_CODE) {
        await delay(slowDelayMs);
        throw makeError(
          'PAIRING_HOST_UNREACHABLE',
          '无法联系目标宿主机，请确认 cc-daemon 正在运行且网络畅通',
          'retry_pairing_connect',
          '重试连接',
          errHostLabel,
        );
      }

      await delay(handshakeLatencyMs);

      if (
        token === EXPIRED_SHORT_CODE ||
        slotBurned ||
        (explicitSlotId !== null && consumedSlotIds.has(explicitSlotId))
      ) {
        throw makeError(
          'PAIRING_TOKEN_EXPIRED',
          '配对码已失效（超 5 分钟或输错达上限），请在宿主机重新运行 cc-daemon pair',
          'reenter_pairing_code',
          '重新输入配对码',
          errHostLabel,
        );
      }

      if (token === UNREACHABLE_SHORT_CODE) {
        throw makeError(
          'PAIRING_HOST_UNREACHABLE',
          '无法联系目标宿主机，请确认 cc-daemon 正在运行且网络畅通',
          'retry_pairing_connect',
          '重试连接',
          errHostLabel,
        );
      }

      if (token !== VALID_SHORT_CODE) {
        wrongCodeStrikes += 1;
        if (wrongCodeStrikes >= 3) {
          slotBurned = true;
          throw makeError(
            'PAIRING_TOKEN_EXPIRED',
            '配对码已失效（超 5 分钟或输错达上限），请在宿主机重新运行 cc-daemon pair',
            'reenter_pairing_code',
            '重新输入配对码',
            errHostLabel,
          );
        }
        const remaining = 3 - wrongCodeStrikes;
        throw makeError(
          'PAIRING_TOKEN_EXPIRED',
          `配对码不匹配（剩余 ${remaining} 次尝试，连续输错 3 次将立即作废）`,
          'reenter_pairing_code',
          '重新输入配对码',
          errHostLabel,
        );
      }

      const hostId = check.parsed.hostId ?? DEFAULT_HOST_ID;
      const hostAlias = check.parsed.hostAlias ?? DEFAULT_HOST_ALIAS;
      const expiresAtMs = Date.now() + 5 * 60 * 1000;
      const sessionId = `psess-${Date.now()}`;

      pendingPairing = {
        sessionId,
        hostId,
        hostAlias,
        deviceAlias: deviceAlias.trim(),
        clientForm,
        slotKey: explicitSlotId,
        token,
        sasCode: '482917',
        expiresAtMs,
      };

      return {
        pairingSessionId: sessionId,
        hostId,
        hostAlias,
        hostEd25519PubHex: '11'.repeat(32),
        hostX25519PubHex: '22'.repeat(32),
        sasCode: '482917',
        expiresAtMs,
      };
    },

    async abortPairingHandshake(
      pairingSessionId: string,
      _reason: 'sas_mismatch' | 'user_cancelled',
    ): Promise<void> {
      if (pendingPairing?.sessionId === pairingSessionId) {
        pendingPairing = null;
      }
    },

    async listAuthorizedClients(hostId: string): Promise<AuthorizedClientSummary[]> {
      return (clientsByHost.get(hostId) ?? []).map((c) => ({ ...c }));
    },

    subscribePairingEvents(onEvent: (event: PairingHostEvent) => void): () => void {
      pairingListeners.add(onEvent);
      return () => {
        pairingListeners.delete(onEvent);
      };
    },

    async getConnectionSnapshot(hostId: string): Promise<HostConnectionSnapshot> {
      const existing = snapshotsByHost.get(hostId);
      if (existing) return { ...existing };
      const host = hosts.find((h) => h.hostId === hostId);
      const snap = makeHealthySnapshot(hostId, host?.alias ?? DEFAULT_HOST_ALIAS);
      snapshotsByHost.set(hostId, snap);
      return { ...snap };
    },

    async reconnectHostNow(hostId: string): Promise<HostConnectionSnapshot> {
      const epochBefore = fixtureResetEpoch;
      const prev =
        snapshotsByHost.get(hostId) ??
        makeHealthySnapshot(hostId, hosts.find((h) => h.hostId === hostId)?.alias ?? hostId);
      if (prev.phase === 'incompatible_major') {
        return { ...prev };
      }

      putSnapshot({ ...prev, phase: 'reconnecting' });
      await delay(reconnectLatencyMs);
      if (fixtureResetEpoch !== epochBefore || !hosts.some((h) => h.hostId === hostId)) {
        return {
          ...prev,
          phase: 'offline',
          routeTier: 'offline',
          rttUs: null,
          statusError: null,
        };
      }

      const nextTier: RouteTier =
        prev.routeTier === 'offline'
          ? 'tier2_p2p_quic'
          : prev.routeTier === 'tier3_relay_wss'
            ? 'tier2_p2p_quic'
            : prev.routeTier;
      const nextRttUs =
        nextTier === 'tier0_ipc' ? 100 : nextTier === 'tier1_lan_quic' ? 1_200 : 18_000;
      const restored: HostConnectionSnapshot = {
        ...prev,
        phase: 'ready',
        routeTier: nextTier,
        rttUs: nextRttUs,
        lastEventSeq: prev.lastEventSeq + 1,
        statusError: null,
      };
      putSnapshot(restored);
      return { ...restored };
    },

    async probeLanDirect(hostId: string): Promise<HostConnectionSnapshot> {
      const epochBefore = fixtureResetEpoch;
      const prev =
        snapshotsByHost.get(hostId) ??
        makeHealthySnapshot(hostId, hosts.find((h) => h.hostId === hostId)?.alias ?? hostId);
      if (
        prev.phase === 'offline' ||
        prev.phase === 'incompatible_major' ||
        !prev.capabilities.supportsStr0mLan
      ) {
        return { ...prev };
      }
      await delay(lanProbeLatencyMs);
      if (fixtureResetEpoch !== epochBefore || !hosts.some((h) => h.hostId === hostId)) {
        return {
          ...prev,
          phase: 'offline',
          routeTier: 'offline',
          rttUs: null,
          statusError: null,
        };
      }
      const latest = snapshotsByHost.get(hostId) ?? prev;
      if (!lanDirectAvailable) {
        // Make-Before-Break: keep active WSS intact without error banner
        return { ...latest };
      }
      const upgraded: HostConnectionSnapshot = {
        ...latest,
        phase: 'ready',
        routeTier: 'tier1_lan_quic',
        lanTransportKind: 'str0m_webrtc',
        rttUs: 1_400,
        relayBytesOffloaded: (latest.relayBytesOffloaded ?? 0) + 49_152,
        statusError: null,
      };
      putSnapshot(upgraded);
      return { ...upgraded };
    },

    async resetLocalDeviceCache(): Promise<void> {
      fixtureResetEpoch += 1;
      hosts = [];
      clientsByHost.clear();
      snapshotsByHost.clear();
      queueByHost.clear();
      doctorByHost.clear();
      securityPostureByHost.clear();
      revokedDeviceCountByHost.clear();
      burnInReportByHost.clear();
      burnInBlockedByHost.clear();
      burnInSignOffByHost.clear();
      v1ManifestCandidatesByHost.clear();
      settingsByHost.clear();
      projectsByHost.clear();
      tasksByHost.clear();
      quotasByHost.clear();
      teamTemplatesByHost.clear();
      bufferedEventsByHost.clear();
      taskAssetsByScope.clear();
      cronJobsByHost.clear();
      pendingApprovalsByHost.clear();
      fixtureOwnedApprovalIds.clear();
      worktreeGcCandidatesByHost.clear();
      searchableEventsByHost.clear();
      hotOnlyCutoffSeqByHost.clear();
      lastTrayBadgeState = null;
    },

    async listOfflineQueue(hostId: string): Promise<OfflineQueueItem[]> {
      return (queueByHost.get(hostId) ?? []).map((item) => ({ ...item }));
    },

    subscribeConnectionEvents(onEvent: (event: ConnectionHostEvent) => void): () => void {
      connectionListeners.add(onEvent);
      return () => {
        connectionListeners.delete(onEvent);
      };
    },

    async fetchEventsBefore(
      hostId: string,
      taskId: string,
      beforeSeq: number,
      limit: number,
    ): Promise<EventEnvelope[]> {
      const engineEvents = await streamEngine.fetchEventsBefore(hostId, taskId, beforeSeq, limit);
      const indexed = (searchableEventsByHost.get(hostId) ?? []).filter(
        (ev) => ev.taskId === taskId && ev.eventSeq < beforeSeq,
      );
      if (indexed.length === 0) return engineEvents;
      const bySeq = new Map<number, EventEnvelope>();
      for (const ev of engineEvents) {
        bySeq.set(ev.eventSeq, ev);
      }
      for (const ev of indexed) {
        bySeq.set(ev.eventSeq, ev);
      }
      const merged = Array.from(bySeq.values()).sort((a, b) => a.eventSeq - b.eventSeq);
      return merged.slice(Math.max(0, merged.length - limit));
    },

    async sendCommand(
      hostId: string,
      command: ClientCommand,
      options?: { preferOfflineMailbox?: boolean },
    ) {
      if (revokedHostIds.has(hostId)) {
        throw makeError(
          'DEVICE_REVOKED',
          '此设备授权已被宿主机吊销，连接已断开',
          'repair_host',
          '重新配对宿主机',
          hostId,
        );
      }

      const snap = snapshotsByHost.get(hostId);
      if (snap?.phase === 'incompatible_major' && command.type !== 'revoke_offline_command') {
        throw (
          snap.statusError ??
          makeError(
            'PROTOCOL_MAJOR_MISMATCH',
            `客户端 (v${snap.clientProtocolMajor}.${snap.clientProtocolMinor}) 与宿主机 (v${snap.capabilities.protocolMajor}.${snap.capabilities.protocolMinor}) 主版本不兼容`,
            'open_upgrade_guide',
            '查看升级指引',
            snap.hostAlias,
          )
        );
      }

      if (command.type === 'revoke_offline_command') {
        await delay(revokeLatencyMs);
        const list = queueByHost.get(hostId) ?? [];
        const targetId = command.target_cmd_id;
        const wasConsumed = consumedOnNextRevoke.delete(targetId);
        const nextList = list.filter((item) => item.clientCmdId !== targetId);
        const usedBytes = nextList.reduce((sum, item) => sum + item.byteLen, 0);
        queueByHost.set(hostId, nextList);

        if (snap) {
          const updatedSnap: HostConnectionSnapshot = {
            ...snap,
            offlineQueuedCount: nextList.length,
            offlineUsedBytes: usedBytes,
            lastEventSeq: wasConsumed ? snap.lastEventSeq + 1 : snap.lastEventSeq,
            statusError:
              snap.statusError?.code === 'MAILBOX_QUOTA_EXCEEDED' && usedBytes < MAILBOX_QUOTA_BYTES
                ? null
                : snap.statusError,
          };
          putSnapshot(updatedSnap);
        }
        emitConnectionEvent({
          type: 'queue_updated',
          hostId,
          items: nextList.map((i) => ({ ...i })),
        });

        if (wasConsumed) {
          emitConnectionEvent({
            type: 'offline_command_consumed',
            hostId,
            clientCmdId: targetId,
            message: '宿主机已上线接收执行',
          });
          throw makeError(
            'OFFLINE_CMD_ALREADY_CONSUMED',
            '宿主机已上线接收执行该指令，无需撤回',
            'sync_latest_events',
            '同步最新状态',
            snap?.hostAlias ?? hostId,
          );
        }

        return {
          clientCmdId: `01950000-0000-7000-8000-${String(cmdCounter++).padStart(12, '0')}`,
          queuedOffline: false,
        };
      }

      if (command.type === 'revoke_authorized_client') {
        const list = clientsByHost.get(hostId) ?? [];
        const target = list.find((c) => c.clientPubkeyHex === command.client_pubkey_hex);
        if (!target) {
          throw makeError(
            'INTERNAL_ERROR',
            '目标授权设备不存在或已被吊销',
            'retry_operation',
            '重试操作',
            hostId,
          );
        }
        if (target.isCurrentDevice) {
          throw makeError(
            'INTERNAL_ERROR',
            '当前设备无法吊销自身，请使用其他已授权设备或宿主机终端吊销',
            'retry_operation',
            '我知道了',
            hostId,
          );
        }
        const nextList = list.filter((c) => c.clientPubkeyHex !== command.client_pubkey_hex);
        clientsByHost.set(hostId, nextList);
        revokedDeviceCountByHost.set(hostId, (revokedDeviceCountByHost.get(hostId) ?? 1) + 1);
        hosts = hosts.map((h) =>
          h.hostId === hostId ? { ...h, authorizedDeviceCount: nextList.length } : h,
        );
        const prevSec = securityPostureByHost.get(hostId);
        if (prevSec) {
          securityPostureByHost.set(
            hostId,
            buildFixtureSecurityPosture(hostId, prevSec.dataDirPermissionsTight, prevSec.checkedAtMs),
          );
        }
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: null,
            taskId: null,
            sessionId: null,
            tsMs: Date.now(),
            causalityCmdId: null,
            event: {
              kind: 'authorized_client_updated',
              client_pubkey_hex: target.clientPubkeyHex,
              device_alias: target.deviceAlias,
              client_form: target.clientForm,
              revoked: true,
            },
          },
        ]);
        return {
          clientCmdId: `01950000-0000-7000-8000-${String(cmdCounter++).padStart(12, '0')}`,
          queuedOffline: false,
        };
      }

      if (command.type === 'tighten_data_dir_permissions') {
        if (snap?.phase === 'incompatible_major') {
          throw makeError(
            'PROTOCOL_MAJOR_MISMATCH',
            '宿主机主版本不兼容，请先升级两端后再执行安全基线核验',
            'open_upgrade_guide',
            '查看升级指引',
            snap.hostAlias,
          );
        }
        if (snap?.routeTier === 'offline' || snap?.phase === 'offline') {
          throw makeError(
            'PAIRING_HOST_UNREACHABLE',
            '宿主机离线，恢复在线后可执行实时安全基线核验与目录权限收紧',
            'retry_pairing_connect',
            '重试连接',
            snap.hostAlias,
          );
        }
        await delay(securityAuditLatencyMs);
        if (failNextTightenWithChmod) {
          failNextTightenWithChmod = false;
          throw makeError(
            'DATA_DIR_CHMOD_FAILED',
            '无法自动收紧本地数据目录权限，请在宿主机手动调整',
            'copy_remediation_command',
            '复制修正命令',
            snap?.hostAlias ?? hostId,
          );
        }
        const now = Date.now();
        const tightenedReport = buildFixtureSecurityPosture(hostId, true, now);
        securityPostureByHost.set(hostId, tightenedReport);
        const cmdId = `01950000-0000-7000-8000-${String(cmdCounter++).padStart(12, '0')}`;
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: null,
            taskId: null,
            sessionId: null,
            tsMs: now,
            causalityCmdId: cmdId,
            event: {
              kind: 'security_posture_updated',
              report: {
                ...tightenedReport,
                checks: tightenedReport.checks.map((c) => ({ ...c })),
              },
            },
          },
        ]);
        return {
          clientCmdId: cmdId,
          queuedOffline: false,
        };
      }

      if (command.type === 'import_v1_projects') {
        if (snap?.phase === 'incompatible_major') {
          throw makeError(
            'PROTOCOL_MAJOR_MISMATCH',
            '宿主机主版本不兼容，请先升级两端后再执行只读导入',
            'open_upgrade_guide',
            '查看升级指引',
            snap.hostAlias,
          );
        }
        if (snap?.routeTier === 'offline' || snap?.phase === 'offline') {
          throw makeError(
            'PAIRING_HOST_UNREACHABLE',
            '宿主机离线，恢复在线后可执行只读导入与切流签署',
            'retry_pairing_connect',
            '重试连接',
            snap.hostAlias,
          );
        }
        await delay(v1ImportLatencyMs);
        const candidates = buildFixtureV1Candidates(hostId);
        const selectedSet = new Set(command.selected_repo_paths.map((p) => p.trim()));
        const existingList = [...(projectsByHost.get(hostId) ?? [])];
        const existingPaths = new Set(existingList.map((p) => p.repoPath));
        const cmdId = `01950000-0000-7000-8000-${String(cmdCounter++).padStart(12, '0')}`;
        const now = Date.now();
        const batch: EventEnvelope[] = [];
        let importedCount = 0;
        let skippedCount = 0;
        for (const cand of candidates) {
          if (!selectedSet.has(cand.repoPath)) continue;
          if (cand.status !== 'importable' || existingPaths.has(cand.repoPath)) {
            skippedCount += 1;
            continue;
          }
          const created: ProjectSummary = {
            projectId: `proj-v1-${projectCounter++}`,
            name: cand.name,
            repoPath: cand.repoPath,
            githubRepo: null,
            defaultBranch: cand.defaultBranch,
            safeCommands: [...cand.safeCommands],
            deployCommand: null,
            maxConcurrent: 3,
            fallbackChain: cloneDefaultProjectFallbackChain(),
            createdAtMs: now,
          };
          existingList.push(created);
          existingPaths.add(created.repoPath);
          importedCount += 1;
          batch.push({
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: created.projectId,
            taskId: null,
            sessionId: null,
            tsMs: now,
            causalityCmdId: cmdId,
            event: {
              kind: 'project_registered',
              project: created,
            },
          });
        }
        projectsByHost.set(hostId, existingList);
        batch.push({
          hostId,
          eventSeq: ++doctorEventSeq,
          projectId: null,
          taskId: null,
          sessionId: null,
          tsMs: now,
          causalityCmdId: cmdId,
          event: {
            kind: 'v1_projects_imported',
            imported_count: importedCount,
            skipped_count: skippedCount,
          },
        });
        emitEventBatch(hostId, batch);
        return {
          clientCmdId: cmdId,
          queuedOffline: false,
        };
      }

      if (command.type === 'record_cutover_sign_off') {
        if (snap?.phase === 'incompatible_major') {
          throw makeError(
            'PROTOCOL_MAJOR_MISMATCH',
            '宿主机主版本不兼容，请先升级两端后再签署切流',
            'open_upgrade_guide',
            '查看升级指引',
            snap.hostAlias,
          );
        }
        if (snap?.routeTier === 'offline' || snap?.phase === 'offline') {
          throw makeError(
            'PAIRING_HOST_UNREACHABLE',
            '宿主机离线，恢复在线后可执行只读导入与切流签署',
            'retry_pairing_connect',
            '重试连接',
            snap.hostAlias,
          );
        }
        await delay(cutoverTelemetryLatencyMs);
        const now = Date.now();
        const current = buildFixtureBurnInReport(hostId, now);
        if (!current.readyForCutover) {
          throw makeError(
            'CUTOVER_GATES_INCOMPLETE',
            '尚有必选验收门禁未通过，暂不可签署正式切流',
            'view_failed_gates',
            '查看未通过项',
            snap?.hostAlias ?? hostId,
          );
        }
        const trimmedNote = command.note?.trim() ? command.note.trim() : null;
        burnInSignOffByHost.set(hostId, { signedOffAtMs: now, note: trimmedNote });
        const updatedReport = buildFixtureBurnInReport(hostId, now);
        burnInReportByHost.set(hostId, updatedReport);
        const cmdId = `01950000-0000-7000-8000-${String(cmdCounter++).padStart(12, '0')}`;
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: null,
            taskId: null,
            sessionId: null,
            tsMs: now,
            causalityCmdId: cmdId,
            event: {
              kind: 'cutover_sign_off_updated',
              signed_off_at_ms: now,
              checklist_digest_blake3: command.checklist_digest_blake3,
              note: trimmedNote,
            },
          },
        ]);
        return {
          clientCmdId: cmdId,
          queuedOffline: false,
        };
      }

      if (command.type === 'update_self_evolution_config') {
        const now = Date.now();
        const cmdId = `01950000-0000-7000-8000-${String(cmdCounter++).padStart(12, '0')}`;
        if (snap?.routeTier === 'offline' || snap?.phase === 'offline' || options?.preferOfflineMailbox) {
          const item: OfflineQueueItem = {
            clientCmdId: cmdId,
            hostId,
            summaryLabel: '更新自进化洗炼轮转配置',
            byteLen: 512,
            createdAtMs: now,
            expiresAtMs: now + 72 * 3_600_000,
            taskId: null,
          };
          queueByHost.set(hostId, [...(queueByHost.get(hostId) ?? []), item]);
          return { clientCmdId: cmdId, queuedOffline: true };
        }
        if (command.config.fallbackDistillers.length > 5) {
          throw makeError(
            'INVALID_HOST_SETTINGS',
            '备选轮转链最多配置 5 个模型槽位',
            'edit_settings',
            '修正轮转配置',
            snap?.hostAlias ?? hostId,
          );
        }
        const cur = ensureFixtureSelfEvolution(hostId);
        const nextCfg = { ...command.config, updatedAtMs: now };
        selfEvolutionByHost.set(hostId, { ...cur, config: nextCfg });
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: null,
            taskId: null,
            sessionId: null,
            tsMs: now,
            causalityCmdId: cmdId,
            event: { kind: 'self_evolution_config_updated', config: nextCfg },
          },
        ]);
        return { clientCmdId: cmdId, queuedOffline: false };
      }

      if (command.type === 'trigger_memory_distillation') {
        const now = Date.now();
        const cmdId = `01950000-0000-7000-8000-${String(cmdCounter++).padStart(12, '0')}`;
        if (snap?.routeTier === 'offline' || snap?.phase === 'offline' || options?.preferOfflineMailbox) {
          const item: OfflineQueueItem = {
            clientCmdId: cmdId,
            hostId,
            summaryLabel: '触发个人自进化记忆洗炼',
            byteLen: 256,
            createdAtMs: now,
            expiresAtMs: now + 72 * 3_600_000,
            taskId: null,
          };
          queueByHost.set(hostId, [...(queueByHost.get(hostId) ?? []), item]);
          return { clientCmdId: cmdId, queuedOffline: true };
        }
        const cur = ensureFixtureSelfEvolution(hostId);
        const pending = cur.recentEpisodes.filter((e) => e.status === 'pending');
        const triple = cur.config.primaryDistiller ?? {
          harness: 'claude' as const,
          modelId: 'claude-sonnet-4-6',
          effort: 'medium' as const,
        };
        const summary = {
          runId: `dist-${now}`,
          trigger: 'manual_immediate' as const,
          status: pending.length > 0 ? ('completed' as const) : ('noop_empty' as const),
          selectedTriple: triple,
          tierUsed: 1,
          carrierTaskId: 'sys-mem-distiller-fixture',
          carrierTurnCount: 1,
          rotatedHandoff: false,
          processedEpisodes: pending.length,
          upsertedItems: pending.length > 0 ? 1 : 0,
          pendingEpisodesRemaining: 0,
          stageLabel:
            pending.length > 0
              ? `已通过主槽位洗炼 ${pending.length} 条物料，沉淀 1 条记忆`
              : '当前暂无待洗炼物料',
          errorCode: null,
          startedAtMs: now,
          completedAtMs: now + 20,
        };
        const nextEpisodes = cur.recentEpisodes.map((e) =>
          e.status === 'pending' ? { ...e, status: 'distilled' as const } : e,
        );
        selfEvolutionByHost.set(hostId, {
          ...cur,
          recentEpisodes: nextEpisodes,
          pendingEpisodeCount: 0,
          pendingWeightSum: 0,
          distillationInFlight: false,
          lastDistillation: summary,
        });
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: null,
            taskId: null,
            sessionId: null,
            tsMs: now,
            causalityCmdId: cmdId,
            event: { kind: 'memory_distillation_completed', summary },
          },
        ]);
        return { clientCmdId: cmdId, queuedOffline: false };
      }

      if (command.type === 'init_optimization_feature_tree') {
        const now = Date.now();
        const cmdId = nextCmdId();
        const hostAlias = snap?.hostAlias ?? DEFAULT_HOST_ALIAS;
        if (snap?.routeTier === 'offline' || snap?.phase === 'offline' || options?.preferOfflineMailbox) {
          const item: OfflineQueueItem = {
            clientCmdId: cmdId,
            hostId,
            summaryLabel: '初始化项目自优化三级功能树',
            byteLen: 256,
            createdAtMs: now,
            expiresAtMs: now + MAILBOX_TTL_MS,
            taskId: null,
          };
          const nextQueue = [...(queueByHost.get(hostId) ?? []), item];
          queueByHost.set(hostId, nextQueue);
          emitConnectionEvent({ type: 'queue_updated', hostId, items: nextQueue.map((i) => ({ ...i })) });
          return { clientCmdId: cmdId, queuedOffline: true };
        }
        const cur = ensureFixtureOptimizationSnapshot(hostId, command.project_id);
        const nodes = buildFixtureThreeLevelFeatureTree(command.project_id, now);
        const foundationBridge = computeFixtureFoundationBridge(hostId, command.project_id);
        const nextSnap: OptimizationConsoleSnapshotDto = {
          ...cur,
          featureNodes: nodes,
          foundationBridge,
          nextCandidate: computeFixtureNextCandidate(nodes, foundationBridge, now),
        };
        optimizationByHostProject.set(`${hostId}:${command.project_id}`, nextSnap);
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: command.project_id,
            taskId: null,
            sessionId: null,
            tsMs: now,
            causalityCmdId: cmdId,
            event: {
              kind: 'optimization_feature_tree_updated',
              project_id: command.project_id,
              node_count: nodes.length,
            },
          },
        ]);
        if (!hostAlias) {
          // noop keep hostAlias used
        }
        return { clientCmdId: cmdId, queuedOffline: false };
      }

      if (command.type === 'update_optimization_config') {
        const now = Date.now();
        const cmdId = nextCmdId();
        if (snap?.routeTier === 'offline' || snap?.phase === 'offline' || options?.preferOfflineMailbox) {
          const item: OfflineQueueItem = {
            clientCmdId: cmdId,
            hostId,
            summaryLabel: '更新项目自优化模型与调度配置',
            byteLen: 384,
            createdAtMs: now,
            expiresAtMs: now + MAILBOX_TTL_MS,
            taskId: null,
          };
          const nextQueue = [...(queueByHost.get(hostId) ?? []), item];
          queueByHost.set(hostId, nextQueue);
          emitConnectionEvent({ type: 'queue_updated', hostId, items: nextQueue.map((i) => ({ ...i })) });
          return { clientCmdId: cmdId, queuedOffline: true };
        }
        const cfg = { ...command.config, updatedAtMs: now };
        const cur = ensureFixtureOptimizationSnapshot(hostId, cfg.projectId);
        optimizationByHostProject.set(`${hostId}:${cfg.projectId}`, { ...cur, config: cfg });
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: cfg.projectId,
            taskId: null,
            sessionId: null,
            tsMs: now,
            causalityCmdId: cmdId,
            event: { kind: 'optimization_config_updated', config: cfg },
          },
        ]);
        return { clientCmdId: cmdId, queuedOffline: false };
      }

      if (command.type === 'submit_optimization_feedback') {
        const now = Date.now();
        const cmdId = nextCmdId();
        const hostAlias = snap?.hostAlias ?? DEFAULT_HOST_ALIAS;
        if (command.body.trim().length === 0) {
          throw makeError(
            'INVALID_PROJECT_CONFIG',
            '请输入反馈内容后再提交至项目自优化问题池',
            'retry_operation',
            '重新填写',
            hostAlias,
          );
        }
        if (snap?.routeTier === 'offline' || snap?.phase === 'offline' || options?.preferOfflineMailbox) {
          const item: OfflineQueueItem = {
            clientCmdId: cmdId,
            hostId,
            summaryLabel: '提交 /feedback 至项目自优化问题池',
            byteLen: 320,
            createdAtMs: now,
            expiresAtMs: now + MAILBOX_TTL_MS,
            taskId: null,
          };
          const nextQueue = [...(queueByHost.get(hostId) ?? []), item];
          queueByHost.set(hostId, nextQueue);
          emitConnectionEvent({ type: 'queue_updated', hostId, items: nextQueue.map((i) => ({ ...i })) });
          return { clientCmdId: cmdId, queuedOffline: true };
        }
        const cur = ensureFixtureOptimizationSnapshot(hostId, command.project_id);
        const nodeKey =
          command.node_key ??
          cur.nextCandidate?.nodeKey ??
          cur.featureNodes.find((n) => n.level === 3)?.nodeKey ??
          'l3-inbox-merge-card';
        const finding: OptimizationFindingDto = {
          findingId: `find-fb-${optFindingCounter++}`,
          projectId: command.project_id,
          nodeKey,
          filePath: command.file_path?.trim() || 'apps/client/src/features/optimizer/ProjectOptimizationOverlay.tsx',
          fingerprint: `fp-fb-${now}`,
          severity: command.severity ?? 'medium',
          source: 'user_feedback',
          title: command.body.trim().slice(0, 80),
          evidence: command.body.trim(),
          status: 'open',
          claimedByRunId: null,
          attemptCount: 0,
          createdAtMs: now,
          updatedAtMs: now,
        };
        optimizationByHostProject.set(`${hostId}:${command.project_id}`, {
          ...cur,
          findings: [finding, ...cur.findings],
        });
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: command.project_id,
            taskId: null,
            sessionId: null,
            tsMs: now,
            causalityCmdId: cmdId,
            event: {
              kind: 'optimization_finding_upserted',
              finding,
              deduplicated: false,
            },
          },
        ]);
        return { clientCmdId: cmdId, queuedOffline: false };
      }

      if (command.type === 'start_optimization_run') {
        const now = Date.now();
        const cmdId = nextCmdId();
        const hostAlias = snap?.hostAlias ?? DEFAULT_HOST_ALIAS;
        const { projectId, targetNodeKey, force } = command.input;
        if (snap?.routeTier === 'offline' || snap?.phase === 'offline' || options?.preferOfflineMailbox) {
          const item: OfflineQueueItem = {
            clientCmdId: cmdId,
            hostId,
            summaryLabel: '启动项目自优化隔离沙箱巡检',
            byteLen: 320,
            createdAtMs: now,
            expiresAtMs: now + MAILBOX_TTL_MS,
            taskId: null,
          };
          const nextQueue = [...(queueByHost.get(hostId) ?? []), item];
          queueByHost.set(hostId, nextQueue);
          emitConnectionEvent({ type: 'queue_updated', hostId, items: nextQueue.map((i) => ({ ...i })) });
          return { clientCmdId: cmdId, queuedOffline: true };
        }
        const cur = ensureFixtureOptimizationSnapshot(hostId, projectId);
        const chosenNode =
          (targetNodeKey
            ? cur.featureNodes.find((n) => n.nodeKey === targetNodeKey)
            : cur.featureNodes.find((n) => n.nodeKey === cur.nextCandidate?.nodeKey)) ??
          cur.featureNodes.find((n) => n.level === 3);
        if (!chosenNode) {
          throw makeError(
            'INVALID_PROJECT_CONFIG',
            '当前项目尚未建立三级功能树，请先初始化功能树后再启动巡检',
            'retry_operation',
            '初始化功能树',
            hostAlias,
          );
        }
        const inHealthyCd = Boolean(
          chosenNode.healthyCooldownUntilMs && chosenNode.healthyCooldownUntilMs > now,
        );
        const inFailCd = Boolean(
          chosenNode.failureCooldownUntilMs && chosenNode.failureCooldownUntilMs > now,
        );
        if (!force && (inHealthyCd || inFailCd || optimizerScenarioMode === 'cooldown')) {
          const until = chosenNode.failureCooldownUntilMs ?? chosenNode.healthyCooldownUntilMs ?? now + 18 * 3_600_000;
          const remainHours = Math.max(1, Math.ceil((until - now) / 3_600_000));
          throw makeError(
            'OPTIMIZER_NODE_IN_COOLDOWN',
            `切片「${chosenNode.title}」处于退避冷却期（剩余 ${remainHours}h），可切换冷区切片或强制立即巡检`,
            'switch_cold_optimization_slice',
            '切换冷区切片',
            hostAlias,
          );
        }

        const runId = `opt-run-${projectId}-${optRunCounter++}`;
        optimizationRunProjectByHostRun.set(`${hostId}:${runId}`, projectId);
        const parentL2 = cur.featureNodes.find((n) => n.nodeKey === chosenNode.parentKey);
        const parentL1Key = parentL2?.parentKey ?? null;

        if (optimizerScenarioMode === 'gate_failed') {
          const rootCause =
            'Gate 4 确定性快检未通过：error[E0308] mismatched types in crates/cc-engine/src/optimizer_gates.rs:214';
          const failedRun: OptimizationRunDto = {
            runId,
            projectId,
            nodeKey: chosenNode.nodeKey,
            parentL2Key: chosenNode.parentKey,
            parentL1Key,
            surfaceKind: chosenNode.surfaceKind,
            archConsolidation: false,
            baselineState: 'synced',
            baseCommitSha: 'aca0b0ee79f8',
            worktreeBranch: `opt/${runId}`,
            disposition: 'gate_failed',
            currentRole: 'tester',
            reworkRound: 2,
            claimedFindingIds: [],
            touchedPaths: chosenNode.allowedPaths.slice(0, 1),
            roleReceipts: makeSixRoleGreenReceipts(now).slice(0, 5).map((r) =>
              r.role === 'tester'
                ? { ...r, status: 'failed', summary: 'Gate 4 编译校验失败（已达最大返工 2 轮）' }
                : r,
            ),
            gateEvaluation: {
              ...makeAllGreenFourGates(),
              allPassed: false,
              checks: makeAllGreenFourGates().checks.map((c) =>
                c.gateNo === 4
                  ? { ...c, passed: false, detail: `cargo test 失败（exit=101）：${rootCause}` }
                  : c,
              ),
              rootCauseExcerpt: rootCause,
            },
            hasDiffSnapshot: true,
            mergeCommitSha: null,
            pendingApprovalId: null,
            rootCauseExcerpt: rootCause,
            errorCode: 'OPTIMIZER_GATE_FAILED',
            lastHeartbeatMs: now,
            startedAtMs: now - 4_500,
            completedAtMs: now,
          };
          optimizationDiffByHostRun.set(`${hostId}:${runId}`, {
            runId,
            projectId,
            tier: 'offline_snapshot',
            truncated: false,
            byteLen: 180,
            unifiedDiff: `diff --git a/${chosenNode.allowedPaths[0] ?? 'src/lib.rs'} b/${chosenNode.allowedPaths[0] ?? 'src/lib.rs'}\n@@ -212,3 +212,4 @@\n- let limit: usize = 300;\n+ let limit: u32 = "300"; // Gate 4 拦截示例`,
          });
          optimizationByHostProject.set(`${hostId}:${projectId}`, {
            ...cur,
            recentRuns: [failedRun, ...cur.recentRuns].slice(0, 20),
            runInFlight: false,
          });
          emitEventBatch(hostId, [
            {
              hostId,
              eventSeq: ++doctorEventSeq,
              projectId,
              taskId: null,
              sessionId: null,
              tsMs: now,
              causalityCmdId: cmdId,
              event: { kind: 'optimization_run_updated', run: failedRun },
            },
          ]);
          return { clientCmdId: cmdId, queuedOffline: false };
        }

        if (optimizerScenarioMode === 'readonly_mutated') {
          const mutatedRun: OptimizationRunDto = {
            runId,
            projectId,
            nodeKey: chosenNode.nodeKey,
            parentL2Key: chosenNode.parentKey,
            parentL1Key,
            surfaceKind: chosenNode.surfaceKind,
            archConsolidation: false,
            baselineState: 'synced',
            baseCommitSha: 'aca0b0ee79f8',
            worktreeBranch: `opt/${runId}`,
            disposition: 'readonly_mutated',
            currentRole: 'scanner',
            reworkRound: 0,
            claimedFindingIds: [],
            touchedPaths: [],
            roleReceipts: [
              {
                role: 'scanner',
                status: 'mutated_violation',
                triple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'medium' },
                tierUsed: 1,
                reworkRound: 0,
                incrementalHunksOnly: false,
                blake3Before: 'b3a100001111',
                blake3After: 'b3deadbeef00',
                outputBytes: 820,
                summary: '检测到只读角色 Scanner 修改了隔离工作树（BLAKE3 校验不一致），已安全回滚',
                startedAtMs: now - 900,
                completedAtMs: now,
              },
            ],
            gateEvaluation: null,
            hasDiffSnapshot: false,
            mergeCommitSha: null,
            pendingApprovalId: null,
            rootCauseExcerpt: '只读角色 Scanner 发生工作树漂移（BLAKE3 校验失败），已自动重置沙箱',
            errorCode: 'OPTIMIZER_READONLY_ROLE_MUTATED',
            lastHeartbeatMs: now,
            startedAtMs: now - 1_000,
            completedAtMs: now,
          };
          optimizationByHostProject.set(`${hostId}:${projectId}`, {
            ...cur,
            recentRuns: [mutatedRun, ...cur.recentRuns].slice(0, 20),
            runInFlight: false,
          });
          emitEventBatch(hostId, [
            {
              hostId,
              eventSeq: ++doctorEventSeq,
              projectId,
              taskId: null,
              sessionId: null,
              tsMs: now,
              causalityCmdId: cmdId,
              event: { kind: 'optimization_run_updated', run: mutatedRun },
            },
          ]);
          return { clientCmdId: cmdId, queuedOffline: false };
        }

        if (optimizerScenarioMode === 'approval') {
          const approvalId = `appr-opt-${optRunCounter}`;
          const runningWithApproval: OptimizationRunDto = {
            runId,
            projectId,
            nodeKey: chosenNode.nodeKey,
            parentL2Key: chosenNode.parentKey,
            parentL1Key,
            surfaceKind: chosenNode.surfaceKind,
            archConsolidation: false,
            baselineState: 'synced',
            baseCommitSha: 'aca0b0ee79f8',
            worktreeBranch: `opt/${runId}`,
            disposition: 'running',
            currentRole: 'implementer',
            reworkRound: 0,
            claimedFindingIds: [],
            touchedPaths: chosenNode.allowedPaths.slice(0, 1),
            roleReceipts: makeSixRoleGreenReceipts(now).slice(0, 2),
            gateEvaluation: null,
            hasDiffSnapshot: true,
            mergeCommitSha: null,
            pendingApprovalId: approvalId,
            rootCauseExcerpt: null,
            errorCode: null,
            lastHeartbeatMs: now,
            startedAtMs: now - 3_200,
            completedAtMs: null,
          };
          const liveApprovalDiff = Array.from({ length: 40 }, (_, i) =>
            i === 0
              ? `diff --git a/${chosenNode.allowedPaths[0] ?? 'src/lib.rs'} b/${chosenNode.allowedPaths[0] ?? 'src/lib.rs'}`
              : `+ // 隔离沙箱实时变更行 #${i}（审批后应保持当前 Diff 滚动位置不丢失）`,
          ).join('\n');
          optimizationDiffByHostRun.set(`${hostId}:${runId}`, {
            runId,
            projectId,
            tier: 'live_worktree',
            truncated: false,
            byteLen: new TextEncoder().encode(liveApprovalDiff).length,
            unifiedDiff: liveApprovalDiff,
          });
          fixtureOwnedApprovalIds.add(approvalId);
          const nextPending: PendingApprovalSummary = {
            approvalId,
            taskId: (tasksByHost.get(hostId) ?? [])[0]?.taskId ?? 'task-opt-sandbox',
            sessionId: 'sess-opt-sandbox',
            risk: 'medium',
            toolName: 'Bash(cargo test -p cc-transport --lib)',
            inputJson: JSON.stringify({
              command: 'cargo test -p cc-transport --lib',
              worktree: `opt/${runId}`,
            }),
            supportsUpdatedInput: false,
            sessionTrustPrefix: 'cargo test',
            hibernated: false,
            createdAtMs: now,
          };
          pendingApprovalsByHost.set(hostId, [
            nextPending,
            ...(pendingApprovalsByHost.get(hostId) ?? []).filter((a) => a.approvalId !== approvalId),
          ]);
          optimizationByHostProject.set(`${hostId}:${projectId}`, {
            ...cur,
            recentRuns: [runningWithApproval, ...cur.recentRuns].slice(0, 20),
            runInFlight: true,
          });
          emitEventBatch(hostId, [
            {
              hostId,
              eventSeq: ++doctorEventSeq,
              projectId,
              taskId: nextPending.taskId,
              sessionId: nextPending.sessionId,
              tsMs: now,
              causalityCmdId: cmdId,
              event: {
                kind: 'approval_requested',
                approval_id: approvalId,
                risk: 'medium',
                tool_name: nextPending.toolName,
                input_json: nextPending.inputJson,
                supports_updated_input: false,
                session_trust_prefix: 'cargo test',
                hibernated: false,
              },
            },
            {
              hostId,
              eventSeq: ++doctorEventSeq,
              projectId,
              taskId: null,
              sessionId: null,
              tsMs: now + 1,
              causalityCmdId: cmdId,
              event: { kind: 'optimization_run_updated', run: runningWithApproval },
            },
          ]);
          return { clientCmdId: cmdId, queuedOffline: false };
        }

        // Default happy path: emit completed review_ready run with all 6 roles & 4 gates green
        const readyRun: OptimizationRunDto = {
          runId,
          projectId,
          nodeKey: chosenNode.nodeKey,
          parentL2Key: chosenNode.parentKey,
          parentL1Key,
          surfaceKind: chosenNode.surfaceKind,
          archConsolidation: false,
          baselineState: 'synced',
          baseCommitSha: 'aca0b0ee79f8',
          worktreeBranch: `opt/${runId}`,
          disposition: 'review_ready',
          currentRole: null,
          reworkRound: 0,
          claimedFindingIds: cur.findings
            .filter((f) => f.status === 'open' && f.nodeKey === chosenNode.nodeKey)
            .slice(0, 1)
            .map((f) => f.findingId),
          touchedPaths: chosenNode.allowedPaths.slice(0, 2),
          roleReceipts: makeSixRoleGreenReceipts(now),
          gateEvaluation: makeAllGreenFourGates(),
          hasDiffSnapshot: true,
          mergeCommitSha: null,
          pendingApprovalId: null,
          rootCauseExcerpt: null,
          errorCode: null,
          lastHeartbeatMs: now,
          startedAtMs: now - 12_000,
          completedAtMs: now,
        };
        const readyDiff = [
          `diff --git a/${chosenNode.allowedPaths[0] ?? 'src/lib.rs'} b/${chosenNode.allowedPaths[0] ?? 'src/lib.rs'}`,
          `--- a/${chosenNode.allowedPaths[0] ?? 'src/lib.rs'}`,
          `+++ b/${chosenNode.allowedPaths[0] ?? 'src/lib.rs'}`,
          '@@ -42,4 +42,8 @@',
          `+ // S-42 6 角色自优化切片 ${chosenNode.nodeKey} 确定性修复`,
          '+ pub fn optimize_backoff_jitter_ms(attempt: u32) -> u64 {',
          '+     150u64.saturating_mul(u64::from(attempt.min(4)))',
          '+ }',
        ].join('\n');
        optimizationDiffByHostRun.set(`${hostId}:${runId}`, {
          runId,
          projectId,
          tier: 'live_worktree',
          truncated: false,
          byteLen: new TextEncoder().encode(readyDiff).length,
          unifiedDiff: readyDiff,
        });
        optimizationByHostProject.set(`${hostId}:${projectId}`, {
          ...cur,
          recentRuns: [readyRun, ...cur.recentRuns].slice(0, 20),
          runInFlight: false,
        });
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId,
            taskId: null,
            sessionId: null,
            tsMs: now,
            causalityCmdId: cmdId,
            event: { kind: 'optimization_run_updated', run: readyRun },
          },
        ]);
        return { clientCmdId: cmdId, queuedOffline: false };
      }

      if (command.type === 'approve_optimization_merge') {
        const now = Date.now();
        const cmdId = nextCmdId();
        const hostAlias = snap?.hostAlias ?? DEFAULT_HOST_ALIAS;
        if (snap?.routeTier === 'offline' || snap?.phase === 'offline' || options?.preferOfflineMailbox) {
          const item: OfflineQueueItem = {
            clientCmdId: cmdId,
            hostId,
            summaryLabel: '批准合入自优化提案',
            byteLen: 256,
            createdAtMs: now,
            expiresAtMs: now + MAILBOX_TTL_MS,
            taskId: null,
          };
          const nextQueue = [...(queueByHost.get(hostId) ?? []), item];
          queueByHost.set(hostId, nextQueue);
          emitConnectionEvent({ type: 'queue_updated', hostId, items: nextQueue.map((i) => ({ ...i })) });
          return { clientCmdId: cmdId, queuedOffline: true };
        }
        const cur = ensureFixtureOptimizationSnapshot(hostId, command.project_id);
        const existingRun = cur.recentRuns.find((r) => r.runId === command.run_id);
        if (!existingRun) {
          throw makeError(
            'INVALID_PROJECT_CONFIG',
            `未找到自优化提案 ${command.run_id}`,
            'retry_operation',
            '刷新列表',
            hostAlias,
          );
        }
        const mergedRun: OptimizationRunDto = {
          ...existingRun,
          disposition: 'merged',
          mergeCommitSha: `m7${String(now).slice(-8)}`,
          pendingApprovalId: null,
          completedAtMs: now,
          lastHeartbeatMs: now,
        };
        const normalizeRel = (p: string) =>
          p.trim().replace(/\\/g, '/').replace(/^(\.\/)+/, '').replace(/^\/+/, '');
        const normalizedTouched = new Set(
          existingRun.touchedPaths.map(normalizeRel).filter((s) => s.length > 0),
        );
        const nextFindings = cur.findings.map((f) => {
          if (!existingRun.claimedFindingIds.includes(f.findingId)) return f;
          const normFp = normalizeRel(f.filePath);
          const resolved = normFp.length > 0 && normalizedTouched.has(normFp);
          return {
            ...f,
            status: resolved ? ('resolved' as const) : ('open' as const),
            claimedByRunId: null,
            updatedAtMs: now,
          };
        });
        const nextNodes = cur.featureNodes.map((n) =>
          n.nodeKey === existingRun.nodeKey
            ? {
                ...n,
                coverageRuns: n.coverageRuns + 1,
                healthyCooldownUntilMs: null,
                consecutiveGateFailures: 0,
                failureCooldownUntilMs: null,
                lastRunAtMs: now,
                updatedAtMs: now,
              }
            : n,
        );
        const prevDiff = optimizationDiffByHostRun.get(`${hostId}:${command.run_id}`);
        if (prevDiff) {
          optimizationDiffByHostRun.set(`${hostId}:${command.run_id}`, {
            ...prevDiff,
            tier: 'offline_snapshot',
          });
        }
        optimizationByHostProject.set(`${hostId}:${command.project_id}`, {
          ...cur,
          featureNodes: nextNodes,
          findings: nextFindings,
          recentRuns: cur.recentRuns.map((r) => (r.runId === mergedRun.runId ? mergedRun : r)),
          nextCandidate: computeFixtureNextCandidate(nextNodes, cur.foundationBridge, now),
        });
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: command.project_id,
            taskId: null,
            sessionId: null,
            tsMs: now,
            causalityCmdId: cmdId,
            event: { kind: 'optimization_run_updated', run: mergedRun },
          },
        ]);
        return { clientCmdId: cmdId, queuedOffline: false };
      }

      if (command.type === 'discard_optimization_run') {
        const now = Date.now();
        const cmdId = nextCmdId();
        if (snap?.routeTier === 'offline' || snap?.phase === 'offline' || options?.preferOfflineMailbox) {
          const item: OfflineQueueItem = {
            clientCmdId: cmdId,
            hostId,
            summaryLabel: '丢弃自优化提案并写入负向反馈',
            byteLen: 256,
            createdAtMs: now,
            expiresAtMs: now + MAILBOX_TTL_MS,
            taskId: null,
          };
          const nextQueue = [...(queueByHost.get(hostId) ?? []), item];
          queueByHost.set(hostId, nextQueue);
          emitConnectionEvent({ type: 'queue_updated', hostId, items: nextQueue.map((i) => ({ ...i })) });
          return { clientCmdId: cmdId, queuedOffline: true };
        }
        const cur = ensureFixtureOptimizationSnapshot(hostId, command.project_id);
        const existingRun = cur.recentRuns.find((r) => r.runId === command.run_id);
        if (existingRun) {
          const discardedRun: OptimizationRunDto = {
            ...existingRun,
            disposition: 'discarded',
            pendingApprovalId: null,
            completedAtMs: now,
            lastHeartbeatMs: now,
            rootCauseExcerpt: command.reason?.trim() || '用户审阅后选择丢弃并回写负向经验',
          };
          const nextFindings = cur.findings.map((f) =>
            existingRun.claimedFindingIds.includes(f.findingId)
              ? { ...f, status: 'open' as const, claimedByRunId: null, updatedAtMs: now }
              : f,
          );
          optimizationByHostProject.set(`${hostId}:${command.project_id}`, {
            ...cur,
            findings: nextFindings,
            recentRuns: cur.recentRuns.map((r) =>
              r.runId === discardedRun.runId ? discardedRun : r,
            ),
          });
          // Write negative feedback learning episode into System 1
          const se = ensureFixtureSelfEvolution(hostId);
          const ep = {
            episodeId: `ep-neg-${now}`,
            projectId: command.project_id,
            taskId: null,
            signal: 'user_correction' as const,
            weight: 3,
            sanitizedText: `自优化提案 ${existingRun.nodeKey} 被丢弃：${discardedRun.rootCauseExcerpt}`,
            status: 'pending' as const,
            createdAtMs: now,
          };
          selfEvolutionByHost.set(hostId, {
            ...se,
            recentEpisodes: [ep, ...se.recentEpisodes],
            pendingEpisodeCount: se.pendingEpisodeCount + 1,
            pendingWeightSum: se.pendingWeightSum + 3,
          });
          emitEventBatch(hostId, [
            {
              hostId,
              eventSeq: ++doctorEventSeq,
              projectId: command.project_id,
              taskId: null,
              sessionId: null,
              tsMs: now,
              causalityCmdId: cmdId,
              event: { kind: 'optimization_run_updated', run: discardedRun },
            },
            {
              hostId,
              eventSeq: ++doctorEventSeq,
              projectId: command.project_id,
              taskId: null,
              sessionId: null,
              tsMs: now + 1,
              causalityCmdId: cmdId,
              event: { kind: 'learning_episode_captured', episode: ep },
            },
          ]);
        }
        return { clientCmdId: cmdId, queuedOffline: false };
      }

      if (command.type === 'upsert_learning_item') {
        const now = Date.now();
        const cmdId = `01950000-0000-7000-8000-${String(cmdCounter++).padStart(12, '0')}`;
        if (!/^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$/.test(command.input.slug)) {
          throw makeError(
            'LEARNING_PATH_OUTSIDE_WHITELIST',
            '目标路径越出受控学习目录白名单，已安全拦截写入',
            'inspect_allowed_learning_paths',
            '查看允许路径',
            snap?.hostAlias ?? hostId,
          );
        }
        if (snap?.routeTier === 'offline' || snap?.phase === 'offline' || options?.preferOfflineMailbox) {
          const item: OfflineQueueItem = {
            clientCmdId: cmdId,
            hostId,
            summaryLabel: `保存记忆：${command.input.title}`,
            byteLen: 512,
            createdAtMs: now,
            expiresAtMs: now + 72 * 3_600_000,
            taskId: null,
          };
          queueByHost.set(hostId, [...(queueByHost.get(hostId) ?? []), item]);
          return { clientCmdId: cmdId, queuedOffline: true };
        }
        const cur = ensureFixtureSelfEvolution(hostId);
        const existing = cur.items.find(
          (it) =>
            (command.input.itemId && it.itemId === command.input.itemId) ||
            (it.scope === command.input.scope && it.slug === command.input.slug),
        );
        const nextItem: LearningItemDto = existing
          ? {
              ...existing,
              title: command.input.title.trim(),
              content: command.input.content.trim(),
              triggerGlobs: command.input.triggerGlobs,
              mountTier: command.input.mountTier ?? existing.mountTier,
              currentRevision: existing.currentRevision + 1,
              updatedAtMs: now,
            }
          : {
              itemId: `mem-${now}-${cmdCounter}`,
              scope: command.input.scope,
              projectId: command.input.projectId,
              category: command.input.category,
              slug: command.input.slug,
              title: command.input.title.trim(),
              content: command.input.content.trim(),
              triggerGlobs: command.input.triggerGlobs,
              mountTier: command.input.mountTier ?? 'core_turn1',
              positiveCount: 1,
              negativeCount: 0,
              bayesianUtility: 4 / 6,
              currentRevision: 1,
              sourceProjectIds: command.input.sourceProjectId ? [command.input.sourceProjectId] : [],
              updatedAtMs: now,
            };
        const nextItems = [nextItem, ...cur.items.filter((it) => it.itemId !== nextItem.itemId)];
        selfEvolutionByHost.set(hostId, {
          ...cur,
          items: nextItems,
          turn1Bundle: computeFixtureTurn1Bundle(nextItems),
        });
        const revKey = `${hostId}:${nextItem.itemId}`;
        const prevRevs = learningRevisionsByHostItem.get(revKey) ?? [];
        const op = existing ? ('revise' as const) : ('create' as const);
        learningRevisionsByHostItem.set(revKey, [
          {
            revisionId: `rev-${nextItem.itemId}-${nextItem.currentRevision}`,
            itemId: nextItem.itemId,
            revisionNo: nextItem.currentRevision,
            op,
            prevContent: existing?.content ?? null,
            nextContent: nextItem.content,
            reason: command.input.reason ?? op,
            createdAtMs: now,
          },
          ...prevRevs,
        ]);
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: nextItem.projectId,
            taskId: null,
            sessionId: null,
            tsMs: now,
            causalityCmdId: cmdId,
            event: { kind: 'learning_item_upserted', item: nextItem, op },
          },
        ]);
        return { clientCmdId: cmdId, queuedOffline: false };
      }

      if (command.type === 'rollback_learning_revision') {
        const now = Date.now();
        const cmdId = `01950000-0000-7000-8000-${String(cmdCounter++).padStart(12, '0')}`;
        if (snap?.routeTier === 'offline' || snap?.phase === 'offline' || options?.preferOfflineMailbox) {
          const item: OfflineQueueItem = {
            clientCmdId: cmdId,
            hostId,
            summaryLabel: `回滚记忆至 v${command.target_revision_no}`,
            byteLen: 256,
            createdAtMs: now,
            expiresAtMs: now + 72 * 3_600_000,
            taskId: null,
          };
          queueByHost.set(hostId, [...(queueByHost.get(hostId) ?? []), item]);
          return { clientCmdId: cmdId, queuedOffline: true };
        }
        const cur = ensureFixtureSelfEvolution(hostId);
        const existing = cur.items.find((it) => it.itemId === command.item_id);
        const revKey = `${hostId}:${command.item_id}`;
        const revs = learningRevisionsByHostItem.get(revKey) ?? [];
        const targetRev = revs.find((r) => r.revisionNo === command.target_revision_no);
        if (!existing || !targetRev) {
          throw makeError(
            'INVALID_HOST_SETTINGS',
            '未找到目标修订版本，无法回滚',
            'retry_operation',
            '重试操作',
            snap?.hostAlias ?? hostId,
          );
        }
        const nextItem: LearningItemDto = {
          ...existing,
          content: targetRev.nextContent,
          currentRevision: existing.currentRevision + 1,
          updatedAtMs: now,
        };
        const nextItems = [nextItem, ...cur.items.filter((it) => it.itemId !== nextItem.itemId)];
        selfEvolutionByHost.set(hostId, {
          ...cur,
          items: nextItems,
          turn1Bundle: computeFixtureTurn1Bundle(nextItems),
        });
        learningRevisionsByHostItem.set(revKey, [
          {
            revisionId: `rev-${nextItem.itemId}-${nextItem.currentRevision}`,
            itemId: nextItem.itemId,
            revisionNo: nextItem.currentRevision,
            op: 'rollback',
            prevContent: existing.content,
            nextContent: nextItem.content,
            reason: command.reason ?? `rollback_to_v${command.target_revision_no}`,
            createdAtMs: now,
          },
          ...revs,
        ]);
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: nextItem.projectId,
            taskId: null,
            sessionId: null,
            tsMs: now,
            causalityCmdId: cmdId,
            event: {
              kind: 'learning_revision_rolled_back',
              item: nextItem,
              rolled_back_to_revision: command.target_revision_no,
            },
          },
        ]);
        return { clientCmdId: cmdId, queuedOffline: false };
      }

      if (command.type === 'delete_learning_item') {
        const now = Date.now();
        const cmdId = `01950000-0000-7000-8000-${String(cmdCounter++).padStart(12, '0')}`;
        if (snap?.routeTier === 'offline' || snap?.phase === 'offline' || options?.preferOfflineMailbox) {
          const item: OfflineQueueItem = {
            clientCmdId: cmdId,
            hostId,
            summaryLabel: '删除个人记忆条目',
            byteLen: 192,
            createdAtMs: now,
            expiresAtMs: now + 72 * 3_600_000,
            taskId: null,
          };
          queueByHost.set(hostId, [...(queueByHost.get(hostId) ?? []), item]);
          return { clientCmdId: cmdId, queuedOffline: true };
        }
        const cur = ensureFixtureSelfEvolution(hostId);
        const existing = cur.items.find((it) => it.itemId === command.item_id);
        const nextItems = cur.items.filter((it) => it.itemId !== command.item_id);
        selfEvolutionByHost.set(hostId, {
          ...cur,
          items: nextItems,
          turn1Bundle: computeFixtureTurn1Bundle(nextItems),
        });
        learningRevisionsByHostItem.delete(`${hostId}:${command.item_id}`);
        if (existing) {
          emitEventBatch(hostId, [
            {
              hostId,
              eventSeq: ++doctorEventSeq,
              projectId: existing.projectId,
              taskId: null,
              sessionId: null,
              tsMs: now,
              causalityCmdId: cmdId,
              event: {
                kind: 'learning_item_deleted',
                item_id: existing.itemId,
                scope: existing.scope,
                slug: existing.slug,
              },
            },
          ]);
        }
        return { clientCmdId: cmdId, queuedOffline: false };
      }

      if (command.type === 'sync_global_memory_bundle') {
        const now = Date.now();
        const cmdId = `01950000-0000-7000-8000-${String(cmdCounter++).padStart(12, '0')}`;
        if (snap?.routeTier === 'offline' || snap?.phase === 'offline' || options?.preferOfflineMailbox) {
          const item: OfflineQueueItem = {
            clientCmdId: cmdId,
            hostId,
            summaryLabel: `跨主机 E2EE 同步 ${command.items.length} 条全局记忆`,
            byteLen: 512,
            createdAtMs: now,
            expiresAtMs: now + 72 * 3_600_000,
            taskId: null,
          };
          queueByHost.set(hostId, [...(queueByHost.get(hostId) ?? []), item]);
          return { clientCmdId: cmdId, queuedOffline: true };
        }
        const cur = ensureFixtureSelfEvolution(hostId);
        const nextItems = [...cur.items];
        for (const incoming of command.items) {
          if (incoming.scope !== 'global') continue;
          const idx = nextItems.findIndex(
            (it) => it.scope === 'global' && it.slug === incoming.slug,
          );
          const existingAt = idx >= 0 ? nextItems[idx] : undefined;
          if (existingAt) {
            if (incoming.updatedAtMs > existingAt.updatedAtMs) {
              nextItems[idx] = { ...incoming };
            }
          } else {
            nextItems.push({ ...incoming });
          }
        }
        selfEvolutionByHost.set(hostId, {
          ...cur,
          items: nextItems,
          turn1Bundle: computeFixtureTurn1Bundle(nextItems),
        });
        return { clientCmdId: cmdId, queuedOffline: false };
      }

      if (command.type === 'run_host_doctor') {
        if (snap?.routeTier === 'offline' || snap?.phase === 'offline') {
          throw makeError(
            'HOST_DOCTOR_TIMEOUT',
            '宿主机离线，暂无法实时探测本机环境',
            'retry_host_doctor',
            '重试体检',
            snap.hostAlias,
          );
        }
        await delay(doctorCheckLatencyMs);
        if (failNextDoctorWithTimeout) {
          failNextDoctorWithTimeout = false;
          throw makeError(
            'HOST_DOCTOR_TIMEOUT',
            '体检超时，请确认宿主机负载正常',
            'retry_host_doctor',
            '重试体检',
            snap?.hostAlias ?? hostId,
          );
        }
        const baseTools = doctorRecheckResolvesHealthy
          ? makeHealthyDoctorTools()
          : makePartialMissingDoctorTools(false);
        const hostOverrides = harnessAuthOverrideByHost.get(hostId);
        const tools = hostOverrides
          ? baseTools.map((item) => {
              const ov =
                item.tool === 'claude' || item.tool === 'agy' ? hostOverrides[item.tool] : undefined;
              if (!ov) return item;
              return {
                ...item,
                installed: ov.installed,
                binaryPath: ov.installed ? item.binaryPath : null,
                version: ov.installed ? item.version : null,
                authState: ov.authState,
                authHint:
                  ov.authState === 'ready'
                    ? null
                    : item.tool === 'agy'
                      ? 'agy login'
                      : item.tool === 'codex'
                        ? 'codex login'
                        : item.tool === 'droid'
                          ? 'droid login'
                          : 'claude login',
              };
            })
          : baseTools;
        const agyEntry = tools.find((t) => t.tool === 'agy');
        const agyReady = Boolean(agyEntry?.installed && agyEntry.authState === 'ready');
        const discoveredModels =
          discoveredModelsOverrideByHost.get(hostId) ?? makeDefaultDiscoveredModels(agyReady);
        const resolvedChannels = resolveChannelsForHost(hostId);
        const now = Date.now();
        const nextReport: HostDoctorReport = {
          hostId,
          serviceActive: true,
          toolsJson: JSON.stringify(tools),
          checkedAtMs: now,
          discoveredModels,
          channels: resolvedChannels,
        };
        doctorByHost.set(hostId, nextReport);
        const clientCmdId = nextCmdId();
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: null,
            taskId: null,
            sessionId: null,
            tsMs: now,
            causalityCmdId: clientCmdId,
            event: {
              kind: 'host_doctor_updated',
              tools_json: nextReport.toolsJson,
              service_active: nextReport.serviceActive,
              discovered_models: discoveredModels,
              channels: resolvedChannels,
            },
          },
        ]);
        return { clientCmdId, queuedOffline: false };
      }

      if (command.type === 'update_host_settings') {
        const isOffline =
          Boolean(options?.preferOfflineMailbox) ||
          snap?.routeTier === 'offline' ||
          snap?.phase === 'offline';

        let parsedPatch: HostSettingsPatch;
        try {
          parsedPatch = JSON.parse(command.patch_json) as HostSettingsPatch;
        } catch {
          throw makeError(
            'INVALID_HOST_SETTINGS',
            '保存设置失败：设置补丁 JSON 格式无效',
            'focus_invalid_field',
            '定位错误字段',
            snap?.hostAlias ?? hostId,
          );
        }

        const current = settingsByHost.get(hostId) ?? makeDefaultEffectiveSettings(hostId);
        const next: EffectiveSettings = {
          ...current,
          defaultTriple: { ...current.defaultTriple },
          equivalenceGroups: (current.equivalenceGroups ?? cloneBuiltinEquivalenceGroups()).map(
            (g) => ({ ...g, members: g.members.map((m) => ({ ...m })) }),
          ),
          quotaWarningPct: current.quotaWarningPct ?? DEFAULT_QUOTA_WARNING_PCT,
        };
        if ('relayUrl' in parsedPatch) {
          const val = parsedPatch.relayUrl?.trim() ?? '';
          if (val && !isValidRelayUrl(val)) {
            throw makeError(
              'INVALID_HOST_SETTINGS',
              '保存设置失败：中继地址须以 wss:// 或 https:// 开头',
              'focus_invalid_field',
              '定位错误字段',
              snap?.hostAlias ?? hostId,
            );
          }
          next.relayUrl = val || null;
        }
        if (parsedPatch.managedCloneRoot !== undefined) {
          const root = parsedPatch.managedCloneRoot.trim();
          if (!root) {
            throw makeError(
              'INVALID_HOST_SETTINGS',
              '保存设置失败：托管克隆根目录不能为空',
              'focus_invalid_field',
              '定位错误字段',
              snap?.hostAlias ?? hostId,
            );
          }
          next.managedCloneRoot = root;
        }
        if (parsedPatch.defaultTriple !== undefined) {
          next.defaultTriple = { ...parsedPatch.defaultTriple };
        }
        if (parsedPatch.permissionLevel !== undefined) {
          next.permissionLevel = parsedPatch.permissionLevel;
        }
        if (parsedPatch.disposalPolicy !== undefined) {
          next.disposalPolicy = parsedPatch.disposalPolicy;
        }
        if ('dndStartHhmm' in parsedPatch) {
          next.dndStartHhmm = parsedPatch.dndStartHhmm?.trim() || null;
        }
        if ('dndEndHhmm' in parsedPatch) {
          next.dndEndHhmm = parsedPatch.dndEndHhmm?.trim() || null;
        }
        if ('dndTimezone' in parsedPatch) {
          next.dndTimezone = parsedPatch.dndTimezone?.trim() || null;
        }
        if (parsedPatch.quotaWarningPct !== undefined) {
          const pct = Math.round(parsedPatch.quotaWarningPct);
          if (pct < MIN_QUOTA_WARNING_PCT || pct > MAX_QUOTA_WARNING_PCT) {
            throw makeError(
              'INVALID_HOST_SETTINGS',
              '保存设置失败：额度预警阈值须在 50% 到 95% 之间',
              'focus_invalid_field',
              '定位错误字段',
              snap?.hostAlias ?? hostId,
            );
          }
          next.quotaWarningPct = pct;
        }
        if (parsedPatch.equivalenceGroups !== undefined) {
          const seenIds = new Set<string>();
          let hasOpus55 = false;
          const cleanGroups: EquivalenceGroup[] = [];
          for (const g of parsedPatch.equivalenceGroups) {
            const id = g.id.trim();
            const displayName = g.displayName.trim();
            const lowerId = id.toLowerCase();
            const distinctHarnesses = new Set(g.members.map((m) => m.harness));
            if (
              !id ||
              !displayName ||
              seenIds.has(lowerId) ||
              g.members.length < 2 ||
              distinctHarnesses.size < 2 ||
              g.members.some((m) => !m.modelId.trim())
            ) {
              throw makeError(
                'INVALID_HOST_SETTINGS',
                '等价组至少需要 2 个不同执行器成员，且组标识不可重复',
                'focus_invalid_field',
                '定位错误字段',
                snap?.hostAlias ?? hostId,
              );
            }
            seenIds.add(lowerId);
            if (lowerId === 'opus-5.5') hasOpus55 = true;
            cleanGroups.push({
              id,
              displayName,
              builtin: lowerId === 'opus-5.5' || Boolean(g.builtin),
              members: g.members.map((m) => ({
                harness: m.harness,
                modelId: m.modelId.trim(),
                effort: clampEffortForHarness(m.harness, m.modelId.trim(), m.effort, null),
              })),
            });
          }
          if (!hasOpus55) {
            throw makeError(
              'INVALID_HOST_SETTINGS',
              '内置 opus-5.5 互通组不可删除为空，支持重置默认配置',
              'focus_invalid_field',
              '定位错误字段',
              snap?.hostAlias ?? hostId,
            );
          }
          next.equivalenceGroups = cleanGroups;
        }
        if (
          (next.dndStartHhmm && !next.dndEndHhmm) ||
          (!next.dndStartHhmm && next.dndEndHhmm) ||
          (next.dndStartHhmm &&
            next.dndEndHhmm &&
            (!isValidHhmm(next.dndStartHhmm) ||
              !isValidHhmm(next.dndEndHhmm) ||
              next.dndStartHhmm === next.dndEndHhmm))
        ) {
          throw makeError(
            'INVALID_HOST_SETTINGS',
            '保存设置失败：免打扰时段须成对填写且符合 24 小时制 HH:MM',
            'focus_invalid_field',
            '定位错误字段',
            snap?.hostAlias ?? hostId,
          );
        }

        if (isOffline) {
          const existing = queueByHost.get(hostId) ?? [];
          const byteLen = Math.max(512, command.patch_json.length * 2 + 256);
          const currentUsed = existing.reduce((s, item) => s + item.byteLen, 0);
          if (currentUsed + byteLen > MAILBOX_QUOTA_BYTES) {
            throw makeError(
              'MAILBOX_QUOTA_EXCEEDED',
              '离线密文信箱已满（8 MiB），请撤回部分待发指令或等待宿主机上线',
              'manage_offline_queue',
              '管理离线队列',
              snap?.hostAlias ?? hostId,
            );
          }
          const clientCmdId = nextCmdId();
          const now = Date.now();
          const item: OfflineQueueItem = {
            clientCmdId,
            hostId,
            summaryLabel: '更新宿主机全局设置（Host SSoT）',
            byteLen,
            createdAtMs: now,
            expiresAtMs: now + MAILBOX_TTL_MS,
            taskId: null,
          };
          const nextQueue = [...existing, item];
          queueByHost.set(hostId, nextQueue);
          if (snap) {
            putSnapshot({
              ...snap,
              phase: 'offline',
              routeTier: 'offline',
              rttUs: null,
              offlineQueuedCount: nextQueue.length,
              offlineUsedBytes: currentUsed + byteLen,
            });
          }
          emitConnectionEvent({
            type: 'queue_updated',
            hostId,
            items: nextQueue.map((i) => ({ ...i })),
          });
          return { clientCmdId, queuedOffline: true };
        }

        await delay(settingsSaveLatencyMs);
        settingsByHost.set(hostId, next);
        const clientCmdId = nextCmdId();
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: null,
            taskId: null,
            sessionId: null,
            tsMs: Date.now(),
            causalityCmdId: clientCmdId,
            event: {
              kind: 'host_settings_updated',
              settings: { ...next, defaultTriple: { ...next.defaultTriple } },
            },
          },
        ]);
        return { clientCmdId, queuedOffline: false };
      }

      if (command.type === 'register_project') {
        const hostAlias = snap?.hostAlias ?? DEFAULT_HOST_ALIAS;
        const isOffline =
          Boolean(options?.preferOfflineMailbox) ||
          snap?.routeTier === 'offline' ||
          snap?.phase === 'offline';
        const expanded = command.repo_path.trim().startsWith('~/')
          ? `/Users/gordon/${command.repo_path.trim().slice(2)}`
          : command.repo_path.trim();
        const normalized = normalizeDisplayRepoPath(expanded);
        if (!normalized) {
          throw makeError(
            'INVALID_PROJECT_CONFIG',
            '项目路径不能为空',
            'edit_project_config',
            '检查项目配置',
            hostAlias,
          );
        }
        if (isOffline) {
          const existing = queueByHost.get(hostId) ?? [];
          const currentUsed = existing.reduce((sum, item) => sum + item.byteLen, 0);
          const payloadBytes = 1024;
          if (currentUsed + payloadBytes > MAILBOX_QUOTA_BYTES) {
            throw makeError(
              'MAILBOX_QUOTA_EXCEEDED',
              '离线密文信箱已满（8 MiB），请撤回部分待发指令或等待宿主机上线',
              'manage_offline_queue',
              '管理离线队列',
              hostAlias,
            );
          }
          const clientCmdId = nextCmdId();
          const now = Date.now();
          const item: OfflineQueueItem = {
            clientCmdId,
            hostId,
            summaryLabel: `注册项目：${command.name || normalized}`,
            byteLen: payloadBytes,
            createdAtMs: now,
            expiresAtMs: now + MAILBOX_TTL_MS,
            taskId: null,
          };
          const nextQueue = [...existing, item];
          queueByHost.set(hostId, nextQueue);
          if (snap) {
            putSnapshot({
              ...snap,
              phase: 'offline',
              routeTier: 'offline',
              rttUs: null,
              offlineQueuedCount: nextQueue.length,
              offlineUsedBytes: currentUsed + payloadBytes,
            });
          }
          emitConnectionEvent({
            type: 'queue_updated',
            hostId,
            items: nextQueue.map((i) => ({ ...i })),
          });
          return { clientCmdId, queuedOffline: true };
        }

        await delay(settingsSaveLatencyMs);
        const fsMap = ensureVirtualFs(hostId);
        const fsEntry = fsMap.get(normalized);
        if (!fsEntry || !fsEntry.exists) {
          throw makeError(
            'INVALID_PROJECT_CONFIG',
            '目标目录在宿主机上不存在或不是文件夹，请检查路径',
            'edit_project_config',
            '检查项目配置',
            hostAlias,
          );
        }
        const existingList = projectsByHost.get(hostId) ?? [];
        if (existingList.some((p) => p.repoPath === normalized)) {
          throw makeError(
            'PROJECT_PATH_ALREADY_EXISTS',
            '该 Git 仓库已在当前宿主机注册',
            'open_existing_project',
            '跳转至已有项目',
            hostAlias,
          );
        }
        if (!fsEntry.isGitRepo) {
          if (!command.init_if_missing) {
            throw makeError(
              'PROJECT_PATH_NOT_GIT_REPO',
              '该目录尚未初始化 Git 仓库，可直接初始化后注册',
              'init_git_and_register',
              '初始化 Git 并注册',
              hostAlias,
            );
          }
          fsMap.set(normalized, {
            exists: true,
            isGitRepo: true,
            branch: command.default_branch?.trim() || 'main',
          });
        }
        const now = Date.now();
        const projectId = `proj-${String(projectCounter++).padStart(3, '0')}`;
        const derivedName = normalized.split(/[\\/]/).filter(Boolean).pop() ?? 'project';
        const project: ProjectSummary = {
          projectId,
          name: command.name?.trim() || derivedName,
          repoPath: normalized,
          githubRepo: null,
          defaultBranch: command.default_branch?.trim() || fsEntry.branch || 'main',
          safeCommands: [],
          deployCommand: null,
          maxConcurrent: 3,
          fallbackChain: cloneDefaultProjectFallbackChain(),
          createdAtMs: now,
        };
        projectsByHost.set(hostId, [...existingList, project]);
        const clientCmdId = nextCmdId();
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId,
            taskId: null,
            sessionId: null,
            tsMs: now,
            causalityCmdId: clientCmdId,
            event: {
              kind: 'project_registered',
              project: {
                ...project,
                safeCommands: [],
                fallbackChain: project.fallbackChain.map((t) => ({ ...t })),
              },
            },
          },
        ]);
        return { clientCmdId, queuedOffline: false };
      }

      if (command.type === 'clone_project') {
        const hostAlias = snap?.hostAlias ?? DEFAULT_HOST_ALIAS;
        const urlErr = validateCloneRepoUrl(command.repo_url);
        if (urlErr) {
          throw makeError(
            'PROJECT_CLONE_INVALID_URL',
            '仓库地址格式无效，仅支持 https://、ssh:// 或 git@ 地址',
            'edit_clone_url',
            '修改仓库地址',
            hostAlias,
          );
        }
        if (command.target_dir_name) {
          const dirErr = validateTargetDirName(command.target_dir_name);
          if (dirErr) {
            throw makeError(
              'INVALID_PROJECT_CONFIG',
              dirErr,
              'edit_project_config',
              '检查项目配置',
              hostAlias,
            );
          }
        }
        const dirName =
          command.target_dir_name?.trim() ||
          deriveDefaultCloneDirName(command.repo_url) ||
          'cloned-repo';
        const cloneRoot = (
          settingsByHost.get(hostId)?.managedCloneRoot || '/Users/gordon/.cc-agent-rs/repos'
        ).replace(/^~\//, '/Users/gordon/');
        const targetPath = normalizeDisplayRepoPath(`${cloneRoot}/${dirName}`);
        if ((projectsByHost.get(hostId) ?? []).some((p) => p.repoPath === targetPath)) {
          throw makeError(
            'PROJECT_PATH_ALREADY_EXISTS',
            '该 Git 仓库已在当前宿主机注册',
            'open_existing_project',
            '跳转至已有项目',
            hostAlias,
          );
        }

        const clientCmdId = nextCmdId();
        const cloneJobId = `clone-${clientCmdId.slice(-6)}`;
        const emitProgress = (
          phase: string,
          percent: number | null,
          error: AppError | null = null,
        ) => {
          emitEventBatch(hostId, [
            {
              hostId,
              eventSeq: ++doctorEventSeq,
              projectId: null,
              taskId: null,
              sessionId: null,
              tsMs: Date.now(),
              causalityCmdId: clientCmdId,
              event: {
                kind: 'project_clone_progress',
                clone_job_id: cloneJobId,
                repo_url: command.repo_url,
                phase,
                percent,
                finished_project_id: null,
                error,
              },
            },
          ]);
        };

        emitProgress('正在准备克隆目录', 0);

        const timers: number[] = [];
        const entry = {
          hostId,
          timers,
          repoUrl: command.repo_url,
          dirName,
          targetPath,
        };
        activeCloneTimers.set(cloneJobId, entry);

        if (cloneScenarioMode === 'fail_git_auth') {
          timers.push(
            window.setTimeout(() => {
              clearCloneTimers(cloneJobId);
              emitProgress(
                '克隆失败',
                null,
                makeError(
                  'GIT_AUTH_FAILED',
                  '宿主机 Git / gh 凭据鉴权失败，请检查本机 SSH 或 gh auth status',
                  'open_host_doctor',
                  '打开环境体检',
                  hostAlias,
                ),
              );
            }, 120),
          );
        } else if (cloneScenarioMode === 'pause_at_35') {
          timers.push(
            window.setTimeout(() => {
              if (!activeCloneTimers.has(cloneJobId)) return;
              emitProgress('接收对象', 35);
            }, 80),
          );
        } else {
          timers.push(
            window.setTimeout(() => {
              if (!activeCloneTimers.has(cloneJobId)) return;
              emitProgress('接收对象', 45);
            }, 80),
          );
          timers.push(
            window.setTimeout(() => {
              if (!activeCloneTimers.has(cloneJobId)) return;
              finalizeFixtureClone(cloneJobId);
            }, 180),
          );
        }

        return { clientCmdId, queuedOffline: false };
      }

      if (command.type === 'cancel_clone_project') {
        const entry = activeCloneTimers.get(command.clone_job_id);
        clearCloneTimers(command.clone_job_id);
        const clientCmdId = nextCmdId();
        if (entry) {
          emitEventBatch(entry.hostId, [
            {
              hostId: entry.hostId,
              eventSeq: ++doctorEventSeq,
              projectId: null,
              taskId: null,
              sessionId: null,
              tsMs: Date.now(),
              causalityCmdId: clientCmdId,
              event: {
                kind: 'project_clone_progress',
                clone_job_id: command.clone_job_id,
                repo_url: entry.repoUrl,
                phase: '已取消并清理临时目录',
                percent: null,
                finished_project_id: null,
                error: null,
              },
            },
          ]);
        }
        return { clientCmdId, queuedOffline: false };
      }

      if (command.type === 'update_project_settings') {
        const hostAlias = snap?.hostAlias ?? DEFAULT_HOST_ALIAS;
        if (command.default_branch !== undefined) {
          const bErr = validateBranchName(command.default_branch);
          if (bErr) {
            throw makeError('INVALID_PROJECT_CONFIG', bErr, 'edit_project_config', '检查项目配置', hostAlias);
          }
        }
        if (
          command.max_concurrent !== undefined &&
          (command.max_concurrent < 1 || command.max_concurrent > 16)
        ) {
          throw makeError(
            'INVALID_PROJECT_CONFIG',
            '并行任务上限须在 1 到 16 之间',
            'edit_project_config',
            '检查项目配置',
            hostAlias,
          );
        }
        if (command.safe_commands !== undefined) {
          for (const item of command.safe_commands) {
            if (hitsLayer0DangerGuard(item)) {
              throw makeError(
                'COMMAND_BLOCKED_BY_HOST_GUARD',
                '系统安全护栏已硬拦截高危系统命令（即使在 full_auto 模式下亦不可执行）',
                'view_guard_detail',
                '查看拦截详情',
                hostAlias,
              );
            }
            const sErr = validateSafeCommandEntry(item);
            if (sErr) {
              throw makeError('INVALID_PROJECT_CONFIG', sErr, 'edit_project_config', '检查项目配置', hostAlias);
            }
          }
        }
        if (typeof command.deploy_command === 'string' && command.deploy_command.trim()) {
          if (hitsLayer0DangerGuard(command.deploy_command)) {
            throw makeError(
              'COMMAND_BLOCKED_BY_HOST_GUARD',
              '系统安全护栏已硬拦截高危系统命令（即使在 full_auto 模式下亦不可执行）',
              'view_guard_detail',
              '查看拦截详情',
              hostAlias,
            );
          }
          const dErr = validateDeployCommand(command.deploy_command);
          if (dErr) {
            throw makeError('INVALID_PROJECT_CONFIG', dErr, 'edit_project_config', '检查项目配置', hostAlias);
          }
        }

        if (command.fallback_chain !== undefined) {
          const seenKeys = new Set<string>();
          for (const step of command.fallback_chain) {
            const model = step.modelId.trim();
            const effort = clampEffortForHarness(step.harness, model, step.effort, null);
            const key = `${step.harness}:${model.toLowerCase()}:${effort}`;
            if (!model || seenKeys.has(key)) {
              throw makeError(
                'INVALID_PROJECT_CONFIG',
                '项目降级链中模型 ID 不可为空且不可重复',
                'edit_project_config',
                '检查项目配置',
                hostAlias,
              );
            }
            seenKeys.add(key);
          }
        }

        const isOffline =
          Boolean(options?.preferOfflineMailbox) ||
          snap?.routeTier === 'offline' ||
          snap?.phase === 'offline';
        if (isOffline) {
          const existing = queueByHost.get(hostId) ?? [];
          const currentUsed = existing.reduce((sum, item) => sum + item.byteLen, 0);
          const payloadBytes = 1024;
          if (currentUsed + payloadBytes > MAILBOX_QUOTA_BYTES) {
            throw makeError(
              'MAILBOX_QUOTA_EXCEEDED',
              '离线密文信箱已满（8 MiB），请撤回部分待发指令或等待宿主机上线',
              'manage_offline_queue',
              '管理离线队列',
              hostAlias,
            );
          }
          const clientCmdId = nextCmdId();
          const now = Date.now();
          const item: OfflineQueueItem = {
            clientCmdId,
            hostId,
            summaryLabel: `更新项目设置（${command.project_id}）`,
            byteLen: payloadBytes,
            createdAtMs: now,
            expiresAtMs: now + MAILBOX_TTL_MS,
            taskId: null,
          };
          const nextQueue = [...existing, item];
          queueByHost.set(hostId, nextQueue);
          if (snap) {
            putSnapshot({
              ...snap,
              phase: 'offline',
              routeTier: 'offline',
              rttUs: null,
              offlineQueuedCount: nextQueue.length,
              offlineUsedBytes: currentUsed + payloadBytes,
            });
          }
          emitConnectionEvent({
            type: 'queue_updated',
            hostId,
            items: nextQueue.map((i) => ({ ...i })),
          });
          return { clientCmdId, queuedOffline: true };
        }

        await delay(settingsSaveLatencyMs);
        const list = projectsByHost.get(hostId) ?? [];
        const target = list.find((p) => p.projectId === command.project_id);
        if (!target) {
          throw makeError(
            'INVALID_PROJECT_CONFIG',
            '未找到目标项目，请刷新项目列表后重试',
            'edit_project_config',
            '检查项目配置',
            hostAlias,
          );
        }
        const updated: ProjectSummary = {
          ...target,
          defaultBranch: command.default_branch?.trim() || target.defaultBranch,
          safeCommands:
            command.safe_commands !== undefined ? [...command.safe_commands] : [...target.safeCommands],
          deployCommand:
            command.deploy_command === undefined
              ? target.deployCommand
              : command.deploy_command === null
                ? null
                : command.deploy_command.trim() || null,
          maxConcurrent: command.max_concurrent ?? target.maxConcurrent,
          fallbackChain:
            command.fallback_chain !== undefined
              ? command.fallback_chain.map((step) => ({
                  harness: step.harness,
                  modelId: step.modelId.trim(),
                  effort: clampEffortForHarness(step.harness, step.modelId.trim(), step.effort, null),
                }))
              : (target.fallbackChain ?? []).map((step) => ({ ...step })),
        };
        projectsByHost.set(
          hostId,
          list.map((p) => (p.projectId === updated.projectId ? updated : p)),
        );
        const clientCmdId = nextCmdId();
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: updated.projectId,
            taskId: null,
            sessionId: null,
            tsMs: Date.now(),
            causalityCmdId: clientCmdId,
            event: {
              kind: 'project_updated',
              project: {
                ...updated,
                safeCommands: [...updated.safeCommands],
                fallbackChain: updated.fallbackChain.map((t) => ({ ...t })),
              },
            },
          },
        ]);
        return { clientCmdId, queuedOffline: false };
      }

      if (command.type === 'create_task') {
        const hostAlias = snap?.hostAlias ?? DEFAULT_HOST_ALIAS;
        const titleErr = validateTaskTitle(command.title);
        if (titleErr) {
          throw makeError(
            'INVALID_PROJECT_CONFIG',
            titleErr,
            'retry_operation',
            '检查任务配置',
            hostAlias,
          );
        }
        const project = (projectsByHost.get(hostId) ?? []).find(
          (p) => p.projectId === command.project_id,
        );
        if (!project) {
          throw makeError(
            'INVALID_PROJECT_CONFIG',
            '未找到目标项目，请刷新项目列表后重试',
            'retry_operation',
            '检查任务配置',
            hostAlias,
          );
        }
        const resolvedBaseBranch = command.base_branch?.trim() || project.defaultBranch || 'main';
        const branchErr = validateTaskBaseBranch(resolvedBaseBranch);
        if (branchErr) {
          throw makeError(
            'GIT_WORKTREE_CREATE_FAILED',
            `无法为任务创建隔离 Worktree：${branchErr}`,
            'change_base_branch',
            '更换基线分支重试',
            hostAlias,
          );
        }

        const isOffline =
          Boolean(options?.preferOfflineMailbox) ||
          snap?.routeTier === 'offline' ||
          snap?.phase === 'offline';

        if (isOffline) {
          const existing = queueByHost.get(hostId) ?? [];
          const currentUsed = existing.reduce((sum, item) => sum + item.byteLen, 0);
          const payloadBytes = 1024;
          if (currentUsed + payloadBytes > MAILBOX_QUOTA_BYTES) {
            throw makeError(
              'MAILBOX_QUOTA_EXCEEDED',
              '离线密文信箱已满（8 MiB），请撤回部分待发指令或等待宿主机上线',
              'manage_offline_queue',
              '管理离线队列',
              hostAlias,
            );
          }
          const clientCmdId = nextCmdId();
          const now = Date.now();
          const item: OfflineQueueItem = {
            clientCmdId,
            hostId,
            summaryLabel: `新建任务（${project.name}）：${command.title.trim()}`,
            byteLen: payloadBytes,
            createdAtMs: now,
            expiresAtMs: now + MAILBOX_TTL_MS,
            taskId: null,
          };
          const nextQueue = [...existing, item];
          queueByHost.set(hostId, nextQueue);
          if (snap) {
            putSnapshot({
              ...snap,
              phase: 'offline',
              routeTier: 'offline',
              rttUs: null,
              offlineQueuedCount: nextQueue.length,
              offlineUsedBytes: currentUsed + payloadBytes,
            });
          }
          emitConnectionEvent({
            type: 'queue_updated',
            hostId,
            items: nextQueue.map((i) => ({ ...i })),
          });
          return { clientCmdId, queuedOffline: true };
        }

        await delay(taskCreateLatencyMs);

        if (
          resolvedBaseBranch === 'missing-branch' ||
          resolvedBaseBranch.startsWith('nonexistent')
        ) {
          throw makeError(
            'GIT_WORKTREE_CREATE_FAILED',
            '无法为任务创建隔离 Worktree，请检查基线分支或磁盘空间',
            'change_base_branch',
            '更换基线分支重试',
            hostAlias,
          );
        }

        const effectiveSettings =
          settingsByHost.get(hostId) ?? makeDefaultEffectiveSettings(hostId);
        // FD-7 inheritance: single-task permission override NEVER mutates Host/Project defaults
        const effectivePerm = command.permission_level ?? effectiveSettings.permissionLevel;
        const existingTasks = tasksByHost.get(hostId) ?? [];

        if (command.work_mode === 'main_dir' && effectivePerm !== 'read_only') {
          const busy = findActiveMainDirWriteTask(existingTasks, project.projectId);
          if (busy) {
            throw makeError(
              'WORKSPACE_MAIN_DIR_BUSY',
              `当前主目录已有活跃写任务（${busy.title}），为防文件踩踏已阻断启动`,
              'switch_to_worktree',
              '改为隔离 Worktree 启动',
              hostAlias,
            );
          }
        }

        const now = Date.now();
        const taskNum = taskCounter++;
        const taskId = `task-${String(taskNum).padStart(3, '0')}`;
        const shortId = String(taskNum).padStart(4, '0');
        const branchName =
          command.work_mode === 'worktree'
            ? deriveBranchPreview(command.title, shortId)
            : resolvedBaseBranch;
        const worktreePath =
          command.work_mode === 'worktree'
            ? `~/.cc-agent-rs/worktrees/${project.projectId}/${taskId}`
            : project.repoPath;

        const selectedTemplate = command.team_template_id?.trim()
          ? ensureTeamTemplates(hostId).find(
              (tpl) => tpl.templateId === command.team_template_id?.trim(),
            ) ?? null
          : null;
        if (command.team_template_id?.trim() && !selectedTemplate) {
          throw makeError(
            'INVALID_TEAM_TEMPLATE',
            '所选 5 角色团队模板不存在，请刷新模板列表后重试',
            'retry_operation',
            '刷新模板列表',
            hostAlias,
          );
        }
        const initialTopology: TaskTeamTopologySnapshot | undefined = selectedTemplate
          ? {
              templateId: selectedTemplate.templateId,
              templateName: selectedTemplate.name,
              roles: selectedTemplate.bindings.map((b): RoleSessionRuntimeSummary => ({
                role: b.role,
                resolvedTriple: {
                  ...b.primaryTriple,
                  effort: clampEffortForHarness(
                    b.primaryTriple.harness,
                    b.primaryTriple.modelId,
                    b.primaryTriple.effort,
                    null,
                  ),
                },
                permissionLevel: isForcedReadOnlyRole(b.role)
                  ? 'read_only'
                  : b.permissionLevel === 'read_only' || effectivePerm === 'read_only'
                    ? 'read_only'
                    : effectivePerm,
                activeProcess: false,
                waitingWriteLease: false,
                contextUsagePct: 0,
                updatedAtMs: now,
              })),
              subtasks: [],
              agentsMdProposals: [],
            }
          : undefined;

        const detail: TaskDetail = {
          hostId,
          taskId,
          projectId: project.projectId,
          title: command.title.trim(),
          workMode: command.work_mode,
          status: selectedTemplate ? 'planning' : 'queued',
          lastTurnSeq: 0,
          permissionLevel: effectivePerm,
          defaultTriple: { ...command.triple },
          channelId: command.channel_id?.trim() || 'default',
          disposalPolicy: effectiveSettings.disposalPolicy,
          branchName,
          baseBranch: resolvedBaseBranch,
          worktreePath,
          pendingApprovalCount: 0,
          sessionTrustRules: [],
          teamTopology: initialTopology,
          createdAtMs: now,
          updatedAtMs: now,
        };

        tasksByHost.set(hostId, [detail, ...existingTasks]);
        const clientCmdId = nextCmdId();
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: project.projectId,
            taskId,
            sessionId: null,
            tsMs: now,
            causalityCmdId: clientCmdId,
            event: {
              kind: 'task_created',
              task: { ...detail, defaultTriple: { ...detail.defaultTriple } },
            },
          },
        ]);
        return { clientCmdId, queuedOffline: false };
      }

      if (command.type === 'cancel_safe_switchback') {
        const hostAlias = snap?.hostAlias ?? DEFAULT_HOST_ALIAS;
        const isOffline =
          Boolean(options?.preferOfflineMailbox) ||
          snap?.routeTier === 'offline' ||
          snap?.phase === 'offline';
        const existingTasks = tasksByHost.get(hostId) ?? [];
        const targetTask = existingTasks.find((t) => t.taskId === command.task_id);
        if (!targetTask) {
          throw makeError(
            'INVALID_PROJECT_CONFIG',
            '目标任务不存在，无法取消自动回切',
            'sync_latest_events',
            '同步最新状态',
            hostAlias,
          );
        }
        if (isOffline) {
          const existing = queueByHost.get(hostId) ?? [];
          const clientCmdId = nextCmdId();
          const now = Date.now();
          const item: OfflineQueueItem = {
            clientCmdId,
            hostId,
            summaryLabel: '取消安全点自动回切',
            byteLen: 256,
            createdAtMs: now,
            expiresAtMs: now + MAILBOX_TTL_MS,
            taskId: command.task_id,
          };
          const nextQueue = [...existing, item];
          queueByHost.set(hostId, nextQueue);
          emitConnectionEvent({
            type: 'queue_updated',
            hostId,
            items: nextQueue.map((i) => ({ ...i })),
          });
          return { clientCmdId, queuedOffline: true };
        }
        const clientCmdId = nextCmdId();
        const now = Date.now();
        tasksByHost.set(
          hostId,
          existingTasks.map((t) =>
            t.taskId === command.task_id ? { ...t, safeSwitchback: undefined, updatedAtMs: now } : t,
          ),
        );
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: targetTask.projectId,
            taskId: targetTask.taskId,
            sessionId: null,
            tsMs: now,
            causalityCmdId: clientCmdId,
            event: {
              kind: 'safe_switchback_updated',
              state: null,
            },
          },
        ]);
        return { clientCmdId, queuedOffline: false };
      }

      if (command.type === 'control_goal') {
        const hostAlias = snap?.hostAlias ?? DEFAULT_HOST_ALIAS;
        const isOffline =
          Boolean(options?.preferOfflineMailbox) ||
          snap?.routeTier === 'offline' ||
          snap?.phase === 'offline';
        const existingTasks = tasksByHost.get(hostId) ?? [];
        const targetTask = existingTasks.find((t) => t.taskId === command.task_id);
        if (!targetTask) {
          throw makeError(
            'INVALID_GOAL_CONTRACT',
            '目标任务不存在，请刷新任务列表后重试',
            'sync_latest_events',
            '同步最新状态',
            hostAlias,
          );
        }
        if (targetTask.status === 'completed' || targetTask.status === 'cancelled') {
          throw makeError(
            'INVALID_GOAL_CONTRACT',
            '当前任务已处于终态，无法操作 Goal 2.0 契约',
            'dismiss',
            '我知道了',
            hostAlias,
          );
        }

        if (isOffline) {
          const existing = queueByHost.get(hostId) ?? [];
          const currentUsed = existing.reduce((sum, item) => sum + item.byteLen, 0);
          const payloadBytes = 768;
          if (currentUsed + payloadBytes > MAILBOX_QUOTA_BYTES) {
            throw makeError(
              'MAILBOX_QUOTA_EXCEEDED',
              '离线密文信箱已满（8 MiB），请撤回部分待发指令或等待宿主机上线',
              'manage_offline_queue',
              '管理离线队列',
              hostAlias,
            );
          }
          const clientCmdId = nextCmdId();
          const now = Date.now();
          const actionLabel =
            command.action.action === 'arm'
              ? '启用 Goal 2.0 自主闭环契约'
              : command.action.action === 'update'
                ? '更新 Goal 2.0 棘轮契约'
                : command.action.action === 'pause'
                  ? '暂停 Goal 2.0 自动续跑'
                  : command.action.action === 'resume'
                    ? '恢复 Goal 2.0 自动续跑'
                    : command.action.action === 'verify_now'
                      ? '运行 Goal 2.0 独立 Verify Gate'
                      : '终止 Goal 2.0 自主模式';
          const item: OfflineQueueItem = {
            clientCmdId,
            hostId,
            summaryLabel: actionLabel,
            byteLen: payloadBytes,
            createdAtMs: now,
            expiresAtMs: now + MAILBOX_TTL_MS,
            taskId: command.task_id,
          };
          const nextQueue = [...existing, item];
          queueByHost.set(hostId, nextQueue);
          emitConnectionEvent({
            type: 'queue_updated',
            hostId,
            items: nextQueue.map((i) => ({ ...i })),
          });
          return { clientCmdId, queuedOffline: true };
        }

        await delay(goalControlLatencyMs);
        if (failNextGoalControl) {
          const code = failNextGoalControl;
          failNextGoalControl = null;
          throw makeError(
            code,
            code === 'GOAL_RATCHET_VIOLATION'
              ? '检测到已锁定验收项被尝试篡改，棘轮保护已拦截并维持原锁定标准'
              : 'Goal 2.0 契约参数无效或验证命令未通过安全校验，请检查标注字段',
            code === 'GOAL_RATCHET_VIOLATION' ? 'view_locked_ratchet' : 'focus_invalid_field',
            code === 'GOAL_RATCHET_VIOLATION' ? '查看锁定清单' : '定位错误字段',
            hostAlias,
          );
        }

        const parseAndValidateContract = (rawJson: string): GoalContractDto => {
          let parsed: GoalContractDto;
          try {
            parsed = JSON.parse(rawJson) as GoalContractDto;
          } catch {
            throw makeError(
              'INVALID_GOAL_CONTRACT',
              'Goal 2.0 契约 JSON 格式无效，请检查字段后重试',
              'focus_invalid_field',
              '定位错误字段',
              hostAlias,
            );
          }
          const objective = (parsed.objective ?? '').trim();
          const criteria = Array.isArray(parsed.acceptanceCriteria)
            ? parsed.acceptanceCriteria
            : [];
          if (!objective || criteria.length === 0 || criteria.some((c) => !c.title?.trim())) {
            throw makeError(
              'INVALID_GOAL_CONTRACT',
              '请填写目标与至少 1 条验收标准后再启用',
              'focus_invalid_field',
              '定位错误字段',
              hostAlias,
            );
          }
          const verifyCommand = parsed.verifyCommand?.trim() || null;
          if (verifyCommand && isDangerousVerifyCommand(verifyCommand)) {
            throw makeError(
              'INVALID_GOAL_CONTRACT',
              '验证命令命中系统安全护栏，禁止保存',
              'focus_invalid_field',
              '定位错误字段',
              hostAlias,
            );
          }
          const maxIterations = Number(parsed.maxIterations);
          const rotatePct = Number(parsed.contextRotatePercent);
          if (
            !Number.isInteger(maxIterations) ||
            maxIterations < 1 ||
            maxIterations > 50 ||
            !Number.isInteger(rotatePct) ||
            rotatePct < 50 ||
            rotatePct > 95
          ) {
            throw makeError(
              'INVALID_GOAL_CONTRACT',
              'Goal 2.0 契约参数无效或验证命令未通过安全校验，请检查标注字段',
              'focus_invalid_field',
              '定位错误字段',
              hostAlias,
            );
          }
          return {
            objective,
            acceptanceCriteria: criteria.map((ac, idx) => ({
              id: ac.id?.trim() || `ac-${idx + 1}`,
              title: ac.title.trim(),
              passes: Boolean(ac.passes),
              evidence: (ac.evidence ?? '').trim(),
              locked: Boolean(ac.locked || ac.passes),
            })),
            verifyCommand,
            maxIterations,
            autoRotateContext: Boolean(parsed.autoRotateContext),
            contextRotatePercent: rotatePct,
            completionPromise: parsed.completionPromise?.trim() || GOAL_DEFAULT_COMPLETION_PROMISE,
          };
        };

        const checkRatchet = (prev: GoalContractDto, next: GoalContractDto) => {
          const byId = new Map(next.acceptanceCriteria.map((a) => [a.id, a]));
          for (const prevAc of prev.acceptanceCriteria) {
            if (!prevAc.locked) continue;
            const cand = byId.get(prevAc.id);
            if (!cand || cand.title !== prevAc.title || !cand.locked || !cand.passes) {
              throw makeError(
                'GOAL_RATCHET_VIOLATION',
                '检测到已锁定验收项被尝试篡改，棘轮保护已拦截并维持原锁定标准',
                'view_locked_ratchet',
                '查看锁定清单',
                hostAlias,
              );
            }
          }
        };

        const prevGoal = targetTask.goalState ?? null;
        let nextGoal: GoalStateSnapshot;
        let nextTaskStatus: TaskDetail['status'] | null = null;
        const now = Date.now();
        const clientCmdId = nextCmdId();

        if (command.action.action === 'arm') {
          const contract = parseAndValidateContract(command.action.contract_json);
          if (prevGoal) checkRatchet(prevGoal.contract, contract);
          nextGoal = {
            contract,
            status: 'armed_running',
            currentIteration: 0,
            contextUsagePct: prevGoal?.contextUsagePct ?? 18,
            lastVerifyExitCode: null,
            lastVerifyOutputExcerpt: null,
            consecutiveStalledTurns: 0,
            statusReason: '已启用 Goal 2.0 自主闭环，正在按棘轮契约推进首轮迭代',
          };
        } else if (command.action.action === 'update') {
          if (!prevGoal) {
            throw makeError(
              'INVALID_GOAL_CONTRACT',
              '当前任务尚未挂载 Goal 2.0 契约，请先启用',
              'focus_invalid_field',
              '定位错误字段',
              hostAlias,
            );
          }
          const contract = parseAndValidateContract(command.action.contract_json);
          checkRatchet(prevGoal.contract, contract);
          nextGoal = {
            ...prevGoal,
            contract,
            statusReason: '已保存 Goal 2.0 契约调整并同步 .agents/task/goal.json',
          };
        } else if (command.action.action === 'pause') {
          if (!prevGoal) {
            throw makeError(
              'INVALID_GOAL_CONTRACT',
              '当前任务尚未挂载 Goal 2.0 契约',
              'dismiss',
              '我知道了',
              hostAlias,
            );
          }
          nextGoal = {
            ...prevGoal,
            status: 'paused',
            statusReason: '已暂停 Goal 2.0 自动续跑；如存在在途轮次将在本轮安全落定后停止',
          };
          nextTaskStatus = 'paused_standby';
        } else if (command.action.action === 'resume') {
          if (!prevGoal) {
            throw makeError(
              'INVALID_GOAL_CONTRACT',
              '当前任务尚未挂载 Goal 2.0 契约',
              'dismiss',
              '我知道了',
              hostAlias,
            );
          }
          nextGoal = {
            ...prevGoal,
            status: 'armed_running',
            consecutiveStalledTurns: 0,
            statusReason: '已恢复 Goal 2.0 自主闭环，正在续跑下一轮迭代',
          };
        } else if (command.action.action === 'verify_now') {
          if (!prevGoal) {
            throw makeError(
              'INVALID_GOAL_CONTRACT',
              '当前任务尚未挂载 Goal 2.0 契约',
              'dismiss',
              '我知道了',
              hostAlias,
            );
          }
          const allPassed =
            prevGoal.contract.acceptanceCriteria.length > 0 &&
            prevGoal.contract.acceptanceCriteria.every((ac) => ac.passes);
          const exitCode = allPassed ? 0 : 1;
          nextGoal = {
            ...prevGoal,
            status: allPassed ? 'completed' : prevGoal.status,
            lastVerifyExitCode: exitCode,
            lastVerifyOutputExcerpt: allPassed
              ? '[Verify Gate] exit 0 · 全部单元测试与静态合规校验通过'
              : '[Verify Gate] exit 1 · 仍有未锁定验收项待完成，已保留最新脱敏输出',
            statusReason: allPassed
              ? 'Goal 2.0 全部验收标准已锁定且宿主机 Verify Gate 验证通过，等待审阅 Diff'
              : '宿主机 Verify Gate 验证未通过（退出码 1）',
          };
          if (allPassed) {
            nextTaskStatus = 'under_review';
          }
        } else {
          if (!prevGoal) {
            throw makeError(
              'INVALID_GOAL_CONTRACT',
              '当前任务尚未挂载 Goal 2.0 契约',
              'dismiss',
              '我知道了',
              hostAlias,
            );
          }
          nextGoal = {
            ...prevGoal,
            status: 'stopped',
            statusReason: '已终止 Goal 2.0 自主模式，已保留全部代码改动与普通会话历史',
          };
          nextTaskStatus = 'paused_standby';
        }

        const scopeKey = `${hostId}:${targetTask.taskId}`;
        const artifacts = ensureArtifactMap(scopeKey);
        artifacts.set('.agents/task/goal.json', JSON.stringify(nextGoal.contract, null, 2));

        const lockedCount = nextGoal.contract.acceptanceCriteria.filter((a) => a.locked).length;
        const totalCount = nextGoal.contract.acceptanceCriteria.length;
        const outEvents: EventEnvelope[] = [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: targetTask.projectId,
            taskId: targetTask.taskId,
            sessionId: null,
            tsMs: now,
            causalityCmdId: clientCmdId,
            event: {
              kind: 'goal_iterated',
              iteration: nextGoal.currentIteration,
              verify_exit_code: nextGoal.lastVerifyExitCode,
              locked_ac_count: lockedCount,
              total_ac_count: totalCount,
              rotated: false,
              verify_output_excerpt: nextGoal.lastVerifyOutputExcerpt,
              goal_state: nextGoal,
              circuit_broken: nextGoal.status === 'circuit_broken',
            },
          },
        ];
        if (nextTaskStatus) {
          tasksByHost.set(
            hostId,
            existingTasks.map((t) =>
              t.taskId === targetTask.taskId
                ? { ...t, status: nextTaskStatus, goalState: nextGoal, updatedAtMs: now }
                : t,
            ),
          );
          outEvents.push({
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: targetTask.projectId,
            taskId: targetTask.taskId,
            sessionId: null,
            tsMs: now + 1,
            causalityCmdId: clientCmdId,
            event: {
              kind: 'task_status_changed',
              status: nextTaskStatus,
              reason: nextGoal.statusReason,
            },
          });
        } else {
          tasksByHost.set(
            hostId,
            existingTasks.map((t) =>
              t.taskId === targetTask.taskId ? { ...t, goalState: nextGoal, updatedAtMs: now } : t,
            ),
          );
        }
        emitEventBatch(hostId, outEvents);
        return { clientCmdId, queuedOffline: false };
      }

      if (command.type === 'switch_executor') {
        const hostAlias = snap?.hostAlias ?? DEFAULT_HOST_ALIAS;
        const isOffline =
          Boolean(options?.preferOfflineMailbox) ||
          snap?.routeTier === 'offline' ||
          snap?.phase === 'offline';
        const existingTasks = tasksByHost.get(hostId) ?? [];
        const targetTask = existingTasks.find((t) => t.taskId === command.task_id);
        if (!targetTask) {
          throw makeError(
            'INVALID_PROJECT_CONFIG',
            '目标任务不存在，请刷新任务列表后重试',
            'sync_latest_events',
            '同步最新状态',
            hostAlias,
          );
        }
        if (targetTask.status === 'completed' || targetTask.status === 'cancelled') {
          throw makeError(
            'INVALID_PROJECT_CONFIG',
            '已完结任务不可切换执行器',
            'dismiss',
            '我知道了',
            hostAlias,
          );
        }
        const nextChannel = command.channel_id?.trim() || 'default';
        const isSameHarness = command.target.harness === targetTask.defaultTriple.harness;
        if (isOffline) {
          const existing = queueByHost.get(hostId) ?? [];
          const currentUsed = existing.reduce((sum, item) => sum + item.byteLen, 0);
          const payloadBytes = 512;
          if (currentUsed + payloadBytes > MAILBOX_QUOTA_BYTES) {
            throw makeError(
              'MAILBOX_QUOTA_EXCEEDED',
              '离线密文信箱已满（8 MiB），请撤回部分待发指令或等待宿主机上线',
              'manage_offline_queue',
              '管理离线队列',
              hostAlias,
            );
          }
          const clientCmdId = nextCmdId();
          const now = Date.now();
          const item: OfflineQueueItem = {
            clientCmdId,
            hostId,
            summaryLabel: isSameHarness
              ? `切换订阅通道至 ${nextChannel}`
              : `切换执行器至 ${command.target.harness} · ${command.target.modelId}`,
            byteLen: payloadBytes,
            createdAtMs: now,
            expiresAtMs: now + MAILBOX_TTL_MS,
            taskId: command.task_id,
          };
          const nextQueue = [...existing, item];
          queueByHost.set(hostId, nextQueue);
          emitConnectionEvent({
            type: 'queue_updated',
            hostId,
            items: nextQueue.map((i) => ({ ...i })),
          });
          return { clientCmdId, queuedOffline: true };
        }

        if (!isSameHarness) {
          if ((targetTask.pendingApprovalCount ?? 0) > 0) {
            throw makeError(
              'INVALID_PROJECT_CONFIG',
              '请先处理当前待决权限审批，再执行跨执行器热切换',
              'dismiss',
              '我知道了',
              hostAlias,
            );
          }
          await delay(handoffSwitchLatencyMs);
          if (failNextHandoffSwitch) {
            failNextHandoffSwitch = false;
            throw makeError(
              'HANDOFF_ARTIFACT_FAILED',
              '跨执行器交接包生成失败，已安全保持原执行器会话不变',
              'retry_handoff_switch',
              '重试切换',
              hostAlias,
            );
          }
          if (!command.target.modelId.trim()) {
            throw makeError(
              'INVALID_PROJECT_CONFIG',
              '请指定目标执行器的模型 ID',
              'retry_operation',
              '我知道了',
              hostAlias,
            );
          }
          if (streamEngine.isTurnRunning()) {
            // Step 1 Safe Pause: settle active fixture turn before cross-harness handoff
            streamEngine.createController().completeActiveTurn({ taskId: targetTask.taskId });
          }
          const clientCmdId = nextCmdId();
          performCrossHarnessHandoffSync(
            hostId,
            targetTask,
            command.target,
            nextChannel,
            Boolean(command.enable_safe_switchback),
            clientCmdId,
          );
          return { clientCmdId, queuedOffline: false };
        }

        await delay(channelSwitchLatencyMs);
        if (failNextChannelSwitch) {
          failNextChannelSwitch = false;
          throw makeError(
            'TURN_EXECUTION_FAILED',
            `切换至订阅通道 ${nextChannel} 失败，已回滚原通道，会话上下文未受影响`,
            'retry_operation',
            '重试切换',
            hostAlias,
          );
        }
        if (streamEngine.isTurnRunning()) {
          throw makeError(
            'TURN_EXECUTION_FAILED',
            '当前任务正在执行中，请等待本轮完成或中断后再切换订阅通道',
            'retry_operation',
            '我知道了',
            hostAlias,
          );
        }
        if (!command.target.modelId.trim()) {
          throw makeError(
            'INVALID_PROJECT_CONFIG',
            '请指定目标执行器的模型 ID',
            'retry_operation',
            '我知道了',
            hostAlias,
          );
        }
        const toTriple = {
          harness: command.target.harness,
          modelId: command.target.modelId.trim(),
          effort: clampEffortForHarness(
            command.target.harness,
            command.target.modelId.trim(),
            command.target.effort,
            doctorByHost.get(hostId) ?? null,
          ),
        };
        const now = Date.now();
        tasksByHost.set(
          hostId,
          existingTasks.map((t) =>
            t.taskId === command.task_id
              ? {
                  ...t,
                  defaultTriple: toTriple,
                  channelId: nextChannel,
                  status: t.status === 'failed' ? 'paused_standby' : t.status,
                  updatedAtMs: now,
                }
              : t,
          ),
        );
        const clientCmdId = nextCmdId();
        const fromSessionId = `sess-${targetTask.taskId}-implementer`;
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: targetTask.projectId,
            taskId: targetTask.taskId,
            sessionId: fromSessionId,
            tsMs: now,
            causalityCmdId: clientCmdId,
            event: {
              kind: 'executor_switched',
              from_session_id: fromSessionId,
              to_session_id: fromSessionId,
              to: toTriple,
              lineage_count: 0,
              channel_id: nextChannel,
            },
          },
        ]);
        return { clientCmdId, queuedOffline: false };
      }

      if (command.type === 'takeover_external_session') {
        const hostAlias = snap?.hostAlias ?? DEFAULT_HOST_ALIAS;
        const isOffline =
          Boolean(options?.preferOfflineMailbox) ||
          snap?.routeTier === 'offline' ||
          snap?.phase === 'offline';
        if (isOffline) {
          throw makeError(
            'PAIRING_HOST_UNREACHABLE',
            '宿主机离线，需待宿主机恢复在线后校验外部终端锁状态再接管',
            'reconnect_now',
            '立即重连',
            hostAlias,
          );
        }
        await delay(externalActionLatencyMs);
        const hostMap = ensureHostExternalMap(hostId);
        const key = `${command.harness}:${command.external_id}`;
        const record =
          hostMap.get(key) ??
          Array.from(hostMap.values()).find(
            (r) =>
              r.summary.externalId === command.external_id && r.summary.harness === command.harness,
          );
        if (!record) {
          throw makeError(
            'INTERNAL_ERROR',
            '未找到目标外部终端会话，可能已被移除，请刷新扫描后重试',
            'retry_operation',
            '刷新扫描',
            hostAlias,
          );
        }
        if (forceRaceLockExternalId === command.external_id) {
          forceRaceLockExternalId = null;
          record.summary = { ...record.summary, lockedByExternal: true };
        }
        if (record.summary.lockedByExternal) {
          throw {
            code: 'EXTERNAL_SESSION_LOCKED',
            hostId: hostAlias,
            harness: command.harness,
            summary: '原终端仍在使用该会话，已切换为只读预览以防冲突',
            recovery: { kind: 'refresh_lock_state', label: '刷新锁状态' },
          } satisfies AppError;
        }

        const now = Date.now();
        const clientCmdId = nextCmdId();
        const existingTasks = tasksByHost.get(hostId) ?? [];
        const existingTaken = existingTasks.find(
          (t) =>
            t.externalTakeover?.externalId === command.external_id &&
            t.externalTakeover?.harness === command.harness,
        );

        if (existingTaken) {
          const deltaEntries = record.entries.slice(record.syncedEntryCount).map((e) => ({
            ...e,
            text: sanitizePreviewText(e.text),
          }));
          record.syncedEntryCount = record.entries.length;
          record.summary = { ...record.summary, takenOverTaskId: existingTaken.taskId };
          const updatedExt: ExternalTakeoverInfo = {
            externalId: command.external_id,
            harness: command.harness,
            released: false,
            resumeCommand: record.resumeCommand,
            syncedCursorBytes: record.summary.byteLen,
          };
          const updatedTask: TaskDetail = {
            ...existingTaken,
            externalTakeover: updatedExt,
            updatedAtMs: now,
          };
          tasksByHost.set(
            hostId,
            existingTasks.map((t) => (t.taskId === existingTaken.taskId ? updatedTask : t)),
          );
          emitEventBatch(hostId, [
            {
              hostId,
              eventSeq: ++doctorEventSeq,
              projectId: updatedTask.projectId,
              taskId: updatedTask.taskId,
              sessionId: `sess-${updatedTask.taskId}-external`,
              tsMs: now,
              causalityCmdId: clientCmdId,
              event: {
                kind: 'task_created',
                task: { ...updatedTask, defaultTriple: { ...updatedTask.defaultTriple } },
              },
            },
            {
              hostId,
              eventSeq: ++doctorEventSeq,
              projectId: updatedTask.projectId,
              taskId: updatedTask.taskId,
              sessionId: `sess-${updatedTask.taskId}-external`,
              tsMs: now,
              causalityCmdId: clientCmdId,
              event: {
                kind: 'external_session_synced',
                external_id: command.external_id,
                harness: command.harness,
                locked_by_external: false,
                delta_items: deltaEntries.length,
                released: false,
                resume_command: record.resumeCommand,
                appended_entries: deltaEntries,
              },
            },
          ]);
          return { clientCmdId, queuedOffline: false };
        }

        // Auto-match or register project for the external session's repository path
        const hostProjects = projectsByHost.get(hostId) ?? [];
        const normalizedRepoPath = normalizeDisplayRepoPath(record.summary.repoPath);
        const existingProject = hostProjects.find(
          (p) => normalizeDisplayRepoPath(p.repoPath) === normalizedRepoPath,
        );
        const eventsToEmit: EventEnvelope[] = [];
        let project: ProjectSummary;
        if (existingProject) {
          project = existingProject;
        } else {
          const derivedName =
            normalizedRepoPath.split('/').filter(Boolean).pop() ?? `repo-${projectCounter}`;
          project = {
            projectId: `proj-${String(projectCounter++).padStart(2, '0')}`,
            name: derivedName,
            repoPath: normalizedRepoPath,
            githubRepo: null,
            defaultBranch: record.summary.branchName ?? 'main',
            safeCommands: [],
            deployCommand: null,
            maxConcurrent: 3,
            fallbackChain: cloneDefaultProjectFallbackChain(),
            createdAtMs: now,
          };
          projectsByHost.set(hostId, [...hostProjects, project]);
          eventsToEmit.push({
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: project.projectId,
            taskId: null,
            sessionId: null,
            tsMs: now,
            causalityCmdId: clientCmdId,
            event: {
              kind: 'project_registered',
              project: {
                ...project,
                safeCommands: [...project.safeCommands],
                fallbackChain: (project.fallbackChain ?? []).map((t) => ({ ...t })),
              },
            },
          });
        }

        const taskId = `task-ext-${String(taskCounter++).padStart(3, '0')}`;
        const initialEntries = record.entries.slice(-12).map((e) => ({
          ...e,
          text: sanitizePreviewText(e.text),
        }));
        record.syncedEntryCount = record.entries.length;
        record.summary = { ...record.summary, takenOverTaskId: taskId };

        const extInfo: ExternalTakeoverInfo = {
          externalId: command.external_id,
          harness: command.harness,
          released: false,
          resumeCommand: record.resumeCommand,
          syncedCursorBytes: record.summary.byteLen,
        };
        const branchName = record.summary.branchName ?? project.defaultBranch;
        const createdTask: TaskDetail = {
          hostId,
          taskId,
          projectId: project.projectId,
          title: record.summary.title || `接管外部会话 · ${command.external_id}`,
          workMode: 'main_dir',
          status: 'paused_standby',
          lastTurnSeq: 0,
          permissionLevel: 'supervised',
          defaultTriple: defaultTripleForExternalHarness(command.harness),
          channelId: 'default',
          disposalPolicy: 'keep_worktree',
          branchName,
          baseBranch: branchName,
          worktreePath: normalizedRepoPath,
          pendingApprovalCount: 0,
          sessionTrustRules: [],
          externalTakeover: extInfo,
          createdAtMs: now,
          updatedAtMs: now,
        };
        tasksByHost.set(hostId, [createdTask, ...existingTasks]);

        eventsToEmit.push(
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: project.projectId,
            taskId,
            sessionId: `sess-${taskId}-external`,
            tsMs: now,
            causalityCmdId: clientCmdId,
            event: {
              kind: 'task_created',
              task: { ...createdTask, defaultTriple: { ...createdTask.defaultTriple } },
            },
          },
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: project.projectId,
            taskId,
            sessionId: `sess-${taskId}-external`,
            tsMs: now,
            causalityCmdId: clientCmdId,
            event: {
              kind: 'external_session_synced',
              external_id: command.external_id,
              harness: command.harness,
              locked_by_external: false,
              delta_items: initialEntries.length,
              released: false,
              resume_command: record.resumeCommand,
              appended_entries: initialEntries,
            },
          },
        );
        emitEventBatch(hostId, eventsToEmit);
        return { clientCmdId, queuedOffline: false };
      }

      if (command.type === 'release_external_session') {
        const hostAlias = snap?.hostAlias ?? DEFAULT_HOST_ALIAS;
        const isOffline =
          Boolean(options?.preferOfflineMailbox) ||
          snap?.routeTier === 'offline' ||
          snap?.phase === 'offline';
        if (isOffline) {
          const existing = queueByHost.get(hostId) ?? [];
          const currentUsed = existing.reduce((sum, item) => sum + item.byteLen, 0);
          const payloadBytes = 512;
          if (currentUsed + payloadBytes > MAILBOX_QUOTA_BYTES) {
            throw makeError(
              'MAILBOX_QUOTA_EXCEEDED',
              '离线密文信箱已满（8 MiB），请撤回部分待发指令或等待宿主机上线',
              'manage_offline_queue',
              '管理离线队列',
              hostAlias,
            );
          }
          const clientCmdId = nextCmdId();
          const now = Date.now();
          const item: OfflineQueueItem = {
            clientCmdId,
            hostId,
            summaryLabel: '释放外部会话回本地终端 CLI',
            byteLen: payloadBytes,
            createdAtMs: now,
            expiresAtMs: now + MAILBOX_TTL_MS,
            taskId: command.task_id,
          };
          const nextQueue = [...existing, item];
          queueByHost.set(hostId, nextQueue);
          emitConnectionEvent({
            type: 'queue_updated',
            hostId,
            items: nextQueue.map((i) => ({ ...i })),
          });
          return { clientCmdId, queuedOffline: true };
        }

        await delay(externalActionLatencyMs);
        const existingTasks = tasksByHost.get(hostId) ?? [];
        const targetTask = existingTasks.find((t) => t.taskId === command.task_id);
        if (!targetTask || !targetTask.externalTakeover) {
          throw makeError(
            'INTERNAL_ERROR',
            '当前任务不是外部接管会话，无法执行释放',
            'dismiss',
            '我知道了',
            hostAlias,
          );
        }
        if (streamEngine.isTurnRunning() || targetTask.status === 'running') {
          throw makeError(
            'TURN_EXECUTION_FAILED',
            '当前轮次正在执行中，请先等待完成或中断后再释放回本地终端',
            'dismiss',
            '我知道了',
            hostAlias,
          );
        }
        const now = Date.now();
        const clientCmdId = nextCmdId();
        const ext = targetTask.externalTakeover;
        const resumeCmd =
          ext.resumeCommand || buildOfficialResumeCommand(ext.harness, ext.externalId);
        const updatedTask: TaskDetail = {
          ...targetTask,
          externalTakeover: {
            ...ext,
            released: true,
            resumeCommand: resumeCmd,
          },
          updatedAtMs: now,
        };
        tasksByHost.set(
          hostId,
          existingTasks.map((t) => (t.taskId === command.task_id ? updatedTask : t)),
        );
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: targetTask.projectId,
            taskId: targetTask.taskId,
            sessionId: `sess-${targetTask.taskId}-external`,
            tsMs: now,
            causalityCmdId: clientCmdId,
            event: {
              kind: 'external_session_synced',
              external_id: ext.externalId,
              harness: ext.harness,
              locked_by_external: false,
              delta_items: 0,
              released: true,
              resume_command: resumeCmd,
              appended_entries: [],
            },
          },
        ]);
        return { clientCmdId, queuedOffline: false };
      }

      if (command.type === 'sync_external_session_delta') {
        const hostAlias = snap?.hostAlias ?? DEFAULT_HOST_ALIAS;
        const isOffline =
          Boolean(options?.preferOfflineMailbox) ||
          snap?.routeTier === 'offline' ||
          snap?.phase === 'offline';
        if (isOffline) {
          const existing = queueByHost.get(hostId) ?? [];
          const currentUsed = existing.reduce((sum, item) => sum + item.byteLen, 0);
          const payloadBytes = 512;
          if (currentUsed + payloadBytes > MAILBOX_QUOTA_BYTES) {
            throw makeError(
              'MAILBOX_QUOTA_EXCEEDED',
              '离线密文信箱已满（8 MiB），请撤回部分待发指令或等待宿主机上线',
              'manage_offline_queue',
              '管理离线队列',
              hostAlias,
            );
          }
          const clientCmdId = nextCmdId();
          const now = Date.now();
          const item: OfflineQueueItem = {
            clientCmdId,
            hostId,
            summaryLabel: '按字节游标同步外部终端新增对话',
            byteLen: payloadBytes,
            createdAtMs: now,
            expiresAtMs: now + MAILBOX_TTL_MS,
            taskId: command.task_id,
          };
          const nextQueue = [...existing, item];
          queueByHost.set(hostId, nextQueue);
          emitConnectionEvent({
            type: 'queue_updated',
            hostId,
            items: nextQueue.map((i) => ({ ...i })),
          });
          return { clientCmdId, queuedOffline: true };
        }

        await delay(externalActionLatencyMs);
        const existingTasks = tasksByHost.get(hostId) ?? [];
        const targetTask = existingTasks.find((t) => t.taskId === command.task_id);
        if (!targetTask || !targetTask.externalTakeover) {
          throw makeError(
            'INTERNAL_ERROR',
            '当前任务未关联外部 CLI 会话，无法按游标追平增量',
            'dismiss',
            '我知道了',
            hostAlias,
          );
        }
        const ext = targetTask.externalTakeover;
        const hostMap = ensureHostExternalMap(hostId);
        const record =
          hostMap.get(`${ext.harness}:${ext.externalId}`) ??
          Array.from(hostMap.values()).find((r) => r.summary.externalId === ext.externalId);
        const deltaEntries = record
          ? record.entries.slice(record.syncedEntryCount).map((e) => ({
              ...e,
              text: sanitizePreviewText(e.text),
            }))
          : [];
        if (record) {
          record.syncedEntryCount = record.entries.length;
        }
        const now = Date.now();
        const clientCmdId = nextCmdId();
        const nextCursorBytes = record ? record.summary.byteLen : ext.syncedCursorBytes;
        const resumeCmd =
          ext.resumeCommand || buildOfficialResumeCommand(ext.harness, ext.externalId);
        tasksByHost.set(
          hostId,
          existingTasks.map((t) =>
            t.taskId === command.task_id
              ? {
                  ...t,
                  externalTakeover: {
                    ...ext,
                    syncedCursorBytes: nextCursorBytes,
                    resumeCommand: resumeCmd,
                  },
                  updatedAtMs: now,
                }
              : t,
          ),
        );
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: targetTask.projectId,
            taskId: targetTask.taskId,
            sessionId: `sess-${targetTask.taskId}-external`,
            tsMs: now,
            causalityCmdId: clientCmdId,
            event: {
              kind: 'external_session_synced',
              external_id: ext.externalId,
              harness: ext.harness,
              locked_by_external: record?.summary.lockedByExternal ?? false,
              delta_items: deltaEntries.length,
              released: ext.released,
              resume_command: resumeCmd,
              appended_entries: deltaEntries,
            },
          },
        ]);
        return { clientCmdId, queuedOffline: false };
      }

      if (command.type === 'decide_plan') {
        const hostAlias = snap?.hostAlias ?? DEFAULT_HOST_ALIAS;
        const existingTasks = tasksByHost.get(hostId) ?? [];
        const matchedTask =
          existingTasks.find((t) => t.activePlan?.planId === command.plan_id) ??
          existingTasks.find((t) => Boolean(t.activePlan)) ??
          existingTasks[0];
        const isOffline =
          Boolean(options?.preferOfflineMailbox) ||
          snap?.routeTier === 'offline' ||
          snap?.phase === 'offline';

        if (isOffline) {
          const existing = queueByHost.get(hostId) ?? [];
          const currentUsed = existing.reduce((sum, item) => sum + item.byteLen, 0);
          const payloadBytes = Math.max(
            512,
            new TextEncoder().encode(JSON.stringify(command)).byteLength * 2 + 256,
          );
          if (currentUsed + payloadBytes > MAILBOX_QUOTA_BYTES) {
            throw makeError(
              'MAILBOX_QUOTA_EXCEEDED',
              '离线密文信箱已满（8 MiB），请撤回部分待发指令或等待宿主机上线',
              'manage_offline_queue',
              '管理离线队列',
              hostAlias,
            );
          }
          const clientCmdId = nextCmdId();
          const now = Date.now();
          const item: OfflineQueueItem = {
            clientCmdId,
            hostId,
            summaryLabel: command.approved ? '批准 DAG 执行计划' : '附意见退回 DAG 计划重排',
            byteLen: payloadBytes,
            createdAtMs: now,
            expiresAtMs: now + MAILBOX_TTL_MS,
            taskId: matchedTask?.taskId ?? null,
          };
          const nextQueue = [...existing, item];
          queueByHost.set(hostId, nextQueue);
          emitConnectionEvent({
            type: 'queue_updated',
            hostId,
            items: nextQueue.map((i) => ({ ...i })),
          });
          if (snap) {
            putSnapshot({
              ...snap,
              offlineQueuedCount: nextQueue.length,
              offlineUsedBytes: nextQueue.reduce((sum, q) => sum + q.byteLen, 0),
            });
          }
          return { clientCmdId, queuedOffline: true };
        }

        await delay(planDecisionLatencyMs);
        if (failNextPlanDecision) {
          const code = failNextPlanDecision;
          failNextPlanDecision = null;
          if (code === 'PLAN_ALREADY_DECIDED') {
            throw makeError(
              'PLAN_ALREADY_DECIDED',
              '该计划已由其他设备完成裁决，已同步最新状态',
              'sync_latest_events',
              '同步最新状态',
              hostAlias,
            );
          }
          throw makeError(
            code,
            '提交的执行计划存在循环依赖或步骤结构无效，已要求编排者重新整理',
            'sync_latest_events',
            '同步最新状态',
            hostAlias,
          );
        }

        if (!matchedTask || !matchedTask.activePlan || matchedTask.activePlan.planId !== command.plan_id) {
          throw makeError(
            'INVALID_PLAN_DAG',
            '未找到目标执行计划或计划编号无效，请同步最新状态',
            'sync_latest_events',
            '同步最新状态',
            hostAlias,
          );
        }

        if (matchedTask.status === 'completed' || matchedTask.status === 'cancelled') {
          throw makeError(
            'INVALID_PLAN_DAG',
            '已完结任务不可操作历史计划',
            'sync_latest_events',
            '同步最新状态',
            hostAlias,
          );
        }

        if (matchedTask.activePlan.status !== 'pending_approval') {
          throw makeError(
            'PLAN_ALREADY_DECIDED',
            '该计划已由其他设备完成裁决，已同步最新状态',
            'sync_latest_events',
            '同步最新状态',
            hostAlias,
          );
        }

        const sanitizedFeedback = command.feedback ? sanitizePreviewText(command.feedback.trim()) : null;
        if (!command.approved) {
          if (!sanitizedFeedback || sanitizedFeedback.length < 2 || sanitizedFeedback.length > 4000) {
            throw makeError(
              'INVALID_PLAN_DAG',
              '请填写至少一句具体修改意见后再退回重排',
              'dismiss',
              '继续修改',
              hostAlias,
            );
          }
        }

        const now = Date.now();
        const clientCmdId = nextCmdId();
        const decidedPlan: PlanDagSnapshot = {
          ...matchedTask.activePlan,
          status: command.approved ? 'approved' : 'revision_requested',
          feedback: command.approved ? null : sanitizedFeedback,
          decidedBy: '桌面端',
          decidedAtMs: now,
        };
        const nextTaskStatus = command.approved ? ('running' as const) : ('planning' as const);
        tasksByHost.set(
          hostId,
          existingTasks.map((t) =>
            t.taskId === matchedTask.taskId
              ? {
                  ...t,
                  status: nextTaskStatus,
                  activePlan: decidedPlan,
                  updatedAtMs: now,
                }
              : t,
          ),
        );
        ensureArtifactMap(`${hostId}:${matchedTask.taskId}`).set(
          '.agents/task/plan.json',
          JSON.stringify(decidedPlan, null, 2),
        );

        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: matchedTask.projectId,
            taskId: matchedTask.taskId,
            sessionId: `sess-${matchedTask.taskId}-orchestrator`,
            tsMs: now,
            causalityCmdId: clientCmdId,
            event: {
              kind: 'plan_decided',
              plan_id: command.plan_id,
              approved: command.approved,
              feedback: command.approved ? null : sanitizedFeedback,
              decided_by: '桌面端',
            },
          },
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: matchedTask.projectId,
            taskId: matchedTask.taskId,
            sessionId: `sess-${matchedTask.taskId}-orchestrator`,
            tsMs: now + 1,
            causalityCmdId: clientCmdId,
            event: {
              kind: 'task_status_changed',
              status: nextTaskStatus,
              reason: command.approved
                ? '已批准 4 步 DAG 执行计划，唤醒编排者继续推进'
                : '已附修改意见退回编排者重排计划',
            },
          },
        ]);

        // Deterministic S-24 roundtrip: revising `plan-s24-v1` prompts orchestrator to submit revised `plan-s24-rev2`
        if (!command.approved && command.plan_id === 'plan-s24-v1') {
          const targetTaskId = matchedTask.taskId;
          const targetProjectId = matchedTask.projectId;
          const hint = sanitizedFeedback ?? '补充安全回归步骤';
          const timer = window.setTimeout(() => {
            const currentTasks = tasksByHost.get(hostId) ?? [];
            const liveTask = currentTasks.find((t) => t.taskId === targetTaskId);
            if (!liveTask || liveTask.status === 'completed' || liveTask.status === 'cancelled') {
              return;
            }
            const revNow = Date.now();
            const revSteps = makeDefaultS24FourStepNodes(hint);
            const revPlan: PlanDagSnapshot = {
              planId: 'plan-s24-rev2',
              taskId: targetTaskId,
              summary: '根据修订意见重排后的 4 步 DAG 执行计划',
              steps: revSteps,
              status: 'pending_approval',
              feedback: null,
              decidedBy: null,
              createdAtMs: revNow,
              decidedAtMs: null,
            };
            tasksByHost.set(
              hostId,
              currentTasks.map((t) =>
                t.taskId === targetTaskId
                  ? {
                      ...t,
                      status: 'awaiting_approval',
                      activePlan: revPlan,
                      updatedAtMs: revNow,
                    }
                  : t,
              ),
            );
            ensureArtifactMap(`${hostId}:${targetTaskId}`).set(
              '.agents/task/plan.json',
              JSON.stringify(revPlan, null, 2),
            );
            emitEventBatch(hostId, [
              {
                hostId,
                eventSeq: ++doctorEventSeq,
                projectId: targetProjectId,
                taskId: targetTaskId,
                sessionId: `sess-${targetTaskId}-orchestrator`,
                tsMs: revNow,
                causalityCmdId: null,
                event: {
                  kind: 'plan_submitted',
                  plan_id: revPlan.planId,
                  steps_json: JSON.stringify(revSteps),
                  summary: revPlan.summary,
                  plan: revPlan,
                },
              },
              {
                hostId,
                eventSeq: ++doctorEventSeq,
                projectId: targetProjectId,
                taskId: targetTaskId,
                sessionId: `sess-${targetTaskId}-orchestrator`,
                tsMs: revNow + 1,
                causalityCmdId: null,
                event: {
                  kind: 'task_status_changed',
                  status: 'awaiting_approval',
                  reason: '编排者已按修改意见提交新版 4 步 DAG 计划，等待确认',
                },
              },
            ]);
          }, 60);
          planReviseTimers.push(timer);
        }

        return { clientCmdId, queuedOffline: false };
      }

      if (command.type === 'upsert_team_template') {
        const hostAlias = snap?.hostAlias ?? DEFAULT_HOST_ALIAS;
        const validation = validateTeamTemplateDraft(command.template);
        if (!validation.valid) {
          throw makeError(
            'INVALID_TEAM_TEMPLATE',
            validation.firstError ?? '团队模板配置无效：审查者与监督者槽位必须保持只读',
            'focus_invalid_field',
            '定位错误字段',
            hostAlias,
          );
        }
        const existingList = ensureTeamTemplates(hostId);
        const existing = existingList.find((t) => t.templateId === command.template.templateId);
        if (existing?.isBuiltin) {
          throw makeError(
            'BUILTIN_TEMPLATE_IMMUTABLE',
            '内置旗舰 5 角色模板不可修改或删除，可基于其新建自定义模板',
            'duplicate_template',
            '复制为新模板',
            hostAlias,
          );
        }
        const isOffline =
          Boolean(options?.preferOfflineMailbox) ||
          snap?.routeTier === 'offline' ||
          snap?.phase === 'offline';
        if (isOffline) {
          const existingQ = queueByHost.get(hostId) ?? [];
          const currentUsed = existingQ.reduce((sum, item) => sum + item.byteLen, 0);
          const clientCmdId = nextCmdId();
          const now = Date.now();
          const item: OfflineQueueItem = {
            clientCmdId,
            hostId,
            summaryLabel: `保存团队模板：${command.template.name.trim()}`,
            byteLen: 1024,
            createdAtMs: now,
            expiresAtMs: now + MAILBOX_TTL_MS,
            taskId: null,
          };
          const nextQueue = [...existingQ, item];
          queueByHost.set(hostId, nextQueue);
          if (snap) {
            putSnapshot({
              ...snap,
              phase: 'offline',
              routeTier: 'offline',
              rttUs: null,
              offlineQueuedCount: nextQueue.length,
              offlineUsedBytes: currentUsed + 1024,
            });
          }
          emitConnectionEvent({
            type: 'queue_updated',
            hostId,
            items: nextQueue.map((i) => ({ ...i })),
          });
          return { clientCmdId, queuedOffline: true };
        }
        await delay(teamTemplateLatencyMs);
        const sanitized = sanitizeTemplateForSubmit(command.template);
        const nextList = existing
          ? existingList.map((t) => (t.templateId === sanitized.templateId ? sanitized : t))
          : [...existingList, sanitized];
        teamTemplatesByHost.set(hostId, nextList);
        const clientCmdId = nextCmdId();
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: null,
            taskId: null,
            sessionId: null,
            tsMs: Date.now(),
            causalityCmdId: clientCmdId,
            event: {
              kind: 'team_templates_updated',
              templates: nextList.map((t) => cloneTeamTemplate(t)),
            },
          },
        ]);
        return { clientCmdId, queuedOffline: false };
      }

      if (command.type === 'delete_team_template') {
        const hostAlias = snap?.hostAlias ?? DEFAULT_HOST_ALIAS;
        const existingList = ensureTeamTemplates(hostId);
        const target = existingList.find((t) => t.templateId === command.template_id);
        if (target?.isBuiltin || command.template_id === BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID) {
          throw makeError(
            'BUILTIN_TEMPLATE_IMMUTABLE',
            '内置旗舰 5 角色模板不可删除，可基于其新建自定义模板',
            'duplicate_template',
            '复制为新模板',
            hostAlias,
          );
        }
        const isOffline =
          Boolean(options?.preferOfflineMailbox) ||
          snap?.routeTier === 'offline' ||
          snap?.phase === 'offline';
        if (isOffline) {
          const existingQ = queueByHost.get(hostId) ?? [];
          const currentUsed = existingQ.reduce((sum, item) => sum + item.byteLen, 0);
          const clientCmdId = nextCmdId();
          const now = Date.now();
          const item: OfflineQueueItem = {
            clientCmdId,
            hostId,
            summaryLabel: `删除自定义团队模板：${target?.name ?? command.template_id}`,
            byteLen: 512,
            createdAtMs: now,
            expiresAtMs: now + MAILBOX_TTL_MS,
            taskId: null,
          };
          const nextQueue = [...existingQ, item];
          queueByHost.set(hostId, nextQueue);
          if (snap) {
            putSnapshot({
              ...snap,
              phase: 'offline',
              routeTier: 'offline',
              rttUs: null,
              offlineQueuedCount: nextQueue.length,
              offlineUsedBytes: currentUsed + 512,
            });
          }
          emitConnectionEvent({
            type: 'queue_updated',
            hostId,
            items: nextQueue.map((i) => ({ ...i })),
          });
          return { clientCmdId, queuedOffline: true };
        }
        await delay(teamTemplateLatencyMs);
        const nextList = existingList.filter((t) => t.templateId !== command.template_id);
        teamTemplatesByHost.set(hostId, nextList);
        const clientCmdId = nextCmdId();
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: null,
            taskId: null,
            sessionId: null,
            tsMs: Date.now(),
            causalityCmdId: clientCmdId,
            event: {
              kind: 'team_templates_updated',
              templates: nextList.map((t) => cloneTeamTemplate(t)),
            },
          },
        ]);
        return { clientCmdId, queuedOffline: false };
      }

      if (command.type === 'decide_agents_md_sync') {
        const hostAlias = snap?.hostAlias ?? DEFAULT_HOST_ALIAS;
        const isOffline =
          Boolean(options?.preferOfflineMailbox) ||
          snap?.routeTier === 'offline' ||
          snap?.phase === 'offline';
        if (isOffline) {
          const existingQ = queueByHost.get(hostId) ?? [];
          const currentUsed = existingQ.reduce((sum, item) => sum + item.byteLen, 0);
          const clientCmdId = nextCmdId();
          const now = Date.now();
          const item: OfflineQueueItem = {
            clientCmdId,
            hostId,
            summaryLabel: command.approved
              ? '批准写入仓库根 AGENTS.md'
              : '拒绝仓库根 AGENTS.md 更改',
            byteLen: 512,
            createdAtMs: now,
            expiresAtMs: now + MAILBOX_TTL_MS,
            taskId: command.task_id,
          };
          const nextQueue = [...existingQ, item];
          queueByHost.set(hostId, nextQueue);
          if (snap) {
            putSnapshot({
              ...snap,
              phase: 'offline',
              routeTier: 'offline',
              rttUs: null,
              offlineQueuedCount: nextQueue.length,
              offlineUsedBytes: currentUsed + 512,
            });
          }
          emitConnectionEvent({
            type: 'queue_updated',
            hostId,
            items: nextQueue.map((i) => ({ ...i })),
          });
          return { clientCmdId, queuedOffline: true };
        }

        await delay(agentsMdDecisionLatencyMs);
        if (failNextAgentsMdDecision) {
          const code = failNextAgentsMdDecision;
          failNextAgentsMdDecision = null;
          throw makeError(
            code,
            code === 'AGENTS_MD_BASELINE_CONFLICT'
              ? '仓库根 AGENTS.md 在审批期间已被修改，已中止覆写以防丢失改动'
              : '裁决 AGENTS.md 提案失败，请同步最新状态后重试',
            'sync_latest_state',
            '同步最新状态',
            hostAlias,
          );
        }

        const now = Date.now();
        const existingTasks = tasksByHost.get(hostId) ?? [];
        const targetTask = existingTasks.find((t) => t.taskId === command.task_id);
        const clientCmdId = nextCmdId();
        if (targetTask?.teamTopology) {
          const existingProp = targetTask.teamTopology.agentsMdProposals.find(
            (p) => p.proposalId === command.proposal_id,
          );
          if (existingProp && existingProp.status !== 'pending_approval') {
            return { clientCmdId, queuedOffline: false };
          }
          tasksByHost.set(
            hostId,
            existingTasks.map((t) => {
              if (t.taskId !== command.task_id || !t.teamTopology) return t;
              return {
                ...t,
                teamTopology: {
                  ...t.teamTopology,
                  agentsMdProposals: t.teamTopology.agentsMdProposals.map((p) =>
                    p.proposalId === command.proposal_id
                      ? {
                          ...p,
                          status: command.approved ? 'approved' : 'revision_requested',
                          decidedBy: '桌面端',
                        }
                      : p,
                  ),
                },
                updatedAtMs: now,
              };
            }),
          );
        }

        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: targetTask?.projectId ?? null,
            taskId: command.task_id,
            sessionId: `sess-${command.task_id}-orchestrator`,
            tsMs: now,
            causalityCmdId: clientCmdId,
            event: {
              kind: 'agents_md_sync_decided',
              proposal_id: command.proposal_id,
              approved: command.approved,
              decided_by: '桌面端',
            },
          },
        ]);
        return { clientCmdId, queuedOffline: false };
      }

      if (command.type === 'trigger_supervisor_now') {
        const hostAlias = snap?.hostAlias ?? DEFAULT_HOST_ALIAS;
        const isOffline =
          Boolean(options?.preferOfflineMailbox) ||
          snap?.routeTier === 'offline' ||
          snap?.phase === 'offline';
        if (isOffline) {
          throw makeError(
            'PAIRING_HOST_UNREACHABLE',
            '宿主机离线，恢复在线后可手动唤醒巡检',
            'reconnect_now',
            '立即重连',
            hostAlias,
          );
        }
        await delay(supervisorTriggerLatencyMs);
        if (failNextSupervisorTrigger) {
          const code = failNextSupervisorTrigger;
          failNextSupervisorTrigger = null;
          throw makeError(
            code,
            '唤醒监督者失败，已保留原任务态',
            'retry_operation',
            '重试操作',
            hostAlias,
          );
        }
        const now = Date.now();
        const existingTasks = tasksByHost.get(hostId) ?? [];
        const targetTask = existingTasks.find((t) => t.taskId === command.task_id);
        const clientCmdId = nextCmdId();
        const noteSummary =
          '已以只读权限完成按需无状态巡检，确认无阻塞风险，监督进程已退出归零。';
        const nextEventSeq = ++doctorEventSeq;
        if (targetTask?.teamTopology) {
          const prevSup: SupervisorStatusSnapshot = targetTask.teamTopology.supervisor ?? {
            activeFlight: false,
            zeroResidentProcess: true,
            lastInspectedEventSeq: nextEventSeq,
            lastWakeupAtMs: now,
            nextPeriodicCheckAtMs: now + 15 * 60 * 1000,
            stallDeadlineAtMs: now + 20 * 60 * 1000,
            sharedQuotaThrottled: false,
            coalescedPendingTriggers: 0,
            activeEscalation: null,
            recentNotes: [],
          };
          const newEntry: SupervisorNoteEntry = {
            noteId: `sn-manual-${nextEventSeq}`,
            trigger: 'event',
            summary: noteSummary,
            escalated: false,
            createdAtMs: now,
          };
          const nextSup: SupervisorStatusSnapshot = {
            ...prevSup,
            activeFlight: false,
            zeroResidentProcess: true,
            lastInspectedEventSeq: nextEventSeq,
            lastWakeupAtMs: now,
            nextPeriodicCheckAtMs:
              now + (prevSup.sharedQuotaThrottled ? 45 : 15) * 60 * 1000,
            coalescedPendingTriggers: 0,
            recentNotes: [...prevSup.recentNotes, newEntry].slice(-200),
          };
          const nextTopo: TaskTeamTopologySnapshot = {
            ...targetTask.teamTopology,
            supervisor: nextSup,
          };
          tasksByHost.set(
            hostId,
            existingTasks.map((t) =>
              t.taskId === command.task_id
                ? { ...t, teamTopology: nextTopo, updatedAtMs: now }
                : t,
            ),
          );
          emitEventBatch(hostId, [
            {
              hostId,
              eventSeq: nextEventSeq,
              projectId: targetTask.projectId,
              taskId: targetTask.taskId,
              sessionId: `sess-${targetTask.taskId}-supervisor`,
              tsMs: now,
              causalityCmdId: clientCmdId,
              event: {
                kind: 'supervisor_noted',
                trigger: 'event',
                note: noteSummary,
                escalated: false,
              },
            },
            {
              hostId,
              eventSeq: ++doctorEventSeq,
              projectId: targetTask.projectId,
              taskId: targetTask.taskId,
              sessionId: `sess-${targetTask.taskId}-supervisor`,
              tsMs: now,
              causalityCmdId: clientCmdId,
              event: {
                kind: 'team_topology_updated',
                topology: nextTopo,
              },
            },
          ]);
        }
        return { clientCmdId, queuedOffline: false };
      }

      if (command.type === 'resolve_supervisor_escalation') {
        const hostAlias = snap?.hostAlias ?? DEFAULT_HOST_ALIAS;
        const isOffline =
          Boolean(options?.preferOfflineMailbox) ||
          snap?.routeTier === 'offline' ||
          snap?.phase === 'offline';
        if (isOffline) {
          const existingQ = queueByHost.get(hostId) ?? [];
          const currentUsed = existingQ.reduce((sum, item) => sum + item.byteLen, 0);
          const clientCmdId = nextCmdId();
          const now = Date.now();
          const summaryLabel = command.pause_task
            ? `响应监督升级告警并暂停任务（${command.escalation_id}）`
            : command.steer_prompt
              ? `采纳监督建议注入引导（${command.escalation_id}）`
              : `确认监督升级告警已知晓（${command.escalation_id}）`;
          const item: OfflineQueueItem = {
            clientCmdId,
            hostId,
            summaryLabel,
            byteLen: 512,
            createdAtMs: now,
            expiresAtMs: now + MAILBOX_TTL_MS,
            taskId: command.task_id,
          };
          const nextQueue = [...existingQ, item];
          queueByHost.set(hostId, nextQueue);
          if (snap) {
            putSnapshot({
              ...snap,
              phase: 'offline',
              routeTier: 'offline',
              rttUs: null,
              offlineQueuedCount: nextQueue.length,
              offlineUsedBytes: currentUsed + 512,
            });
          }
          emitConnectionEvent({
            type: 'queue_updated',
            hostId,
            items: nextQueue.map((i) => ({ ...i })),
          });
          return { clientCmdId, queuedOffline: true };
        }

        await delay(escalationResolveLatencyMs);
        if (failNextEscalationResolve) {
          const code = failNextEscalationResolve;
          failNextEscalationResolve = null;
          throw makeError(
            code,
            '处置监督升级告警失败，已保留告警条与原任务态',
            'retry_operation',
            '重试操作',
            hostAlias,
          );
        }

        const now = Date.now();
        const existingTasks = tasksByHost.get(hostId) ?? [];
        const targetTask = existingTasks.find((t) => t.taskId === command.task_id);
        const clientCmdId = nextCmdId();
        const eventsToEmit: EventEnvelope[] = [];
        if (targetTask?.teamTopology?.supervisor) {
          const prevSup = targetTask.teamTopology.supervisor;
          const nextEsc =
            prevSup.activeEscalation &&
            prevSup.activeEscalation.escalationId === command.escalation_id
              ? { ...prevSup.activeEscalation, acknowledged: true }
              : prevSup.activeEscalation;
          const nextTopo: TaskTeamTopologySnapshot = {
            ...targetTask.teamTopology,
            supervisor: {
              ...prevSup,
              activeEscalation: nextEsc,
            },
          };
          const nextStatus = command.pause_task ? 'paused_standby' : targetTask.status;
          tasksByHost.set(
            hostId,
            existingTasks.map((t) =>
              t.taskId === command.task_id
                ? {
                    ...t,
                    status: nextStatus,
                    teamTopology: nextTopo,
                    updatedAtMs: now,
                  }
                : t,
            ),
          );
          eventsToEmit.push({
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: targetTask.projectId,
            taskId: targetTask.taskId,
            sessionId: `sess-${targetTask.taskId}-supervisor`,
            tsMs: now,
            causalityCmdId: clientCmdId,
            event: {
              kind: 'team_topology_updated',
              topology: nextTopo,
            },
          });
          if (command.pause_task) {
            eventsToEmit.push({
              hostId,
              eventSeq: ++doctorEventSeq,
              projectId: targetTask.projectId,
              taskId: targetTask.taskId,
              sessionId: null,
              tsMs: now + 1,
              causalityCmdId: clientCmdId,
              event: {
                kind: 'task_status_changed',
                status: 'paused_standby',
                reason: '已响应监督升级告警并暂停任务等待人工介入',
              },
            });
          } else if (command.steer_prompt && command.steer_prompt.trim()) {
            eventsToEmit.push({
              hostId,
              eventSeq: ++doctorEventSeq,
              projectId: targetTask.projectId,
              taskId: targetTask.taskId,
              sessionId: `sess-${targetTask.taskId}-implementer`,
              tsMs: now + 1,
              causalityCmdId: clientCmdId,
              event: {
                kind: 'turn_steered',
                turn_seq: Math.max(1, targetTask.lastTurnSeq),
                mode: 'native_live',
                text: command.steer_prompt.trim(),
                waiting_tool_call_id: null,
              },
            });
          }
          emitEventBatch(hostId, eventsToEmit);
        }
        return { clientCmdId, queuedOffline: false };
      }

      if (command.type === 'generate_design_asset') {
        const hostAlias = snap?.hostAlias ?? DEFAULT_HOST_ALIAS;
        if (snap?.routeTier === 'offline' || snap?.phase === 'offline') {
          throw makeError(
            'PAIRING_HOST_UNREACHABLE',
            '宿主机离线，恢复在线后可生成或上传设计稿',
            'reconnect_now',
            '立即重连',
            hostAlias,
          );
        }
        const existingTasks = tasksByHost.get(hostId) ?? [];
        const targetTask = existingTasks.find((t) => t.taskId === command.task_id);
        if (!targetTask || targetTask.status === 'completed' || targetTask.status === 'cancelled') {
          throw makeError(
            'INVALID_PROJECT_CONFIG',
            '当前任务已处于终态，不可生成新的设计稿',
            'dismiss',
            '我知道了',
            hostAlias,
          );
        }
        const cleanPrompt = sanitizePreviewText(command.prompt.trim());
        if (cleanPrompt.length < 4) {
          throw makeError(
            'INVALID_PROJECT_CONFIG',
            '请描述需要生成的界面布局与交互要素',
            'dismiss',
            '我知道了',
            hostAlias,
          );
        }
        await delay(designGenerateLatencyMs);
        if (failNextDesignGenerate) {
          const code = failNextDesignGenerate;
          failNextDesignGenerate = null;
          const isCodexErr =
            code === 'HARNESS_NOT_INSTALLED' ||
            code === 'HARNESS_AUTH_EXPIRED' ||
            code === 'RATE_LIMIT_EXHAUSTED';
          throw {
            ...makeError(
              code,
              isCodexErr
                ? '宿主机 Codex 订阅未登录或生图配额已耗尽，可直接上传本地参考设计稿继续下游实施'
                : '生成视觉设计稿失败，请重试或上传本地参考设计稿',
              isCodexErr ? 'upload_reference_mockup' : 'retry_operation',
              isCodexErr ? '上传参考设计稿' : '重试生成',
              hostAlias,
            ),
            harness: 'codex' as const,
          };
        }
        const seqNum = designSeqCounter++;
        const hash = `d27a${seqNum.toString(16).padStart(4, '0')}e8f3b19c4057a62d8e91c40b73e5a219f8c6d403b2a7e194c508d3a1`;
        const relPath = `.agents/task/assets/${hash}.png`;
        const now = Date.now();
        fixtureAssetUrls.set(
          `${hostId}:${hash}`,
          buildStudioDesignSvgUrl(
            `Codex 零 Key 视觉稿 #${seqNum}`,
            cleanPrompt,
            '#5E6AD2',
            1440,
            900,
          ),
        );
        const asset: TaskAssetSummary = {
          taskId: targetTask.taskId,
          blake3Hex: hash,
          kind: 'design_mockup',
          mime: 'image/png',
          relPath,
          byteLen: 148_240,
          width: 1440,
          height: 900,
          role: 'designer',
          state: 'pending',
          prompt: cleanPrompt,
          createdAtMs: now,
        };
        upsertFixtureTaskAsset(hostId, targetTask.taskId, asset);
        const clientCmdId = nextCmdId();
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: targetTask.projectId,
            taskId: targetTask.taskId,
            sessionId: `sess-${targetTask.taskId}-designer`,
            tsMs: now,
            causalityCmdId: clientCmdId,
            event: {
              kind: 'asset_produced',
              blake3_hex: hash,
              role: 'designer',
              mime: 'image/png',
              rel_path: relPath,
              byte_len: asset.byteLen,
              width: asset.width,
              height: asset.height,
              state: 'pending',
              prompt: cleanPrompt,
            },
          },
        ]);
        return { clientCmdId, queuedOffline: false };
      }

      if (command.type === 'register_design_mockup') {
        const hostAlias = snap?.hostAlias ?? DEFAULT_HOST_ALIAS;
        if (snap?.routeTier === 'offline' || snap?.phase === 'offline') {
          throw makeError(
            'PAIRING_HOST_UNREACHABLE',
            '宿主机离线，恢复在线后可生成或上传设计稿',
            'reconnect_now',
            '立即重连',
            hostAlias,
          );
        }
        const existingTasks = tasksByHost.get(hostId) ?? [];
        const targetTask = existingTasks.find((t) => t.taskId === command.task_id);
        if (!targetTask || targetTask.status === 'completed' || targetTask.status === 'cancelled') {
          throw makeError(
            'INVALID_PROJECT_CONFIG',
            '当前任务已处于终态，不可登记设计稿',
            'dismiss',
            '我知道了',
            hostAlias,
          );
        }
        await delay(designAdoptLatencyMs);
        const meta = fixtureUploadedMeta.get(`${hostId}:${command.blake3_hex}`);
        const mime = meta?.mime ?? 'image/png';
        const ext = mime === 'image/jpeg' ? 'jpg' : mime === 'image/webp' ? 'webp' : 'png';
        // Align with Rust `design_pipeline::promote_uploaded_design_mockup` (`rel_path` + `local_reference`)
        const relPath = `.agents/task/assets/${command.blake3_hex}.${ext}`;
        const cleanTitle = command.title ? sanitizePreviewText(command.title.trim()) : '本地参考设计稿';
        const now = Date.now();
        if (!fixtureAssetUrls.has(`${hostId}:${command.blake3_hex}`)) {
          fixtureAssetUrls.set(
            `${hostId}:${command.blake3_hex}`,
            buildStudioDesignSvgUrl(cleanTitle, '本地上传参考设计稿 · 零 Key 备选链路', '#10B981', 1280, 800),
          );
        }
        const localRefRole = { custom: 'local_reference' };
        const asset: TaskAssetSummary = {
          taskId: targetTask.taskId,
          blake3Hex: command.blake3_hex,
          kind: 'design_mockup',
          mime,
          relPath,
          byteLen: meta?.byteLen ?? 96_420,
          width: 1280,
          height: 800,
          role: localRefRole,
          state: 'pending',
          prompt: cleanTitle,
          createdAtMs: now,
        };
        upsertFixtureTaskAsset(hostId, targetTask.taskId, asset);
        const clientCmdId = nextCmdId();
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: targetTask.projectId,
            taskId: targetTask.taskId,
            sessionId: `sess-${targetTask.taskId}-orchestrator`,
            tsMs: now,
            causalityCmdId: clientCmdId,
            event: {
              kind: 'asset_produced',
              blake3_hex: asset.blake3Hex,
              role: localRefRole,
              mime: asset.mime,
              rel_path: asset.relPath,
              byte_len: asset.byteLen,
              width: asset.width,
              height: asset.height,
              state: 'pending',
              prompt: cleanTitle,
            },
          },
        ]);
        return { clientCmdId, queuedOffline: false };
      }

      if (command.type === 'adopt_asset') {
        const hostAlias = snap?.hostAlias ?? DEFAULT_HOST_ALIAS;
        const isOfflineNow = snap?.routeTier === 'offline' || snap?.phase === 'offline';
        if (isOfflineNow || options?.preferOfflineMailbox) {
          const existingQ = queueByHost.get(hostId) ?? [];
          const currentUsed = existingQ.reduce((sum, item) => sum + item.byteLen, 0);
          if (currentUsed + 512 > MAILBOX_QUOTA_BYTES) {
            throw makeError(
              'MAILBOX_QUOTA_EXCEEDED',
              '离线密文信箱容量已达 8 MiB 上限，请先清理部分离线指令后再试',
              'manage_offline_queue',
              '管理离线队列',
              hostAlias,
            );
          }
          const clientCmdId = nextCmdId();
          const now = Date.now();
          const shortHash = command.blake3_hex.slice(0, 10);
          const summaryLabel = command.adopt
            ? `采用设计稿（${shortHash}）`
            : `淘汰设计稿（${shortHash}）`;
          const item: OfflineQueueItem = {
            clientCmdId,
            hostId,
            summaryLabel,
            byteLen: 512,
            createdAtMs: now,
            expiresAtMs: now + MAILBOX_TTL_MS,
            taskId: command.task_id,
          };
          const nextQueue = [...existingQ, item];
          queueByHost.set(hostId, nextQueue);
          if (snap) {
            putSnapshot({
              ...snap,
              phase: 'offline',
              routeTier: 'offline',
              rttUs: null,
              offlineQueuedCount: nextQueue.length,
              offlineUsedBytes: currentUsed + 512,
            });
          }
          emitConnectionEvent({
            type: 'queue_updated',
            hostId,
            items: nextQueue.map((i) => ({ ...i })),
          });
          return { clientCmdId, queuedOffline: true };
        }

        await delay(designAdoptLatencyMs);
        if (failNextDesignAdopt) {
          const code = failNextDesignAdopt;
          failNextDesignAdopt = null;
          throw makeError(
            code,
            command.adopt
              ? '标记设计稿为已采用失败，已恢复原审阅状态'
              : '标记设计稿为已淘汰失败，已恢复原审阅状态',
            'retry_operation',
            '重试操作',
            hostAlias,
          );
        }
        const existingTasks = tasksByHost.get(hostId) ?? [];
        const targetTask = existingTasks.find((t) => t.taskId === command.task_id);
        if (!targetTask || targetTask.status === 'completed' || targetTask.status === 'cancelled') {
          throw makeError(
            'INVALID_PROJECT_CONFIG',
            '当前任务已处于终态，不可变更设计稿状态',
            'dismiss',
            '我知道了',
            hostAlias,
          );
        }
        const scope = `${hostId}:${targetTask.taskId}`;
        const prevList = taskAssetsByScope.get(scope) ?? [];
        const match = prevList.find((a) => a.blake3Hex === command.blake3_hex);
        const nextState = command.adopt ? ('adopted' as const) : ('rejected' as const);
        const now = Date.now();
        const updatedAsset: TaskAssetSummary = match
          ? { ...match, state: nextState }
          : {
              taskId: targetTask.taskId,
              blake3Hex: command.blake3_hex,
              kind: 'design_mockup',
              mime: 'image/png',
              relPath: `.agents/task/assets/${command.blake3_hex}.png`,
              byteLen: 148_240,
              width: 1440,
              height: 900,
              role: 'designer',
              state: nextState,
              prompt: null,
              createdAtMs: now,
            };
        upsertFixtureTaskAsset(hostId, targetTask.taskId, updatedAsset);
        const clientCmdId = nextCmdId();
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: targetTask.projectId,
            taskId: targetTask.taskId,
            sessionId: `sess-${targetTask.taskId}-designer`,
            tsMs: now,
            causalityCmdId: clientCmdId,
            event: {
              kind: 'asset_produced',
              blake3_hex: updatedAsset.blake3Hex,
              role: updatedAsset.role,
              mime: updatedAsset.mime,
              rel_path: updatedAsset.relPath,
              byte_len: updatedAsset.byteLen,
              width: updatedAsset.width,
              height: updatedAsset.height,
              state: nextState,
              prompt: updatedAsset.prompt,
            },
          },
        ]);
        return { clientCmdId, queuedOffline: false };
      }

      if (
        command.type === 'upsert_cron_job' ||
        command.type === 'set_cron_job_enabled' ||
        command.type === 'delete_cron_job' ||
        command.type === 'trigger_cron_now'
      ) {
        const hostAlias = snap?.hostAlias ?? DEFAULT_HOST_ALIAS;
        const isOfflineNow = snap?.routeTier === 'offline' || snap?.phase === 'offline';
        if (isOfflineNow || options?.preferOfflineMailbox) {
          const existingQ = queueByHost.get(hostId) ?? [];
          const currentUsed = existingQ.reduce((sum, item) => sum + item.byteLen, 0);
          if (currentUsed + 640 > MAILBOX_QUOTA_BYTES) {
            throw makeError(
              'MAILBOX_QUOTA_EXCEEDED',
              '离线密文信箱容量已达 8 MiB 上限，请先清理部分离线指令后再试',
              'manage_offline_queue',
              '管理离线队列',
              hostAlias,
            );
          }
          const clientCmdId = nextCmdId();
          const now = Date.now();
          let summaryLabel = '定时任务变更';
          if (command.type === 'upsert_cron_job') {
            try {
              const parsed = JSON.parse(command.job_json) as { payload?: { title?: string } };
              const title = parsed.payload?.title?.trim();
              summaryLabel = title ? `保存本地定时任务：${title}` : '保存本地定时任务';
            } catch {
              summaryLabel = '保存本地定时任务';
            }
          } else if (command.type === 'set_cron_job_enabled') {
            summaryLabel = `${command.enabled ? '启用' : '停用'}本地定时任务（${command.cron_id}）`;
          } else if (command.type === 'trigger_cron_now') {
            summaryLabel = `立即试跑本地定时任务（${command.cron_id}）`;
          } else {
            summaryLabel = `删除本地定时任务（${command.cron_id}）`;
          }
          const item: OfflineQueueItem = {
            clientCmdId,
            hostId,
            summaryLabel,
            byteLen: 640,
            createdAtMs: now,
            expiresAtMs: now + MAILBOX_TTL_MS,
            taskId: null,
          };
          const nextQueue = [...existingQ, item];
          queueByHost.set(hostId, nextQueue);
          if (snap) {
            putSnapshot({
              ...snap,
              phase: isOfflineNow ? 'offline' : snap.phase,
              routeTier: isOfflineNow ? 'offline' : snap.routeTier,
              rttUs: isOfflineNow ? null : snap.rttUs,
              offlineQueuedCount: nextQueue.length,
              offlineUsedBytes: currentUsed + 640,
            });
          }
          emitConnectionEvent({
            type: 'queue_updated',
            hostId,
            items: nextQueue.map((i) => ({ ...i })),
          });
          return { clientCmdId, queuedOffline: true };
        }

        await delay(cronSaveLatencyMs);
        if (failNextCronCommand) {
          const code = failNextCronCommand;
          failNextCronCommand = null;
          throw makeError(
            code,
            code === 'CRON_JOB_NOT_FOUND'
              ? '目标定时任务已不存在或已被其他设备删除'
              : code === 'INVALID_CRON_SCHEDULE'
                ? '定时规则无效，请检查 5 段 Cron 表达式或目标执行时间'
                : '定时任务操作失败，请重试',
            code === 'CRON_JOB_NOT_FOUND' ? 'refresh_cron_jobs' : 'retry_operation',
            code === 'CRON_JOB_NOT_FOUND' ? '刷新定时列表' : '重试操作',
            hostAlias,
          );
        }

        const existingJobs = cronJobsByHost.get(hostId) ?? [];
        const now = Date.now();
        const clientCmdId = nextCmdId();

        if (command.type === 'upsert_cron_job') {
          let parsed: CronJobSummary;
          try {
            parsed = JSON.parse(command.job_json) as CronJobSummary;
          } catch {
            throw makeError(
              'INVALID_CRON_SCHEDULE',
              '定时任务配置格式无效，请检查表单字段后重试',
              'focus_invalid_field',
              '定位错误字段',
              hostAlias,
            );
          }
          const projects = projectsByHost.get(hostId) ?? [];
          if (!projects.some((p) => p.projectId === parsed.projectId)) {
            throw makeError(
              'INVALID_CRON_SCHEDULE',
              '所属项目不存在，请刷新项目列表后重试',
              'focus_invalid_field',
              '定位错误字段',
              hostAlias,
            );
          }
          const cleanTitle = parsed.payload.title.trim();
          const cleanPrompt = parsed.payload.prompt.trim();
          if (!cleanTitle || !cleanPrompt) {
            throw makeError(
              'INVALID_CRON_SCHEDULE',
              '请填写完整的定时任务标题与执行指令 Prompt',
              'focus_invalid_field',
              '定位错误字段',
              hostAlias,
            );
          }
          if (parsed.maxRuns !== null && parsed.maxRuns <= 0) {
            throw makeError(
              'INVALID_CRON_SCHEDULE',
              '最大执行次数 max_runs 必须大于等于 1，或留空表示不限次数',
              'focus_invalid_field',
              '定位错误字段',
              hostAlias,
            );
          }
          const existing = existingJobs.find((j) => j.cronId === parsed.cronId);
          const cleanExpr = parsed.scheduleExpr?.trim() || null;
          let nextFireAtMs: number | null = null;
          if (cleanExpr) {
            const preview = evaluateLocalFiveFieldCronPreview(cleanExpr, now);
            if (!preview.valid || preview.nextFireTimesMs.length === 0) {
              throw makeError(
                'INVALID_CRON_SCHEDULE',
                preview.errorReason ?? 'Cron 表达式格式无效，请使用标准 5 段格式（分 时 日 月 周）',
                'focus_invalid_field',
                '定位错误字段',
                hostAlias,
              );
            }
            nextFireAtMs = parsed.enabled ? (preview.nextFireTimesMs[0] ?? null) : null;
          } else if (parsed.runAtMs !== null) {
            if ((!existing || parsed.enabled) && parsed.runAtMs <= now) {
              throw makeError(
                'INVALID_CRON_SCHEDULE',
                '一次性定时执行时间必须晚于当前时间',
                'focus_invalid_field',
                '定位错误字段',
                hostAlias,
              );
            }
            nextFireAtMs = parsed.enabled ? parsed.runAtMs : null;
          } else {
            throw makeError(
              'INVALID_CRON_SCHEDULE',
              '请二选一配置标准 5 段 Cron 表达式或一次性执行时间 run_at',
              'focus_invalid_field',
              '定位错误字段',
              hostAlias,
            );
          }

          const resolvedCronId = parsed.cronId.trim() || `cron-local-${cronSeqCounter++}`;
          const preservedCount = existing?.runCount ?? 0;
          const hitMax = parsed.maxRuns !== null && preservedCount >= parsed.maxRuns;
          const savedJob: CronJobSummary = {
            cronId: resolvedCronId,
            projectId: parsed.projectId,
            scheduleExpr: cleanExpr,
            runAtMs: cleanExpr ? null : parsed.runAtMs,
            missedPolicy: parsed.missedPolicy,
            maxRuns: parsed.maxRuns,
            runCount: preservedCount,
            enabled: hitMax ? false : parsed.enabled,
            payload: {
              ...parsed.payload,
              title: cleanTitle,
              prompt: cleanPrompt,
              recentRuns: existing ? [...existing.payload.recentRuns] : [],
            },
            lastFiredAtMs: existing?.lastFiredAtMs ?? null,
            nextFireAtMs: hitMax ? null : nextFireAtMs,
          };
          const nextJobs = sortCronJobsForDisplay([
            ...existingJobs.filter((j) => j.cronId !== savedJob.cronId),
            savedJob,
          ]);
          cronJobsByHost.set(hostId, nextJobs);
          emitEventBatch(hostId, [
            {
              hostId,
              eventSeq: ++doctorEventSeq,
              projectId: savedJob.projectId,
              taskId: null,
              sessionId: null,
              tsMs: now,
              causalityCmdId: clientCmdId,
              event: {
                kind: 'cron_jobs_updated',
                jobs: nextJobs,
              },
            },
          ]);
          return { clientCmdId, queuedOffline: false };
        }

        if (command.type === 'set_cron_job_enabled') {
          const target = existingJobs.find((j) => j.cronId === command.cron_id);
          if (!target) {
            throw makeError(
              'CRON_JOB_NOT_FOUND',
              '目标定时任务已不存在或已被其他设备删除',
              'refresh_cron_jobs',
              '刷新定时列表',
              hostAlias,
            );
          }
          if (command.enabled && target.maxRuns !== null && target.runCount >= target.maxRuns) {
            throw makeError(
              'INVALID_CRON_SCHEDULE',
              '该定时任务已达到最大执行次数上限，请编辑调高或清空最大次数后再启用',
              'focus_invalid_field',
              '定位错误字段',
              hostAlias,
            );
          }
          const nextFire = command.enabled
            ? target.scheduleExpr
              ? findNextLocalCronFireMs(target.scheduleExpr, now)
              : target.runAtMs
            : null;
          const updated: CronJobSummary = {
            ...target,
            enabled: command.enabled,
            nextFireAtMs: nextFire,
          };
          const nextJobs = sortCronJobsForDisplay(
            existingJobs.map((j) => (j.cronId === target.cronId ? updated : j)),
          );
          cronJobsByHost.set(hostId, nextJobs);
          emitEventBatch(hostId, [
            {
              hostId,
              eventSeq: ++doctorEventSeq,
              projectId: target.projectId,
              taskId: null,
              sessionId: null,
              tsMs: now,
              causalityCmdId: clientCmdId,
              event: {
                kind: 'cron_jobs_updated',
                jobs: nextJobs,
              },
            },
          ]);
          return { clientCmdId, queuedOffline: false };
        }

        if (command.type === 'delete_cron_job') {
          const target = existingJobs.find((j) => j.cronId === command.cron_id);
          if (!target) {
            throw makeError(
              'CRON_JOB_NOT_FOUND',
              '目标定时任务已不存在或已被其他设备删除',
              'refresh_cron_jobs',
              '刷新定时列表',
              hostAlias,
            );
          }
          const nextJobs = existingJobs.filter((j) => j.cronId !== target.cronId);
          cronJobsByHost.set(hostId, nextJobs);
          emitEventBatch(hostId, [
            {
              hostId,
              eventSeq: ++doctorEventSeq,
              projectId: target.projectId,
              taskId: null,
              sessionId: null,
              tsMs: now,
              causalityCmdId: clientCmdId,
              event: {
                kind: 'cron_jobs_updated',
                jobs: nextJobs,
              },
            },
          ]);
          return { clientCmdId, queuedOffline: false };
        }

        // command.type === 'trigger_cron_now'
        const target = existingJobs.find((j) => j.cronId === command.cron_id);
        if (!target) {
          throw makeError(
            'CRON_JOB_NOT_FOUND',
            '目标定时任务已不存在或已被其他设备删除',
            'refresh_cron_jobs',
            '刷新定时列表',
            hostAlias,
          );
        }
        const hostTasks = tasksByHost.get(hostId) ?? [];
        const settings = settingsByHost.get(hostId) ?? makeDefaultEffectiveSettings(hostId);
        const resolvedPerm = target.payload.permissionLevel ?? settings.permissionLevel;
        if (
          target.payload.workMode === 'main_dir' &&
          resolvedPerm !== 'read_only' &&
          findActiveMainDirWriteTask(hostTasks, target.projectId)
        ) {
          throw makeError(
            'WORKSPACE_MAIN_DIR_BUSY',
            '当前主目录已有活跃写任务，为防文件踩踏已阻断定时任务启动',
            'switch_to_worktree',
            '改为隔离 Worktree 启动',
            hostAlias,
          );
        }
        const targetProject = (projectsByHost.get(hostId) ?? []).find(
          (p) => p.projectId === target.projectId,
        );
        const newTaskId = `task-cron-${cronSeqCounter++}`;
        const triple = target.payload.triple ?? settings.defaultTriple;
        const baseBranch = targetProject?.defaultBranch ?? 'main';
        const branchName =
          target.payload.workMode === 'worktree'
            ? deriveBranchPreview(target.payload.title)
            : baseBranch;
        const createdTask: TaskDetail = {
          hostId,
          taskId: newTaskId,
          projectId: target.projectId,
          title: target.payload.title,
          workMode: target.payload.workMode,
          status: 'running',
          lastTurnSeq: 1,
          permissionLevel: resolvedPerm,
          defaultTriple: triple,
          channelId: 'default',
          disposalPolicy: settings.disposalPolicy,
          branchName,
          baseBranch,
          worktreePath:
            target.payload.workMode === 'worktree'
              ? `/Users/dev/.cc-agent-rs/worktrees/${target.projectId}/${newTaskId}`
              : null,
          pendingApprovalCount: 0,
          sessionTrustRules: [],
          createdAtMs: now,
          updatedAtMs: now,
        };
        tasksByHost.set(hostId, [createdTask, ...hostTasks]);
        const run: CronRunRecord = {
          runId: `cron-run-${cronSeqCounter++}`,
          cronId: target.cronId,
          taskId: createdTask.taskId,
          triggerKind: 'manual_trial',
          coalescedMissedCount: 0,
          firedAtMs: now,
        };
        const nextCount = target.runCount + 1;
        const hitMax = target.maxRuns !== null && nextCount >= target.maxRuns;
        const updatedJob: CronJobSummary = {
          ...target,
          runCount: nextCount,
          enabled: hitMax ? false : target.enabled,
          lastFiredAtMs: now,
          nextFireAtMs: hitMax
            ? null
            : target.enabled
              ? target.nextFireAtMs && target.nextFireAtMs > now
                ? target.nextFireAtMs
                : target.scheduleExpr
                  ? findNextLocalCronFireMs(target.scheduleExpr, now)
                  : target.runAtMs
              : null,
          payload: {
            ...target.payload,
            recentRuns: [run, ...target.payload.recentRuns].slice(0, CRON_MAX_RECENT_RUNS),
          },
        };
        const nextJobs = sortCronJobsForDisplay(
          existingJobs.map((j) => (j.cronId === target.cronId ? updatedJob : j)),
        );
        cronJobsByHost.set(hostId, nextJobs);
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: target.projectId,
            taskId: createdTask.taskId,
            sessionId: null,
            tsMs: now,
            causalityCmdId: clientCmdId,
            event: {
              kind: 'task_created',
              task: createdTask,
            },
          },
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: target.projectId,
            taskId: createdTask.taskId,
            sessionId: `sess-${createdTask.taskId}`,
            tsMs: now + 1,
            causalityCmdId: clientCmdId,
            event: {
              kind: 'turn_started',
              turn_seq: 1,
              role: 'implementer',
              triple,
              prompt: target.payload.prompt,
              mentions: [],
              asset_hashes: [],
              missing_mentions: [],
            },
          },
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: target.projectId,
            taskId: createdTask.taskId,
            sessionId: `sess-${createdTask.taskId}`,
            tsMs: now + 2,
            causalityCmdId: clientCmdId,
            event: {
              kind: 'message_completed',
              full_text: `本地 Cron 立即试跑已派生独立 Worktree 任务并开始执行：${target.payload.prompt}`,
              tps: 88,
            },
          },
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: target.projectId,
            taskId: createdTask.taskId,
            sessionId: null,
            tsMs: now + 3,
            causalityCmdId: clientCmdId,
            event: {
              kind: 'cron_job_fired',
              cron_id: target.cronId,
              run,
            },
          },
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: target.projectId,
            taskId: null,
            sessionId: null,
            tsMs: now + 4,
            causalityCmdId: clientCmdId,
            event: {
              kind: 'cron_jobs_updated',
              jobs: nextJobs,
            },
          },
        ]);
        return { clientCmdId, queuedOffline: false };
      }

      if (command.type === 'set_task_mute') {
        const hostAlias = snap?.hostAlias ?? DEFAULT_HOST_ALIAS;
        const isOfflineNow = snap?.routeTier === 'offline' || snap?.phase === 'offline';
        if (isOfflineNow || options?.preferOfflineMailbox) {
          const existingQ = queueByHost.get(hostId) ?? [];
          const currentUsed = existingQ.reduce((sum, item) => sum + item.byteLen, 0);
          if (currentUsed + 512 > MAILBOX_QUOTA_BYTES) {
            throw makeError(
              'MAILBOX_QUOTA_EXCEEDED',
              '离线密文信箱容量已达 8 MiB 上限，请先清理部分离线指令后再试',
              'manage_offline_queue',
              '管理离线队列',
              hostAlias,
            );
          }
          const clientCmdId = nextCmdId();
          const now = Date.now();
          const summaryLabel =
            command.muted_until_ms === null
              ? '恢复任务通知'
              : command.muted_until_ms === -1
                ? '设置任务永久静音'
                : '设置任务定时静音';
          const item: OfflineQueueItem = {
            clientCmdId,
            hostId,
            summaryLabel,
            byteLen: 512,
            createdAtMs: now,
            expiresAtMs: now + MAILBOX_TTL_MS,
            taskId: command.task_id,
          };
          const nextQueue = [...existingQ, item];
          queueByHost.set(hostId, nextQueue);
          if (snap) {
            putSnapshot({
              ...snap,
              phase: isOfflineNow ? 'offline' : snap.phase,
              routeTier: isOfflineNow ? 'offline' : snap.routeTier,
              rttUs: isOfflineNow ? null : snap.rttUs,
              offlineQueuedCount: nextQueue.length,
              offlineUsedBytes: currentUsed + 512,
            });
          }
          emitConnectionEvent({
            type: 'queue_updated',
            hostId,
            items: nextQueue.map((i) => ({ ...i })),
          });
          return { clientCmdId, queuedOffline: true };
        }

        await delay(inboxDecisionLatencyMs);
        if (failNextInboxCommand) {
          const code = failNextInboxCommand;
          failNextInboxCommand = null;
          throw makeError(
            code,
            '更新任务静音状态失败，请重试',
            'retry_operation',
            '重试操作',
            hostAlias,
          );
        }

        const existingTasks = tasksByHost.get(hostId) ?? [];
        const target = existingTasks.find((t) => t.taskId === command.task_id);
        if (!target) {
          throw makeError(
            'INVALID_PROJECT_CONFIG',
            '目标任务不存在或已被移除，请刷新任务列表',
            'retry_operation',
            '刷新状态',
            hostAlias,
          );
        }
        if (target.status === 'completed' || target.status === 'cancelled') {
          throw makeError(
            'TASK_ALREADY_IDLE',
            '已完结任务无需设置通知静音',
            'retry_operation',
            '我知道了',
            hostAlias,
          );
        }
        const normalizedMute =
          command.muted_until_ms === -1
            ? -1
            : command.muted_until_ms !== null && command.muted_until_ms > 0
              ? command.muted_until_ms
              : null;
        const now = Date.now();
        const clientCmdId = nextCmdId();
        tasksByHost.set(
          hostId,
          existingTasks.map((t) =>
            t.taskId === target.taskId
              ? { ...t, mutedUntilMs: normalizedMute ?? undefined, updatedAtMs: now }
              : t,
          ),
        );
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: target.projectId,
            taskId: target.taskId,
            sessionId: null,
            tsMs: now,
            causalityCmdId: clientCmdId,
            event: {
              kind: 'task_mute_updated',
              muted_until_ms: normalizedMute,
            },
          },
        ]);
        return { clientCmdId, queuedOffline: false };
      }

      if (command.type === 'archive_task') {
        const hostAlias = snap?.hostAlias ?? DEFAULT_HOST_ALIAS;
        const isOfflineNow = snap?.routeTier === 'offline' || snap?.phase === 'offline';
        if (isOfflineNow || options?.preferOfflineMailbox) {
          const existingQ = queueByHost.get(hostId) ?? [];
          const currentUsed = existingQ.reduce((sum, item) => sum + item.byteLen, 0);
          if (currentUsed + 512 > MAILBOX_QUOTA_BYTES) {
            throw makeError(
              'MAILBOX_QUOTA_EXCEEDED',
              '离线密文信箱容量已达 8 MiB 上限，请先清理部分离线指令后再试',
              'manage_offline_queue',
              '管理离线队列',
              hostAlias,
            );
          }
          const clientCmdId = nextCmdId();
          const now = Date.now();
          const summaryLabel = command.archive ? '归档已完结任务' : '取消归档历史任务';
          const item: OfflineQueueItem = {
            clientCmdId,
            hostId,
            summaryLabel,
            byteLen: 512,
            createdAtMs: now,
            expiresAtMs: now + MAILBOX_TTL_MS,
            taskId: command.task_id,
          };
          const nextQueue = [...existingQ, item];
          queueByHost.set(hostId, nextQueue);
          if (snap) {
            putSnapshot({
              ...snap,
              phase: isOfflineNow ? 'offline' : snap.phase,
              routeTier: isOfflineNow ? 'offline' : snap.routeTier,
              rttUs: isOfflineNow ? null : snap.rttUs,
              offlineQueuedCount: nextQueue.length,
              offlineUsedBytes: currentUsed + 512,
            });
          }
          emitConnectionEvent({
            type: 'queue_updated',
            hostId,
            items: nextQueue.map((i) => ({ ...i })),
          });
          return { clientCmdId, queuedOffline: true };
        }

        await delay(archiveTaskLatencyMs);
        if (failNextArchiveCommand) {
          const code = failNextArchiveCommand;
          failNextArchiveCommand = null;
          throw makeError(
            code,
            code === 'TASK_NOT_TERMINAL_FOR_ARCHIVE'
              ? '任务尚未完结，请先完成或取消后再归档与清理'
              : '更新任务归档状态失败，请重试',
            'retry_operation',
            code === 'TASK_NOT_TERMINAL_FOR_ARCHIVE' ? '跳转任务会话' : '重试操作',
            hostAlias,
          );
        }

        const existingTasks = tasksByHost.get(hostId) ?? [];
        const target = existingTasks.find((t) => t.taskId === command.task_id);
        if (!target) {
          throw makeError(
            'INVALID_PROJECT_CONFIG',
            '目标任务不存在或已被移除，请刷新任务列表',
            'retry_operation',
            '刷新状态',
            hostAlias,
          );
        }
        const isConcluded =
          target.status === 'completed' ||
          target.status === 'failed' ||
          target.status === 'cancelled';
        if ((command.archive || !target.archivedAtMs) && !isConcluded) {
          throw makeError(
            'TASK_NOT_TERMINAL_FOR_ARCHIVE',
            '任务尚未完结，请先完成或取消后再归档与清理',
            'retry_operation',
            '跳转任务会话',
            hostAlias,
          );
        }
        const now = Date.now();
        const nextArchivedAtMs = command.archive ? (target.archivedAtMs ?? now) : null;
        const clientCmdId = nextCmdId();
        tasksByHost.set(
          hostId,
          existingTasks.map((t) =>
            t.taskId === target.taskId
              ? { ...t, archivedAtMs: nextArchivedAtMs ?? undefined, updatedAtMs: now }
              : t,
          ),
        );
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: target.projectId,
            taskId: target.taskId,
            sessionId: null,
            tsMs: now,
            causalityCmdId: clientCmdId,
            event: {
              kind: 'task_archived',
              archived: command.archive,
              archived_at_ms: nextArchivedAtMs,
            },
          },
        ]);
        return { clientCmdId, queuedOffline: false };
      }

      if (command.type === 'execute_worktree_gc') {
        const hostAlias = snap?.hostAlias ?? DEFAULT_HOST_ALIAS;
        const isOfflineNow = snap?.routeTier === 'offline' || snap?.phase === 'offline';
        if (isOfflineNow) {
          throw makeError(
            'RELAY_UNREACHABLE',
            '宿主机离线，恢复在线后可执行 Worktree 实时脏检与清理',
            'reconnect_now',
            '立即重连',
            hostAlias,
          );
        }
        await delay(worktreeGcExecuteLatencyMs);
        if (failNextWorktreeGcCommand) {
          const code = failNextWorktreeGcCommand;
          failNextWorktreeGcCommand = null;
          throw makeError(
            code,
            code === 'WORKTREE_DIRTY_PROTECTED'
              ? '该 Worktree 含未合并或未推送改动，已默认保护防止代码丢失'
              : '执行 Worktree 空间回收失败，请检查文件锁占用后重新扫描',
            'retry_operation',
            '重新扫描',
            hostAlias,
          );
        }

        const existingTasks = tasksByHost.get(hostId) ?? [];
        const uniqueIds = Array.from(new Set(command.task_ids.filter((id) => id.trim().length > 0)));
        if (uniqueIds.length === 0) {
          throw makeError(
            'INVALID_PROJECT_CONFIG',
            '请至少选择一个待回收的历史 Worktree 任务',
            'retry_operation',
            '重新扫描',
            hostAlias,
          );
        }
        for (const tid of uniqueIds) {
          const t = existingTasks.find((row) => row.taskId === tid);
          if (
            t &&
            t.status !== 'completed' &&
            t.status !== 'failed' &&
            t.status !== 'cancelled'
          ) {
            throw makeError(
              'TASK_NOT_TERMINAL_FOR_ARCHIVE',
              '任务尚未完结，请先完成或取消后再归档与清理',
              'retry_operation',
              '跳转任务会话',
              hostAlias,
            );
          }
        }

        const currentCandidates = worktreeGcCandidatesByHost.get(hostId) ?? [];
        const candById = new Map(currentCandidates.map((c) => [c.taskId, c]));
        const cleanedTaskIds: string[] = [];
        const skippedDirtyTaskIds: string[] = [];
        let freedBytes = 0;

        for (const tid of uniqueIds) {
          const cand = candById.get(tid);
          const toctouReason = toctouDirtyByScope.get(`${hostId}:${tid}`);
          const isDirtyLive = Boolean(cand?.dirtyProtected) || Boolean(toctouReason);
          if (isDirtyLive && !command.force_dirty) {
            if (cand && toctouReason) {
              candById.set(tid, {
                ...cand,
                dirtyProtected: true,
                dirtyReason: toctouReason,
              });
            }
            skippedDirtyTaskIds.push(tid);
            continue;
          }
          if (cand) {
            freedBytes += cand.approxBytes;
            candById.delete(tid);
          }
          toctouDirtyByScope.delete(`${hostId}:${tid}`);
          cleanedTaskIds.push(tid);
        }

        worktreeGcCandidatesByHost.set(hostId, Array.from(candById.values()));

        if (cleanedTaskIds.length === 0 && skippedDirtyTaskIds.length > 0) {
          throw makeError(
            'WORKTREE_DIRTY_PROTECTED',
            '该 Worktree 含未合并或未推送改动，已默认保护防止代码丢失',
            'retry_operation',
            '重新扫描',
            hostAlias,
          );
        }

        const now = Date.now();
        const clientCmdId = nextCmdId();
        const cleanedSet = new Set(cleanedTaskIds);
        tasksByHost.set(
          hostId,
          existingTasks.map((t) =>
            cleanedSet.has(t.taskId)
              ? { ...t, worktreePath: null, updatedAtMs: now }
              : t,
          ),
        );
        for (const cid of cleanedTaskIds) {
          taskAssetsByScope.delete(`${hostId}:${cid}`);
        }
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: null,
            taskId: null,
            sessionId: null,
            tsMs: now,
            causalityCmdId: clientCmdId,
            event: {
              kind: 'worktree_gc_executed',
              cleaned_task_ids: cleanedTaskIds,
              skipped_dirty_task_ids: skippedDirtyTaskIds,
              freed_bytes: freedBytes,
            },
          },
        ]);
        return { clientCmdId, queuedOffline: false };
      }

      if (
        command.type === 'resolve_approval' &&
        (fixtureOwnedApprovalIds.has(command.approval_id) ||
          (pendingApprovalsByHost.get(hostId) ?? []).some(
            (a) => a.approvalId === command.approval_id,
          ))
      ) {
        const hostAlias = snap?.hostAlias ?? DEFAULT_HOST_ALIAS;
        const existingPending = (pendingApprovalsByHost.get(hostId) ?? []).find(
          (a) => a.approvalId === command.approval_id,
        );
        if (fixtureOwnedApprovalIds.has(command.approval_id) || existingPending) {
          const isOfflineNow = snap?.routeTier === 'offline' || snap?.phase === 'offline';
          if (isOfflineNow || options?.preferOfflineMailbox) {
            const existingQ = queueByHost.get(hostId) ?? [];
            const currentUsed = existingQ.reduce((sum, item) => sum + item.byteLen, 0);
            if (currentUsed + 512 > MAILBOX_QUOTA_BYTES) {
              throw makeError(
                'MAILBOX_QUOTA_EXCEEDED',
                '离线密文信箱容量已达 8 MiB 上限，请先清理部分离线指令后再试',
                'manage_offline_queue',
                '管理离线队列',
                hostAlias,
              );
            }
            const clientCmdId = nextCmdId();
            const now = Date.now();
            const summaryLabel = `${hostAlias} · 审批${command.decision === 'reject' ? '拒绝' : '批准'}（${existingPending?.toolName ?? command.approval_id}）`;
            const item: OfflineQueueItem = {
              clientCmdId,
              hostId,
              summaryLabel,
              byteLen: 512,
              createdAtMs: now,
              expiresAtMs: now + MAILBOX_TTL_MS,
              taskId: existingPending?.taskId ?? null,
            };
            const nextQueue = [...existingQ, item];
            queueByHost.set(hostId, nextQueue);
            if (snap) {
              putSnapshot({
                ...snap,
                phase: isOfflineNow ? 'offline' : snap.phase,
                routeTier: isOfflineNow ? 'offline' : snap.routeTier,
                rttUs: isOfflineNow ? null : snap.rttUs,
                offlineQueuedCount: nextQueue.length,
                offlineUsedBytes: currentUsed + 512,
              });
            }
            emitConnectionEvent({
              type: 'queue_updated',
              hostId,
              items: nextQueue.map((i) => ({ ...i })),
            });
            return { clientCmdId, queuedOffline: true };
          }

          if (fixtureOwnedApprovalIds.has(command.approval_id)) {
            await delay(inboxDecisionLatencyMs);
            if (failNextInboxCommand) {
              const code = failNextInboxCommand;
              failNextInboxCommand = null;
              throw makeError(
                code,
                code === 'APPROVAL_ALREADY_RESOLVED'
                  ? '该审批已由其他设备处理，收件箱将自动刷新最新状态'
                  : '提交审批决策失败，请重试',
                code === 'APPROVAL_ALREADY_RESOLVED' ? 'sync_latest_events' : 'retry_operation',
                code === 'APPROVAL_ALREADY_RESOLVED' ? '同步最新状态' : '重试操作',
                hostAlias,
              );
            }
            const currentPending = (pendingApprovalsByHost.get(hostId) ?? []).find(
              (a) => a.approvalId === command.approval_id,
            );
            if (!currentPending) {
              throw makeError(
                'APPROVAL_ALREADY_RESOLVED',
                '该审批已由其他设备处理，收件箱将自动刷新最新状态',
                'sync_latest_events',
                '同步最新状态',
                hostAlias,
              );
            }
            const owningTask = (tasksByHost.get(hostId) ?? []).find(
              (t) => t.taskId === currentPending.taskId,
            );
            const now = Date.now();
            const clientCmdId = nextCmdId();
            emitEventBatch(hostId, [
              {
                hostId,
                eventSeq: ++doctorEventSeq,
                projectId: owningTask?.projectId ?? null,
                taskId: currentPending.taskId,
                sessionId: currentPending.sessionId || null,
                tsMs: now,
                causalityCmdId: clientCmdId,
                event: {
                  kind: 'approval_resolved',
                  approval_id: currentPending.approvalId,
                  decision: command.decision,
                  decided_by: '当前客户端',
                  updated_input_json: command.updated_input_json,
                },
              },
            ]);
            // If this approval belonged to an active System 2 sandbox run, resume or abort it seamlessly!
            for (const [key, optSnap] of optimizationByHostProject.entries()) {
              if (!key.startsWith(`${hostId}:`)) continue;
              const waitingRun = optSnap.recentRuns.find(
                (r) => r.pendingApprovalId === currentPending.approvalId,
              );
              if (!waitingRun) continue;
              const nextRun: OptimizationRunDto =
                command.decision === 'reject'
                  ? {
                      ...waitingRun,
                      disposition: 'discarded',
                      pendingApprovalId: null,
                      completedAtMs: now,
                      lastHeartbeatMs: now,
                      rootCauseExcerpt: '用户拒绝了沙箱工具权限审批，流水线已安全中止',
                    }
                  : {
                      ...waitingRun,
                      disposition: 'review_ready',
                      currentRole: null,
                      pendingApprovalId: null,
                      roleReceipts: makeSixRoleGreenReceipts(now),
                      gateEvaluation: makeAllGreenFourGates(),
                      completedAtMs: now,
                      lastHeartbeatMs: now,
                    };
              optimizationByHostProject.set(key, {
                ...optSnap,
                recentRuns: optSnap.recentRuns.map((r) =>
                  r.runId === nextRun.runId ? nextRun : r,
                ),
                runInFlight: false,
              });
              emitEventBatch(hostId, [
                {
                  hostId,
                  eventSeq: ++doctorEventSeq,
                  projectId: nextRun.projectId,
                  taskId: null,
                  sessionId: null,
                  tsMs: now + 1,
                  causalityCmdId: clientCmdId,
                  event: { kind: 'optimization_run_updated', run: nextRun },
                },
              ]);
            }
            return { clientCmdId, queuedOffline: false };
          }
        }
      }

      if (command.type === 'cancel_task') {
        const hostAlias = snap?.hostAlias ?? DEFAULT_HOST_ALIAS;
        await delay(taskCancelLatencyMs);
        const existingTasks = tasksByHost.get(hostId) ?? [];
        const target = existingTasks.find((t) => t.taskId === command.task_id);
        if (!target) {
          throw makeError(
            'INTERNAL_ERROR',
            '未找到目标任务，请刷新任务列表后重试',
            'retry_operation',
            '重试操作',
            hostAlias,
          );
        }
        if (!isCancellableTaskStatus(target.status)) {
          throw makeError(
            'INTERNAL_ERROR',
            '该任务已处于终态，无法重复取消',
            'retry_operation',
            '我知道了',
            hostAlias,
          );
        }
        const now = Date.now();
        const nextTasks = existingTasks.map((t) =>
          t.taskId === target.taskId ? { ...t, status: 'cancelled' as const, updatedAtMs: now } : t,
        );
        tasksByHost.set(hostId, nextTasks);
        streamEngine.terminateTaskPty(target.taskId);
        const clientCmdId = nextCmdId();
        emitEventBatch(hostId, [
          {
            hostId,
            eventSeq: ++doctorEventSeq,
            projectId: target.projectId,
            taskId: target.taskId,
            sessionId: null,
            tsMs: now,
            causalityCmdId: clientCmdId,
            event: {
              kind: 'task_status_changed',
              status: 'cancelled',
              reason: '用户手动取消任务',
            },
          },
        ]);
        return { clientCmdId, queuedOffline: false };
      }

      const streamHandled = await streamEngine.handleStreamCommand(hostId, command, options);
      if (streamHandled !== null) {
        return streamHandled;
      }

      return {
        clientCmdId: nextCmdId(),
        queuedOffline: snap?.routeTier === 'offline',
      };
    },

    subscribeEvents(
      hostId: string | '*',
      onBatch: (events: EventEnvelope[]) => void,
    ): () => void {
      let bucket = eventSubscribers.get(hostId);
      if (!bucket) {
        bucket = new Set();
        eventSubscribers.set(hostId, bucket);
      }
      bucket.add(onBatch);
      // Mirror real HostTransport::subscribe_events replay for events emitted prior to component mount
      if (hostId === '*') {
        for (const buffered of bufferedEventsByHost.values()) {
          if (buffered.length > 0) onBatch(buffered);
        }
      } else {
        const buffered = bufferedEventsByHost.get(hostId);
        if (buffered && buffered.length > 0) {
          onBatch(buffered);
        }
      }
      return () => {
        const set = eventSubscribers.get(hostId);
        if (!set) return;
        set.delete(onBatch);
        if (set.size === 0) {
          eventSubscribers.delete(hostId);
        }
      };
    },

    async searchWorkspaceFiles(
      _hostId: string,
      _taskId: string,
      query: string,
      limit = 30,
    ): Promise<WorkspaceFileMatch[]> {
      const WORKSPACE_ENTRIES: ReadonlyArray<{ relPath: string; isDir: boolean; depth: number }> = [
        { relPath: 'crates/cc-engine', isDir: true, depth: 2 },
        { relPath: 'crates/cc-engine/src/task_manager.rs', isDir: false, depth: 4 },
        { relPath: 'crates/cc-engine/src/stream_pump.rs', isDir: false, depth: 4 },
        { relPath: 'crates/cc-engine/src/file_index.rs', isDir: false, depth: 4 },
        { relPath: 'crates/cc-engine/src/asset_store.rs', isDir: false, depth: 4 },
        { relPath: 'crates/cc-engine/src/slash_catalog.rs', isDir: false, depth: 4 },
        { relPath: 'crates/cc-engine/src/lib.rs', isDir: false, depth: 4 },
        { relPath: 'crates/cc-adapters', isDir: true, depth: 2 },
        { relPath: 'crates/cc-adapters/src/claude.rs', isDir: false, depth: 4 },
        { relPath: 'crates/cc-adapters/src/safety_guard.rs', isDir: false, depth: 4 },
        { relPath: 'crates/cc-adapters/src/process_guard.rs', isDir: false, depth: 4 },
        { relPath: 'crates/cc-adapters/src/doctor.rs', isDir: false, depth: 4 },
        { relPath: 'crates/cc-adapters/src/harness.rs', isDir: false, depth: 4 },
        { relPath: 'crates/cc-protocol/src/envelope.rs', isDir: false, depth: 4 },
        { relPath: 'crates/cc-protocol/src/domain.rs', isDir: false, depth: 4 },
        { relPath: 'crates/cc-protocol/src/error.rs', isDir: false, depth: 4 },
        { relPath: 'crates/cc-db/src/host_store.rs', isDir: false, depth: 4 },
        { relPath: 'apps/client/src/features/composer', isDir: true, depth: 5 },
        { relPath: 'apps/client/src/features/stream/EngineeringStreamView.tsx', isDir: false, depth: 6 },
        { relPath: 'apps/client/src/features/stream/streamReducer.ts', isDir: false, depth: 6 },
        { relPath: 'apps/client/src/design-system/primitives/ComposerInput.tsx', isDir: false, depth: 6 },
        { relPath: 'docs/specs/S-12-context-mentions-and-attachments.md', isDir: false, depth: 3 },
      ];
      const q = query.trim().toLowerCase();
      const scored: WorkspaceFileMatch[] = [];
      for (const entry of WORKSPACE_ENTRIES) {
        const lower = entry.relPath.toLowerCase();
        const base = lower.split('/').pop() ?? lower;
        let score = 0;
        if (!q) {
          score = 160 - entry.depth * 6;
        } else if (base === q) {
          score = 1000;
        } else if (base.startsWith(q)) {
          score = 860 - entry.depth * 4;
        } else if (lower.includes(q)) {
          score = 700 - entry.depth * 4;
        } else {
          let qi = 0;
          for (let pi = 0; pi < lower.length && qi < q.length; pi += 1) {
            if (lower[pi] === q[qi]) qi += 1;
          }
          if (qi === q.length) {
            score = 320 - entry.depth * 4;
          }
        }
        if (score > 0) {
          scored.push({ relPath: entry.relPath, isDir: entry.isDir, score });
        }
      }
      scored.sort((a, b) => b.score - a.score || a.relPath.localeCompare(b.relPath));
      return scored.slice(0, Math.max(1, limit));
    },

    async listSlashCommands(hostId: string, taskId: string): Promise<SlashCommandItem[]> {
      const task = (tasksByHost.get(hostId) ?? []).find((t) => t.taskId === taskId);
      const harness =
        task?.defaultTriple.harness ??
        (taskId.includes('codex')
          ? 'codex'
          : taskId.includes('agy')
            ? 'agy'
            : taskId.includes('droid')
              ? 'droid'
              : 'claude');
      // Group 1 builtins: `/doctor`, `/new`, plus `/undo` when `supportsTurnRollback !== false` (`FD-6` §6.3; zero `/handoff`, `/goal`)
      const supportsTurnRollback =
        snapshotsByHost.get(hostId)?.capabilities.supportsTurnRollback !== false;
      const items: SlashCommandItem[] = [
        {
          name: '/doctor',
          description: '打开宿主机环境体检与统一设置中心',
          scope: 'builtin',
          template: null,
        },
        {
          name: '/new',
          description: '在当前隔离 Worktree 开启干净新会话（保留全部代码改动）',
          scope: 'builtin',
          template: null,
        },
        ...(supportsTurnRollback
          ? [
              {
                name: '/undo',
                description: '回滚至上一轮文件快照，并将原指令与附件退回输入框',
                scope: 'builtin' as const,
                template: null,
              },
            ]
          : []),
        {
          name: '/handoff',
          description: '提取权威交接包并无损热切至其他执行器（保留全部代码与技能血统）',
          scope: 'builtin',
          template: null,
        },
        {
          name: '/goal',
          description: '启用或管理当前任务 Goal Mode 2.0 自主闭环与验收棘轮',
          scope: 'builtin',
          template: null,
        },
        {
          name: '/feedback',
          description: '将当前工作流缺陷或改进建议沉淀至项目自优化问题池（Findings Backlog）',
          scope: 'builtin',
          template: '/feedback ',
        },
        {
          name: '/tdd',
          description: '仓库技能：按红绿重构顺序驱动垂直切片测试',
          scope: 'skill',
          template: '/tdd ',
        },
        {
          name: '/review',
          description: '仓库技能：对照规格卡与编码规范执行双轴审查',
          scope: 'skill',
          template: '/review ',
        },
      ];
      if (harness === 'claude') {
        items.push({
          name: '/claude-compact-audit',
          description: '.claude/commands/claude-compact-audit.md · Claude Code 专属审阅指令',
          scope: 'harness',
          template: '/claude-compact-audit ',
        });
      } else if (harness === 'codex') {
        items.push({
          name: '/codex-patch-check',
          description: '.codex/commands/codex-patch-check.md · Codex 专属补丁核验指令',
          scope: 'harness',
          template: '/codex-patch-check ',
        });
      } else if (harness === 'agy') {
        items.push({
          name: '/agy-plan-audit',
          description: '.agy/commands/agy-plan-audit.md · AGY 专属计划审计指令',
          scope: 'harness',
          template: '/agy-plan-audit ',
        });
      } else if (harness === 'droid') {
        items.push({
          name: '/droid-fast-fix',
          description: '.droid/commands/droid-fast-fix.md · Droid 专属快速修复指令',
          scope: 'harness',
          template: '/droid-fast-fix ',
        });
      }
      return items;
    },

    async uploadAsset(
      hostId: string,
      _taskId: string,
      file: Blob,
      mime: 'image/png' | 'image/jpeg' | 'image/webp',
      onProgress?: (pct: number) => void,
      signal?: AbortSignal,
    ): Promise<{ blake3Hex: string; relPath: string }> {
      if (signal?.aborted) {
        throw new DOMException('Upload aborted', 'AbortError');
      }
      const snap = snapshotsByHost.get(hostId);
      const hostAlias = hosts.find((h) => h.hostId === hostId)?.alias ?? DEFAULT_HOST_ALIAS;
      if (snap?.routeTier === 'offline' || snap?.phase === 'offline') {
        throw makeError(
          'PAIRING_HOST_UNREACHABLE',
          '宿主机离线时暂不支持上传图片附件',
          'reconnect_now',
          '立即重连',
          hostAlias,
        );
      }
      const allowedExt: Record<string, string> = {
        'image/png': 'png',
        'image/jpeg': 'jpg',
        'image/webp': 'webp',
      };
      const ext = allowedExt[mime];
      if (!ext) {
        throw makeError(
          'UNSUPPORTED_ASSET_MIME',
          '当前仅支持 PNG、JPEG 与 WebP 格式图片附件',
          'reselect_asset',
          '重新选择图片',
          hostAlias,
        );
      }
      const MAX_BYTES = 10 * 1024 * 1024;
      if (file.size > MAX_BYTES) {
        throw makeError(
          'ASSET_TOO_LARGE',
          '单个附件超过 10 MiB 体积上限',
          'replace_asset',
          '压缩或更换图片',
          hostAlias,
        );
      }

      const CHUNK_BYTES = 256 * 1024;
      const totalChunks = Math.max(2, Math.ceil(file.size / CHUNK_BYTES));
      onProgress?.(0);
      for (let i = 1; i <= totalChunks; i += 1) {
        if (signal?.aborted) {
          throw new DOMException('Upload aborted', 'AbortError');
        }
        if (assetUploadChunkDelayMs > 0) {
          await new Promise<void>((resolve, reject) => {
            const onAbort = () => {
              window.clearTimeout(timer);
              reject(new DOMException('Upload aborted', 'AbortError'));
            };
            const timer = window.setTimeout(() => {
              signal?.removeEventListener('abort', onAbort);
              resolve();
            }, assetUploadChunkDelayMs);
            signal?.addEventListener('abort', onAbort, { once: true });
          });
        }
        if (signal?.aborted) {
          throw new DOMException('Upload aborted', 'AbortError');
        }
        if (failNextAssetUpload && i === Math.ceil(totalChunks / 2)) {
          failNextAssetUpload = false;
          throw makeError(
            'RELAY_UNREACHABLE',
            '图片上传中断（网络切换导致分片超时），可一键重试上传',
            'retry_operation',
            '重试上传',
            hostAlias,
          );
        }
        const pct = Math.min(100, Math.round((i / totalChunks) * 100));
        onProgress?.(pct);
      }
      if (signal?.aborted) {
        throw new DOMException('Upload aborted', 'AbortError');
      }

      // Deterministic 64-hex digest from payload bytes + length (FileReader fallback for jsdom)
      const arrayBuf =
        typeof file.arrayBuffer === 'function'
          ? await file.arrayBuffer()
          : await new Promise<ArrayBuffer>((resolve, reject) => {
              const reader = new FileReader();
              reader.onload = () =>
                resolve(reader.result instanceof ArrayBuffer ? reader.result : new ArrayBuffer(0));
              reader.onerror = () => reject(reader.error ?? new Error('Failed to read asset bytes'));
              reader.readAsArrayBuffer(file);
            });
      const buf = new Uint8Array(arrayBuf);
      let h1 = 0x811c9dc5;
      let h2 = 0x9e3779b1;
      for (let i = 0; i < buf.length; i += 1) {
        const b = buf[i] ?? 0;
        h1 = Math.imul(h1 ^ b, 0x01000193) >>> 0;
        h2 = Math.imul(h2 ^ (b + i), 0x85ebca6b) >>> 0;
      }
      const seedHex = `${h1.toString(16).padStart(8, '0')}${h2.toString(16).padStart(8, '0')}${buf.length
        .toString(16)
        .padStart(8, '0')}`;
      const blake3Hex = seedHex.repeat(3).slice(0, 64);
      const relPath = `.agents/task/assets/input-${blake3Hex}.${ext}`;

      // Store preview data URL so `resolveAssetUrl` works across task switches & lightbox
      const dataUrl = await new Promise<string>((resolve) => {
        const reader = new FileReader();
        reader.onload = () => resolve(typeof reader.result === 'string' ? reader.result : '');
        reader.onerror = () => resolve('');
        reader.readAsDataURL(file);
      });
      if (dataUrl) {
        fixtureAssetUrls.set(`${hostId}:${blake3Hex}`, dataUrl);
      }
      fixtureUploadedMeta.set(`${hostId}:${blake3Hex}`, {
        mime,
        byteLen: file.size,
        relPath,
      });
      return { blake3Hex, relPath };
    },

    async listTaskAssets(hostId: string, taskId: string): Promise<TaskAssetSummary[]> {
      return [...(taskAssetsByScope.get(`${hostId}:${taskId}`) ?? [])];
    },

    async listCronJobs(hostId: string, projectId?: string): Promise<CronJobSummary[]> {
      const list = cronJobsByHost.get(hostId) ?? [];
      const filtered = projectId ? list.filter((j) => j.projectId === projectId) : list;
      return sortCronJobsForDisplay(filtered);
    },

    async listPendingApprovals(hostId: string): Promise<PendingApprovalSummary[]> {
      return [...(pendingApprovalsByHost.get(hostId) ?? [])];
    },

    async listUnifiedInbox(hostId?: string): Promise<UnifiedInboxItem[]> {
      const tasksObj: Record<string, TaskDetail[]> = {};
      for (const [hid, list] of tasksByHost.entries()) {
        tasksObj[hid] = list;
      }
      const approvalsObj: Record<string, PendingApprovalSummary[]> = {};
      for (const [hid, list] of pendingApprovalsByHost.entries()) {
        approvalsObj[hid] = list;
      }
      const assetsObj: Record<string, TaskAssetSummary[]> = {};
      for (const [scope, list] of taskAssetsByScope.entries()) {
        assetsObj[scope] = list;
      }
      return synthesizeUnifiedInboxItems({
        hosts,
        tasksByHost: tasksObj,
        pendingApprovalsByHost: approvalsObj,
        taskAssetsByScope: assetsObj,
        hostFilter: hostId ?? null,
      });
    },

    async previewCronSchedule(hostId: string, scheduleExpr: string): Promise<CronSchedulePreview> {
      const snap = snapshotsByHost.get(hostId);
      const isOffline = snap?.routeTier === 'offline' || snap?.phase === 'offline';
      if (!isOffline && cronSaveLatencyMs > 0) {
        await delay(Math.min(cronSaveLatencyMs, 40));
      }
      return evaluateLocalFiveFieldCronPreview(scheduleExpr);
    },

    async listChangedFiles(hostId: string, taskId: string): Promise<ChangedFileSummary[]> {
      return streamEngine.listChangedFiles(hostId, taskId);
    },

    async listDiffComments(hostId: string, taskId: string): Promise<DiffCommentItem[]> {
      return streamEngine.listDiffComments(hostId, taskId);
    },

    async getDiffViewport(
      hostId: string,
      taskId: string,
      relPath: string,
      startLine: number,
      count: number,
    ): Promise<DiffViewport> {
      return streamEngine.getDiffViewport(hostId, taskId, relPath, startLine, count);
    },

    async resolveAssetUrl(hostId: string, blake3Hex: string): Promise<string> {
      const existing = fixtureAssetUrls.get(`${hostId}:${blake3Hex}`);
      if (existing) return existing;
      // Fallback inline deterministic 1x1 SVG data URL for pre-seeded scenario assets
      return 'data:image/svg+xml;utf8,' + encodeURIComponent(
        '<svg xmlns="http://www.w3.org/2000/svg" width="320" height="180" viewBox="0 0 320 180"><rect width="320" height="180" fill="#161920"/><rect x="16" y="16" width="288" height="148" rx="8" fill="#0f1115" stroke="#5e6ad2" stroke-width="2"/><text x="32" y="64" fill="#eceef2" font-family="monospace" font-size="14">error[E0308]: mismatched types</text><text x="32" y="96" fill="#9ba1ae" font-family="monospace" font-size="12">crates/cc-engine/src/asset_store.rs</text></svg>',
      );
    },

    async readTaskArtifact(hostId: string, taskId: string, relPath: string): Promise<string> {
      const hostAlias = hosts.find((h) => h.hostId === hostId)?.alias ?? DEFAULT_HOST_ALIAS;
      const norm = relPath.trim().replace(/\\/g, '/');
      if (
        !norm ||
        relPath.includes('\0') ||
        norm.startsWith('/') ||
        norm.includes('..') ||
        norm.includes('/./') ||
        norm.includes('//') ||
        !norm.startsWith('.agents/task/') ||
        norm === '.agents/task/' ||
        norm.endsWith('/') ||
        norm.endsWith('/.')
      ) {
        throw makeError(
          'INVALID_PROJECT_CONFIG',
          '越权路径已被拦截：仅允许读取 .agents/task/ 下的任务交接产物',
          'dismiss',
          '我知道了',
          hostAlias,
        );
      }
      await delay(30);
      const scopeKey = `${hostId}:${taskId}`;
      const content = taskArtifactsByScope.get(scopeKey)?.get(norm);
      if (content) return content;
      return `# Authoritative /handoff (${norm})\n\n- 已按 S-21 契约读取受限目录 \`.agents/task/\` 下脱敏完整交接文档。\n`;
    },

    async listExternalSessions(hostId: string): Promise<ExternalSessionSummary[]> {
      const hostAlias = hosts.find((h) => h.hostId === hostId)?.alias ?? DEFAULT_HOST_ALIAS;
      const snap = snapshotsByHost.get(hostId);
      await delay(externalScanLatencyMs);
      if (snap?.routeTier === 'offline' || snap?.phase === 'offline') {
        throw makeError(
          'PAIRING_HOST_UNREACHABLE',
          '宿主机离线，需待宿主机恢复在线后校验外部终端锁状态再接管',
          'reconnect_now',
          '立即重连',
          hostAlias,
        );
      }
      if (failNextExternalScan) {
        failNextExternalScan = false;
        throw makeError(
          'INTERNAL_ERROR',
          '扫描宿主机外部终端会话失败，已保留上次缓存列表，请重试',
          'retry_operation',
          '重试扫描',
          hostAlias,
        );
      }
      const hostMap = externalSessionsByHost.get(hostId);
      if (!hostMap) return [];
      const hostTasks = tasksByHost.get(hostId) ?? [];
      return Array.from(hostMap.values())
        .map((rec) => {
          const matchedTask = hostTasks.find(
            (t) =>
              t.externalTakeover?.externalId === rec.summary.externalId &&
              t.externalTakeover?.harness === rec.summary.harness,
          );
          return {
            ...rec.summary,
            takenOverTaskId: matchedTask?.taskId ?? rec.summary.takenOverTaskId ?? null,
          };
        })
        .sort((a, b) => b.updatedAtMs - a.updatedAtMs);
    },

    async previewExternalSession(
      hostId: string,
      externalId: string,
      harness: HarnessKind,
    ): Promise<ExternalSessionPreview> {
      const hostAlias = hosts.find((h) => h.hostId === hostId)?.alias ?? DEFAULT_HOST_ALIAS;
      const snap = snapshotsByHost.get(hostId);
      await delay(externalScanLatencyMs);
      if (snap?.routeTier === 'offline' || snap?.phase === 'offline') {
        throw makeError(
          'PAIRING_HOST_UNREACHABLE',
          '宿主机离线，需待宿主机恢复在线后校验外部终端锁状态再接管',
          'reconnect_now',
          '立即重连',
          hostAlias,
        );
      }
      const hostMap = externalSessionsByHost.get(hostId);
      const record =
        hostMap?.get(`${harness}:${externalId}`) ??
        Array.from(hostMap?.values() ?? []).find(
          (r) => r.summary.externalId === externalId && r.summary.harness === harness,
        );
      if (!record) {
        throw makeError(
          'INTERNAL_ERROR',
          '外部会话日志不存在或已被原终端清理，请刷新列表',
          'retry_operation',
          '刷新扫描',
          hostAlias,
        );
      }
      const matchedTask = (tasksByHost.get(hostId) ?? []).find(
        (t) =>
          t.externalTakeover?.externalId === record.summary.externalId &&
          t.externalTakeover?.harness === record.summary.harness,
      );
      return {
        summary: {
          ...record.summary,
          takenOverTaskId: matchedTask?.taskId ?? record.summary.takenOverTaskId ?? null,
        },
        entries: record.entries.slice(-24).map((e) => ({
          ...e,
          text: sanitizePreviewText(e.text),
        })),
        truncated: record.truncated || record.entries.length > 24,
        resumeCommand: record.resumeCommand,
      };
    },

    async searchGlobal(
      query: string,
      hostId?: string,
    ): Promise<{ hits: SearchHit[]; offlinePartial: boolean }> {
      const trimmed = query.trim();
      if (!trimmed) {
        return { hits: [], offlinePartial: false };
      }
      if (searchGlobalLatencyMs > 0) {
        await delay(searchGlobalLatencyMs);
      }
      if (failNextSearchGlobal) {
        const code = failNextSearchGlobal;
        failNextSearchGlobal = null;
        throw makeError(
          code,
          '历史检索暂时不可用，已保留输入关键词',
          'retry_operation',
          '重试检索',
          hostId ? (snapshotsByHost.get(hostId)?.hostAlias ?? hostId) : '全部宿主机',
        );
      }

      const needle = trimmed.toLowerCase();
      const targetHosts = hostId ? hosts.filter((h) => h.hostId === hostId) : hosts;
      const remoteDegraded = searchGlobalRemoteFallback !== 'none';
      const offlinePartial =
        remoteDegraded ||
        targetHosts.some((h) => {
          const snap = snapshotsByHost.get(h.hostId);
          return Boolean(snap && (snap.routeTier === 'offline' || snap.phase === 'offline'));
        });

      const localHits: SearchHit[] = [];
      const remoteHits: SearchHit[] = [];
      for (const host of targetHosts) {
        const hid = host.hostId;
        const snap = snapshotsByHost.get(hid);
        const isHostOffline = Boolean(
          snap && (snap.routeTier === 'offline' || snap.phase === 'offline'),
        );
        const localOnly = isHostOffline || remoteDegraded;
        const hotCutoff = hotOnlyCutoffSeqByHost.get(hid) ?? 0;

        const hostTasks = tasksByHost.get(hid) ?? [];
        const taskTitleById = new Map<string, string>(
          hostTasks.map((t) => [t.taskId, t.title]),
        );

        const events = searchableEventsByHost.get(hid) ?? [];
        for (const ev of events) {
          const isColdHistorical = hotCutoff > 0 && ev.eventSeq < hotCutoff;
          if (localOnly && isColdHistorical) continue;
          const text = extractSearchableEventText(ev);
          if (!text || !text.toLowerCase().includes(needle)) continue;
          const hit: SearchHit = {
            hostId: hid,
            eventSeq: ev.eventSeq,
            projectId: ev.projectId,
            taskId: ev.taskId,
            kind: ev.event.kind,
            tsMs: ev.tsMs,
            snippet: buildMatchedSnippet(text, trimmed, 140),
            taskTitle: ev.taskId ? taskTitleById.get(ev.taskId) : undefined,
            hostAlias: host.alias,
          };
          if (isColdHistorical) {
            remoteHits.push(hit);
          } else {
            localHits.push(hit);
          }
        }

        for (const task of hostTasks) {
          const hay = `${task.title} ${task.branchName ?? ''}`.toLowerCase();
          if (!hay.includes(needle)) continue;
          const raw = task.branchName ? `${task.title} · ${task.branchName}` : task.title;
          localHits.push({
            hostId: hid,
            eventSeq: 0,
            projectId: task.projectId,
            taskId: task.taskId,
            kind: 'task_title',
            tsMs: task.updatedAtMs,
            snippet: buildMatchedSnippet(raw, trimmed, 140),
            taskTitle: task.title,
            hostAlias: host.alias,
          });
        }

        for (const proj of projectsByHost.get(hid) ?? []) {
          const hay = `${proj.name} ${proj.repoPath}`.toLowerCase();
          if (!hay.includes(needle)) continue;
          localHits.push({
            hostId: hid,
            eventSeq: 0,
            projectId: proj.projectId,
            taskId: null,
            kind: 'project_title',
            tsMs: proj.createdAtMs,
            snippet: buildMatchedSnippet(`${proj.name} · ${proj.repoPath}`, trimmed, 140),
            taskTitle: proj.name,
            hostAlias: host.alias,
          });
        }
      }

      return {
        hits: mergeHybridSearchHits(localHits, remoteHits, 120),
        offlinePartial,
      };
    },

    async syncNativeTrayBadge(state: NativeTrayBadgeState): Promise<void> {
      if (trayBadgeEquals(lastTrayBadgeState, state)) {
        return;
      }
      lastTrayBadgeState = { ...state };
      postNativeShellBroadcast({
        type: 'tray_badge_updated',
        senderId: NATIVE_SHELL_WINDOW_ID,
        state: lastTrayBadgeState,
      });
    },

    async detectLocalDaemon(): Promise<LocalDaemonDescriptor | null> {
      if (localDaemonMode === 'none') {
        return null;
      }
      return {
        hostId: LOCAL_DAEMON_HOST_ID,
        hostAlias: LOCAL_DAEMON_HOST_ALIAS,
        ipcSocketPath: '~/.cc-agent-rs/daemon.sock',
        pubkeyEd25519Hex: 'aa'.repeat(32),
      };
    },

    async attachLocalDaemon(): Promise<HostSummary> {
      await delay(localDaemonAttachDelayMs);
      if (localDaemonMode === 'none' || localDaemonMode === 'unreachable') {
        throw makeError(
          'DAEMON_IPC_UNREACHABLE',
          '未连接到本机 cc-daemon 守护服务，请启动服务后重试',
          'copy_start_daemon_cmd',
          '复制启动命令',
          LOCAL_DAEMON_HOST_ALIAS,
        );
      }
      const now = Date.now();
      const summary: HostSummary = {
        hostId: LOCAL_DAEMON_HOST_ID,
        alias: LOCAL_DAEMON_HOST_ALIAS,
        osKind: 'macos',
        online: true,
        rttMs: 1,
        routeTier: 'tier0_ipc',
        lastEventSeq: 12,
        authorizedDeviceCount: 1,
      };
      hosts = [summary, ...hosts.filter((h) => h.hostId !== LOCAL_DAEMON_HOST_ID)];
      const localClients: AuthorizedClientSummary[] = [
        {
          clientPubkeyHex: CURRENT_PUBKEY,
          x25519PubkeyHex: '1a'.repeat(32),
          deviceAlias: 'Mac Studio · 本机桌面端',
          clientForm: 'desktop_native',
          pairedAtMs: now,
          revokedAtMs: null,
          isCurrentDevice: true,
        },
      ];
      clientsByHost.set(LOCAL_DAEMON_HOST_ID, localClients);
      const localSnap: HostConnectionSnapshot = {
        ...makeHealthySnapshot(LOCAL_DAEMON_HOST_ID, LOCAL_DAEMON_HOST_ALIAS, 'tier0_ipc', 420),
        lastEventSeq: 12,
      };
      snapshotsByHost.set(LOCAL_DAEMON_HOST_ID, localSnap);
      if (!projectsByHost.has(LOCAL_DAEMON_HOST_ID)) {
        const localProj: ProjectSummary = {
          projectId: 'proj-s37-local',
          name: 'cc-agent-rs',
          repoPath: '/Users/gordon/githome/cc-agent-rs',
          githubRepo: 'GOD-OF-PPT/cc-agent-rs',
          defaultBranch: 'main',
          safeCommands: ['cargo test --workspace', 'npm run typecheck'],
          deployCommand: null,
          maxConcurrent: 2,
          fallbackChain: [],
          createdAtMs: now - 120_000,
        };
        const localTask: TaskDetail = {
          hostId: LOCAL_DAEMON_HOST_ID,
          taskId: 'task-s37-local-01',
          projectId: localProj.projectId,
          title: '本机 Tier-0 IPC 毫秒级直连就绪',
          workMode: 'worktree',
          branchName: 'cc/s37-tier0-ipc',
          baseBranch: 'main',
          worktreePath: '/Users/gordon/.cc-agent-rs/worktrees/proj-s37-local/task-s37-local-01',
          status: 'paused_standby',
          lastTurnSeq: 1,
          permissionLevel: 'supervised',
          defaultTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
          channelId: 'default',
          disposalPolicy: 'create_pr',
          pendingApprovalCount: 0,
          sessionTrustRules: [],
          createdAtMs: now - 60_000,
          updatedAtMs: now - 5_000,
        };
        projectsByHost.set(LOCAL_DAEMON_HOST_ID, [localProj]);
        tasksByHost.set(LOCAL_DAEMON_HOST_ID, [localTask]);
      }
      emitPairingEvent({
        type: 'sas_confirmed',
        host: { ...summary },
        authorizedClients: localClients.map((c) => ({ ...c })),
      });
      emitConnectionEvent({ type: 'snapshot_updated', snapshot: { ...localSnap } });
      return { ...summary };
    },

    async openInExternalIde(
      hostId: string,
      worktreePath: string,
      relPath?: string,
      lineNo?: number,
    ): Promise<void> {
      streamEngine.openInExternalIde(hostId, worktreePath, relPath, lineNo);
    },

    async openExternalUrl(url: string): Promise<void> {
      streamEngine.openExternalUrl(url);
    },

    async previewWorktreeGc(hostId: string): Promise<WorktreeGcCandidate[]> {
      const snap = snapshotsByHost.get(hostId);
      const hostAlias = snap?.hostAlias ?? hostId;
      if (snap && (snap.routeTier === 'offline' || snap.phase === 'offline')) {
        throw makeError(
          'RELAY_UNREACHABLE',
          '宿主机离线，恢复在线后可执行 Worktree 实时脏检与清理',
          'reconnect_now',
          '立即重连',
          hostAlias,
        );
      }
      await delay(worktreeGcScanLatencyMs);
      if (failNextWorktreeGcScan) {
        const code = failNextWorktreeGcScan;
        failNextWorktreeGcScan = null;
        throw makeError(
          code,
          '扫描历史 Worktree 脏状态失败，请重试扫描',
          'retry_operation',
          '重试扫描',
          hostAlias,
        );
      }
      const list = worktreeGcCandidatesByHost.get(hostId) ?? [];
      const tasks = tasksByHost.get(hostId) ?? [];
      const taskById = new Map(tasks.map((t) => [t.taskId, t]));
      return list
        .map((c) => {
          const task = taskById.get(c.taskId);
          const toctouReason = toctouDirtyByScope.get(`${hostId}:${c.taskId}`);
          return {
            ...c,
            dirtyProtected: c.dirtyProtected || Boolean(toctouReason),
            dirtyReason: toctouReason ?? c.dirtyReason,
            archived: task ? Boolean(task.archivedAtMs) : c.archived,
          };
        })
        .sort((a, b) => {
          if (a.dirtyProtected !== b.dirtyProtected) return a.dirtyProtected ? 1 : -1;
          if (b.approxBytes !== a.approxBytes) return b.approxBytes - a.approxBytes;
          return a.taskId.localeCompare(b.taskId);
        });
    },

    async openPty(
      hostId: string,
      taskId: string,
      onData: (bytes: Uint8Array) => void,
      options?: OpenPtyOptions,
    ): Promise<PtySessionHandle> {
      const targetTask = (tasksByHost.get(hostId) ?? []).find((t) => t.taskId === taskId);
      const cwd =
        targetTask?.worktreePath ?? `/Users/gordon/.cc-agent-rs/worktrees/proj-01/${taskId}`;
      return streamEngine.openPty(hostId, taskId, onData, options, cwd);
    },
  };

  const controller: PairingFixtureController = {
    confirmHostSas() {
      if (!pendingPairing) return;
      const snap = pendingPairing;
      pendingPairing = null;
      if (snap.slotKey) {
        consumedSlotIds.add(snap.slotKey);
      }
      wrongCodeStrikes = 0;
      revokedHostIds.delete(snap.hostId);

      const clients = defaultClientsFor(snap.deviceAlias, snap.clientForm);
      clientsByHost.set(snap.hostId, clients);

      const hostSummary: HostSummary = {
        hostId: snap.hostId,
        alias: snap.hostAlias,
        osKind: 'macos',
        online: true,
        rttMs: 0,
        routeTier: 'tier0_ipc',
        lastEventSeq: 48,
        authorizedDeviceCount: clients.length,
      };
      hosts = [hostSummary, ...hosts.filter((h) => h.hostId !== snap.hostId)];
      const connSnap = makeHealthySnapshot(snap.hostId, snap.hostAlias, 'tier0_ipc', 100);
      snapshotsByHost.set(snap.hostId, connSnap);
      queueByHost.set(snap.hostId, []);

      emitPairingEvent({
        type: 'sas_confirmed',
        host: hostSummary,
        authorizedClients: [...clients],
      });
      emitConnectionEvent({ type: 'snapshot_updated', snapshot: connSnap });
    },

    rejectHostSas() {
      if (!pendingPairing) return;
      pendingPairing = null;
      emitPairingEvent({ type: 'sas_rejected' });
    },

    revokeCurrentDevice(hostId?: string) {
      const target = hostId ? hosts.find((h) => h.hostId === hostId) : hosts[0];
      const resolvedHostId = target?.hostId ?? DEFAULT_HOST_ID;
      const resolvedAlias = target?.alias ?? DEFAULT_HOST_ALIAS;
      revokedHostIds.add(resolvedHostId);
      slotBurned = false;
      wrongCodeStrikes = 0;
      hosts = hosts.filter((h) => h.hostId !== resolvedHostId);
      clientsByHost.delete(resolvedHostId);
      snapshotsByHost.delete(resolvedHostId);
      queueByHost.delete(resolvedHostId);
      emitPairingEvent({
        type: 'device_revoked',
        revokedNotice: {
          hostId: resolvedHostId,
          hostAlias: resolvedAlias,
          reasonCode: 'DEVICE_REVOKED',
        },
      });
    },

    async probeCommandAfterRevoke(hostId?: string): Promise<AppError['code'] | 'OK'> {
      try {
        await bridge.sendCommand(hostId ?? DEFAULT_HOST_ID, { type: 'run_host_doctor' });
        return 'OK';
      } catch (err) {
        if (typeof err === 'object' && err !== null && 'code' in err) {
          return (err as AppError).code;
        }
        return 'INTERNAL_ERROR';
      }
    },

    seedPairedState() {
      const form = detectInitialForm();
      const clients = defaultClientsFor(
        form === 'mobile_pwa' ? 'iPhone 16 Pro · 主屏幕 PWA' : 'Mac Studio · 主力桌面端',
        form,
      );
      clientsByHost.set(DEFAULT_HOST_ID, clients);
      const hostSummary: HostSummary = {
        hostId: DEFAULT_HOST_ID,
        alias: DEFAULT_HOST_ALIAS,
        osKind: 'macos',
        online: true,
        rttMs: 0,
        routeTier: 'tier0_ipc',
        lastEventSeq: 48,
        authorizedDeviceCount: clients.length,
      };
      hosts = [hostSummary];
      const connSnap = makeHealthySnapshot(DEFAULT_HOST_ID, DEFAULT_HOST_ALIAS, 'tier0_ipc', 100);
      snapshotsByHost.set(DEFAULT_HOST_ID, connSnap);
      queueByHost.set(DEFAULT_HOST_ID, []);
      revokedHostIds.clear();
      consumedSlotIds.clear();
      consumedOnNextRevoke.clear();
      slotBurned = false;
      wrongCodeStrikes = 0;
      pendingPairing = null;
      emitPairingEvent({
        type: 'sas_confirmed',
        host: hostSummary,
        authorizedClients: [...clients],
      });
      emitConnectionEvent({ type: 'snapshot_updated', snapshot: connSnap });
    },

    reset() {
      hosts = [];
      clientsByHost.clear();
      snapshotsByHost.clear();
      queueByHost.clear();
      doctorByHost.clear();
      securityPostureByHost.clear();
      revokedDeviceCountByHost.clear();
      burnInReportByHost.clear();
      burnInBlockedByHost.clear();
      burnInSignOffByHost.clear();
      v1ManifestCandidatesByHost.clear();
      v1ImportLatencyMs = 40;
      cutoverTelemetryLatencyMs = 40;
      nextV1PreviewError = null;
      failNextBurnInRefresh = false;
      settingsByHost.clear();
      quotasByHost.clear();
      projectsByHost.clear();
      tasksByHost.clear();
      virtualFsByHost.clear();
      clearCloneTimers();
      clearPlanReviseTimers();
      planDecisionLatencyMs = 30;
      failNextPlanDecision = null;
      nextPickedDirectory = '/Users/gordon/workspace/cc-agent-rs';
      cloneScenarioMode = 'auto_complete';
      projectCounter = 1;
      taskCounter = 1;
      consumedSlotIds.clear();
      consumedOnNextRevoke.clear();
      revokedHostIds.clear();
      bufferedEventsByHost.clear();
      streamEngine.reset();
      pendingPairing = null;
      wrongCodeStrikes = 0;
      slotBurned = false;
      handshakeLatencyMs = 180;
      slowDelayMs = 5_600;
      reconnectLatencyMs = 40;
      revokeLatencyMs = 40;
      doctorCheckLatencyMs = 40;
      settingsSaveLatencyMs = 40;
      taskCreateLatencyMs = 40;
      taskCancelLatencyMs = 40;
      assetUploadChunkDelayMs = 45;
      failNextAssetUpload = false;
      fixtureAssetUrls.clear();
      fixtureUploadedMeta.clear();
      taskAssetsByScope.clear();
      designGenerateLatencyMs = 40;
      failNextDesignGenerate = null;
      designAdoptLatencyMs = 35;
      failNextDesignAdopt = null;
      designSeqCounter = 1;
      cronJobsByHost.clear();
      cronSaveLatencyMs = 35;
      failNextCronCommand = null;
      cronSeqCounter = 1;
      pendingApprovalsByHost.clear();
      fixtureOwnedApprovalIds.clear();
      inboxDecisionLatencyMs = 30;
      failNextInboxCommand = null;
      inboxSeqCounter = 1;
      worktreeGcCandidatesByHost.clear();
      toctouDirtyByScope.clear();
      worktreeGcScanLatencyMs = 20;
      worktreeGcExecuteLatencyMs = 25;
      archiveTaskLatencyMs = 25;
      failNextWorktreeGcScan = null;
      failNextWorktreeGcCommand = null;
      failNextArchiveCommand = null;
      searchableEventsByHost.clear();
      hotOnlyCutoffSeqByHost.clear();
      searchGlobalLatencyMs = 6;
      failNextSearchGlobal = null;
      searchGlobalRemoteFallback = 'none';
      lastTrayBadgeState = null;
      failNextDoctorWithTimeout = false;
      doctorRecheckResolvesHealthy = true;
      harnessAuthOverrideByHost.clear();
      discoveredModelsOverrideByHost.clear();
      channelsOverrideByHost.clear();
      channelSwitchLatencyMs = 40;
      failNextChannelSwitch = false;
      handoffSwitchLatencyMs = 40;
      failNextHandoffSwitch = false;
      handoffSeqByScope.clear();
      lineageByScope.clear();
      taskArtifactsByScope.clear();
      externalSessionsByHost.clear();
      externalScanLatencyMs = 20;
      externalActionLatencyMs = 30;
      failNextExternalScan = false;
      forceRaceLockExternalId = null;
    },

    setLatencyMs(ms: number) {
      handshakeLatencyMs = Math.max(0, ms);
    },

    setSlowDelayMs(ms: number) {
      slowDelayMs = Math.max(0, ms);
    },

    setReconnectLatencyMs(ms: number) {
      reconnectLatencyMs = Math.max(0, ms);
    },

    setRevokeLatencyMs(ms: number) {
      revokeLatencyMs = Math.max(0, ms);
    },

    runScenarioTierSwitchAndOfflineVps(step: S05TierScenarioStep) {
      ensureHostPresent(DEFAULT_HOST_ID, DEFAULT_HOST_ALIAS, 'macos');
      const base =
        snapshotsByHost.get(DEFAULT_HOST_ID) ??
        makeHealthySnapshot(DEFAULT_HOST_ID, DEFAULT_HOST_ALIAS);

      if (step === 'tier0') {
        putSnapshot({
          ...base,
          phase: 'ready',
          routeTier: 'tier0_ipc',
          rttUs: 100,
          relayReachable: true,
          statusError: null,
        });
      } else if (step === 'reconnecting') {
        putSnapshot({
          ...base,
          phase: 'reconnecting',
          routeTier: 'tier2_p2p_quic',
          rttUs: null,
          relayReachable: true,
          statusError: null,
        });
      } else if (step === 'tier2_p2p') {
        putSnapshot({
          ...base,
          phase: 'ready',
          routeTier: 'tier2_p2p_quic',
          rttUs: 18_000,
          relayReachable: true,
          statusError: null,
        });
      } else if (step === 'tier3_wss') {
        putSnapshot({
          ...base,
          phase: 'ready',
          routeTier: 'tier3_relay_wss',
          rttUs: 46_000,
          relayReachable: true,
          statusError: null,
        });
      } else if (step === 'vps_stopped_on_tier0') {
        putSnapshot({
          ...base,
          phase: 'ready',
          routeTier: 'tier0_ipc',
          rttUs: 100,
          relayReachable: false,
          statusError: null,
        });
      }
    },

    runScenarioMailboxQueueAndFull(step: S05MailboxScenarioStep) {
      ensureHostPresent(WIN11_HOST_ID, WIN11_HOST_ALIAS, 'windows');
      const now = Date.now();
      const base =
        snapshotsByHost.get(WIN11_HOST_ID) ??
        makeHealthySnapshot(WIN11_HOST_ID, WIN11_HOST_ALIAS, 'offline', null);

      if (step === 'offline_2_items') {
        const items: OfflineQueueItem[] = [
          {
            clientCmdId: '01950000-0000-7000-8000-000000000501',
            hostId: WIN11_HOST_ID,
            summaryLabel: '批准构建命令：cargo test -p cc-transport',
            byteLen: 210_000,
            createdAtMs: now - 120_000,
            expiresAtMs: now + MAILBOX_TTL_MS,
            taskId: 'task-win11-01',
          },
          {
            clientCmdId: '01950000-0000-7000-8000-000000000502',
            hostId: WIN11_HOST_ID,
            summaryLabel: '追加任务指令：补齐四级路由超时单测并检查 Clippy',
            byteLen: 209_430,
            createdAtMs: now - 45_000,
            expiresAtMs: now + MAILBOX_TTL_MS,
            taskId: 'task-win11-01',
          },
        ];
        queueByHost.set(WIN11_HOST_ID, items);
        consumedOnNextRevoke.clear();
        const usedBytes = items.reduce((s, i) => s + i.byteLen, 0);
        putSnapshot({
          ...base,
          hostAlias: WIN11_HOST_ALIAS,
          phase: 'offline',
          routeTier: 'offline',
          rttUs: null,
          relayReachable: true,
          offlineQueuedCount: items.length,
          offlineUsedBytes: usedBytes,
          offlineQuotaBytes: MAILBOX_QUOTA_BYTES,
          statusError: null,
        });
        emitConnectionEvent({
          type: 'queue_updated',
          hostId: WIN11_HOST_ID,
          items: items.map((i) => ({ ...i })),
        });
      } else if (step === 'mark_next_revoke_consumed') {
        const list = queueByHost.get(WIN11_HOST_ID) ?? [];
        for (const item of list) {
          consumedOnNextRevoke.add(item.clientCmdId);
        }
      } else if (step === 'quota_full_8mib') {
        const items: OfflineQueueItem[] = [
          {
            clientCmdId: '01950000-0000-7000-8000-000000000509',
            hostId: WIN11_HOST_ID,
            summaryLabel: '大附件指令包（待主机上线拉取）',
            byteLen: MAILBOX_QUOTA_BYTES,
            createdAtMs: now - 30_000,
            expiresAtMs: now + MAILBOX_TTL_MS,
            taskId: 'task-win11-01',
          },
        ];
        queueByHost.set(WIN11_HOST_ID, items);
        putSnapshot({
          ...base,
          hostAlias: WIN11_HOST_ALIAS,
          phase: 'offline',
          routeTier: 'offline',
          rttUs: null,
          relayReachable: true,
          offlineQueuedCount: items.length,
          offlineUsedBytes: MAILBOX_QUOTA_BYTES,
          offlineQuotaBytes: MAILBOX_QUOTA_BYTES,
          statusError: makeError(
            'MAILBOX_QUOTA_EXCEEDED',
            '离线密文信箱已满（8 MiB），请撤回部分待发指令或等待宿主机上线',
            'manage_offline_queue',
            '管理离线队列',
            WIN11_HOST_ALIAS,
          ),
        });
        emitConnectionEvent({
          type: 'queue_updated',
          hostId: WIN11_HOST_ID,
          items: items.map((i) => ({ ...i })),
        });
      }
    },

    runScenarioOfflineSkippedAndSkew(step: S05SkewScenarioStep) {
      ensureHostPresent(DEFAULT_HOST_ID, DEFAULT_HOST_ALIAS, 'macos');
      const base =
        snapshotsByHost.get(DEFAULT_HOST_ID) ??
        makeHealthySnapshot(DEFAULT_HOST_ID, DEFAULT_HOST_ALIAS);

      if (step === 'skipped_with_draft') {
        putSnapshot({
          ...base,
          phase: 'ready',
          routeTier: 'tier2_p2p_quic',
          rttUs: 18_000,
          lastEventSeq: base.lastEventSeq + 3,
          statusError: null,
        });
        emitConnectionEvent({
          type: 'offline_command_skipped',
          notice: {
            hostId: DEFAULT_HOST_ID,
            hostAlias: DEFAULT_HOST_ALIAS,
            clientCmdId: '01950000-0000-7000-8000-000000000599',
            reason: 'turn_seq_stale',
            restoredDraft: '请重构 cc-transport 四级路由重连状态机并验证 20 次切网追平',
            tsMs: Date.now(),
          },
        });
      } else if (step === 'major_mismatch') {
        putSnapshot({
          ...base,
          phase: 'incompatible_major',
          routeTier: 'offline',
          rttUs: null,
          clientProtocolMajor: 2,
          clientProtocolMinor: 1,
          capabilities: {
            protocolMajor: 1,
            protocolMinor: 0,
            supportsTurnRollback: false,
            supportsRemoteClone: false,
            supportsRmcpTeam: false,
            supportsStr0mLan: false,
          },
          statusError: makeError(
            'PROTOCOL_MAJOR_MISMATCH',
            '客户端 (v2.1) 与宿主机 (v1.0) 主版本不兼容',
            'open_upgrade_guide',
            '查看升级指引',
            DEFAULT_HOST_ALIAS,
          ),
        });
      } else if (step === 'minor_skew') {
        putSnapshot({
          ...base,
          phase: 'ready',
          routeTier: 'tier0_ipc',
          rttUs: 100,
          clientProtocolMajor: 2,
          clientProtocolMinor: 1,
          capabilities: {
            protocolMajor: 2,
            protocolMinor: 0,
            supportsTurnRollback: false,
            supportsRemoteClone: true,
            supportsRmcpTeam: true,
            supportsStr0mLan: false,
          },
          statusError: null,
        });
      }
    },

    runScenarioS07DoctorPartialMissing(opts?: { allHarnessesMissing?: boolean }) {
      ensureHostPresent(DEFAULT_HOST_ID, DEFAULT_HOST_ALIAS, 'macos');
      harnessAuthOverrideByHost.delete(DEFAULT_HOST_ID);
      const tools = makePartialMissingDoctorTools(Boolean(opts?.allHarnessesMissing));
      const now = Date.now();
      const discoveredModels = makeDefaultDiscoveredModels(false);
      const report: HostDoctorReport = {
        hostId: DEFAULT_HOST_ID,
        serviceActive: true,
        toolsJson: JSON.stringify(tools),
        checkedAtMs: now,
        discoveredModels,
        channels: makeDefaultChannels(),
      };
      doctorByHost.set(DEFAULT_HOST_ID, report);
      doctorRecheckResolvesHealthy = true;
      emitEventBatch(DEFAULT_HOST_ID, [
        {
          hostId: DEFAULT_HOST_ID,
          eventSeq: ++doctorEventSeq,
          projectId: null,
          taskId: null,
          sessionId: null,
          tsMs: now,
          causalityCmdId: null,
          event: {
            kind: 'host_doctor_updated',
            tools_json: report.toolsJson,
            service_active: report.serviceActive,
            discovered_models: discoveredModels,
            channels: report.channels,
          },
        },
      ]);
    },

    runScenarioS07DoctorEmpty() {
      ensureHostPresent(DEFAULT_HOST_ID, DEFAULT_HOST_ALIAS, 'macos');
      harnessAuthOverrideByHost.delete(DEFAULT_HOST_ID);
      const report: HostDoctorReport = {
        hostId: DEFAULT_HOST_ID,
        serviceActive: false,
        toolsJson: '[]',
        checkedAtMs: 0,
        discoveredModels: [],
        channels: [],
      };
      doctorByHost.set(DEFAULT_HOST_ID, report);
      doctorRecheckResolvesHealthy = true;
      emitEventBatch(DEFAULT_HOST_ID, [
        {
          hostId: DEFAULT_HOST_ID,
          eventSeq: ++doctorEventSeq,
          projectId: null,
          taskId: null,
          sessionId: null,
          tsMs: 0,
          causalityCmdId: null,
          event: {
            kind: 'host_doctor_updated',
            tools_json: '[]',
            service_active: false,
            discovered_models: [],
            channels: [],
          },
        },
      ]);
    },

    runScenarioS07DoctorTimeout(failNext: boolean) {
      failNextDoctorWithTimeout = failNext;
    },

    setDoctorCheckLatencyMs(ms: number) {
      doctorCheckLatencyMs = Math.max(0, ms);
    },

    setSettingsSaveLatencyMs(ms: number) {
      settingsSaveLatencyMs = Math.max(0, ms);
    },

    simulateRemoteHostSettingsUpdated(patch: HostSettingsPatch, hostId?: string) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      ensureHostPresent(targetHostId, DEFAULT_HOST_ALIAS, 'macos');
      const current = settingsByHost.get(targetHostId) ?? makeDefaultEffectiveSettings(targetHostId);
      const next: EffectiveSettings = {
        ...current,
        defaultTriple: { ...current.defaultTriple },
      };
      if ('relayUrl' in patch) next.relayUrl = patch.relayUrl?.trim() || null;
      if (patch.managedCloneRoot !== undefined) next.managedCloneRoot = patch.managedCloneRoot;
      if (patch.defaultTriple !== undefined) next.defaultTriple = { ...patch.defaultTriple };
      if (patch.permissionLevel !== undefined) next.permissionLevel = patch.permissionLevel;
      if (patch.disposalPolicy !== undefined) next.disposalPolicy = patch.disposalPolicy;
      if ('dndStartHhmm' in patch) next.dndStartHhmm = patch.dndStartHhmm?.trim() || null;
      if ('dndEndHhmm' in patch) next.dndEndHhmm = patch.dndEndHhmm?.trim() || null;
      if ('dndTimezone' in patch) next.dndTimezone = patch.dndTimezone?.trim() || null;

      settingsByHost.set(targetHostId, next);
      emitEventBatch(targetHostId, [
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: null,
          taskId: null,
          sessionId: null,
          tsMs: Date.now(),
          causalityCmdId: null,
          event: {
            kind: 'host_settings_updated',
            settings: { ...next, defaultTriple: { ...next.defaultTriple } },
          },
        },
      ]);
    },

    seedVirtualHostFs(
      entries: Array<{ path: string; exists: boolean; isGitRepo: boolean; branch?: string }>,
      hostId?: string,
    ) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      const fsMap = ensureVirtualFs(targetHostId);
      for (const item of entries) {
        const normalized = normalizeDisplayRepoPath(item.path);
        fsMap.set(normalized, {
          exists: item.exists,
          isGitRepo: item.isGitRepo,
          branch: item.branch ?? 'main',
        });
      }
    },

    setNextPickedDirectory(path: string | null) {
      nextPickedDirectory = path;
    },

    setCloneScenarioMode(mode: 'auto_complete' | 'pause_at_35' | 'fail_git_auth') {
      cloneScenarioMode = mode;
    },

    advancePausedCloneToComplete(cloneJobId?: string) {
      const id = cloneJobId ?? activeCloneTimers.keys().next().value;
      if (id) {
        finalizeFixtureClone(id);
      }
    },

    resetProjectsForHost(hostId?: string) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      clearCloneTimers();
      projectsByHost.set(targetHostId, []);
      tasksByHost.set(targetHostId, []);
    },

    simulateRemoteTaskCancelled(taskId: string, hostId?: string, reason = '另一台已授权设备取消了该任务') {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      const list = tasksByHost.get(targetHostId) ?? [];
      const target = list.find((t) => t.taskId === taskId);
      if (!target) return;
      const now = Date.now();
      tasksByHost.set(
        targetHostId,
        list.map((t) =>
          t.taskId === taskId ? { ...t, status: 'cancelled' as const, updatedAtMs: now } : t,
        ),
      );
      emitEventBatch(targetHostId, [
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: target.projectId,
          taskId,
          sessionId: null,
          tsMs: now,
          causalityCmdId: null,
          event: {
            kind: 'task_status_changed',
            status: 'cancelled',
            reason,
          },
        },
      ]);
    },

    seedUnseenMainDirWriteTask(projectId: string, title: string, hostId?: string): TaskDetail {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      const project = (projectsByHost.get(targetHostId) ?? []).find(
        (p) => p.projectId === projectId,
      );
      const now = Date.now();
      const taskId = `task-${String(taskCounter++).padStart(3, '0')}`;
      const detail: TaskDetail = {
        hostId: targetHostId,
        taskId,
        projectId,
        title,
        workMode: 'main_dir',
        status: 'running',
        lastTurnSeq: 1,
        permissionLevel: 'supervised',
        defaultTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
        channelId: 'default',
        disposalPolicy: 'create_pr',
        branchName: project?.defaultBranch ?? 'main',
        baseBranch: project?.defaultBranch ?? 'main',
        worktreePath: project?.repoPath ?? '/Users/gordon/workspace/cc-agent-rs',
        pendingApprovalCount: 0,
        sessionTrustRules: [],
        createdAtMs: now,
        updatedAtMs: now,
      };
      const prev = tasksByHost.get(targetHostId) ?? [];
      // Intentionally inserted on host without emitting `task_created` to model exact same-ms race (`S-09` §4.2)
      tasksByHost.set(targetHostId, [detail, ...prev]);
      return { ...detail, defaultTriple: { ...detail.defaultTriple } };
    },

    seedTaskHistory(taskId: string, pairsCount: number, emitLive = true, hostId?: string) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      const events = streamEngine.seedTaskHistory(targetHostId, taskId, pairsCount);
      if (emitLive && events.length > 0) {
        emitEventBatch(targetHostId, events);
      }
    },

    setTaskCreateLatencyMs(ms: number) {
      taskCreateLatencyMs = Math.max(0, ms);
    },

    setTaskCancelLatencyMs(ms: number) {
      taskCancelLatencyMs = Math.max(0, ms);
    },

    resetTasksForHost(hostId?: string) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      tasksByHost.set(targetHostId, []);
    },

    setAssetUploadChunkDelayMs(ms: number) {
      assetUploadChunkDelayMs = Math.max(0, ms);
    },

    setFailNextAssetUpload(fail: boolean) {
      failNextAssetUpload = fail;
    },

    setTaskWorktreeCleaned(taskId: string, cleaned: boolean, hostId?: string) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      const list = tasksByHost.get(targetHostId) ?? [];
      const target = list.find((t) => t.taskId === taskId);
      if (!target) return;
      const now = Date.now();
      const updatedTask: TaskDetail = {
        ...target,
        worktreePath: cleaned
          ? null
          : `/Users/gordon/.cc-agent-rs/worktrees/${target.projectId}/${target.taskId}`,
        status: cleaned ? 'cancelled' : target.status === 'cancelled' ? 'queued' : target.status,
        updatedAtMs: now,
      };
      tasksByHost.set(
        targetHostId,
        list.map((t) => (t.taskId === taskId ? updatedTask : t)),
      );
      if (cleaned) {
        streamEngine.terminateTaskPty(taskId);
      }
      emitEventBatch(targetHostId, [
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: updatedTask.projectId,
          taskId: updatedTask.taskId,
          sessionId: null,
          tsMs: now,
          causalityCmdId: null,
          event: {
            kind: 'task_created',
            task: { ...updatedTask, defaultTriple: { ...updatedTask.defaultTriple } },
          },
        },
      ]);
    },

    setHarnessAuthState(
      harness: HarnessKind,
      authState: HostToolAuthState,
      installed = true,
      hostId?: string,
    ) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      ensureHostPresent(targetHostId, DEFAULT_HOST_ALIAS, 'macos');
      applyHarnessAuthOverride(targetHostId, harness, authState, installed);
    },

    setDiscoveredModels(models: HarnessModelDescriptor[], hostId?: string) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      ensureHostPresent(targetHostId, DEFAULT_HOST_ALIAS, 'macos');
      discoveredModelsOverrideByHost.set(targetHostId, models);
      const existing = doctorByHost.get(targetHostId);
      const resolvedChannels = resolveChannelsForHost(targetHostId);
      const now = Date.now();
      const nextReport: HostDoctorReport = {
        hostId: targetHostId,
        serviceActive: existing?.serviceActive ?? true,
        toolsJson: existing?.toolsJson ?? JSON.stringify(makeHealthyDoctorTools()),
        checkedAtMs: now,
        discoveredModels: models,
        channels: resolvedChannels,
      };
      doctorByHost.set(targetHostId, nextReport);
      emitEventBatch(targetHostId, [
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: null,
          taskId: null,
          sessionId: null,
          tsMs: now,
          causalityCmdId: null,
          event: {
            kind: 'host_doctor_updated',
            tools_json: nextReport.toolsJson,
            service_active: nextReport.serviceActive,
            discovered_models: models,
            channels: resolvedChannels,
          },
        },
      ]);
    },

    setHarnessChannels(
      harness: HarnessKind,
      channels: HarnessChannelDescriptor[],
      hostId?: string,
    ) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      ensureHostPresent(targetHostId, DEFAULT_HOST_ALIAS, 'macos');
      applyHarnessChannelsOverride(targetHostId, harness, channels);
    },

    setChannelSwitchLatencyMs(ms: number) {
      channelSwitchLatencyMs = Math.max(0, ms);
    },

    setFailNextChannelSwitch(fail: boolean) {
      failNextChannelSwitch = fail;
    },

    setQuotaSnapshots(quotas: QuotaSnapshotDto[], hostId?: string) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      ensureHostPresent(targetHostId, DEFAULT_HOST_ALIAS, 'macos');
      const now = Date.now();
      const cloned = quotas.map((q) => ({
        ...q,
        channelId: normalizeChannelId(q.channelId),
        updatedAtMs: q.updatedAtMs || now,
      }));
      quotasByHost.set(targetHostId, cloned);
      if (cloned.length > 0) {
        emitEventBatch(
          targetHostId,
          cloned.map((q) => ({
            hostId: targetHostId,
            eventSeq: ++doctorEventSeq,
            projectId: null,
            taskId: null,
            sessionId: null,
            tsMs: q.updatedAtMs,
            causalityCmdId: null,
            event: {
              kind: 'quota_updated',
              harness: q.harness,
              channel_id: q.channelId,
              usage_pct: q.usagePct,
              health: q.health,
              resets_at_ms: q.resetsAtMs,
            },
          })),
        );
      }
    },

    emitQuotaUpdated(
      snapshot: Omit<QuotaSnapshotDto, 'updatedAtMs'> & { updatedAtMs?: number },
      hostId?: string,
    ) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      ensureHostPresent(targetHostId, DEFAULT_HOST_ALIAS, 'macos');
      const tsMs = snapshot.updatedAtMs ?? Date.now();
      emitEventBatch(targetHostId, [
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: null,
          taskId: null,
          sessionId: null,
          tsMs,
          causalityCmdId: null,
          event: {
            kind: 'quota_updated',
            harness: snapshot.harness,
            channel_id: normalizeChannelId(snapshot.channelId),
            usage_pct: snapshot.usagePct,
            health: snapshot.health,
            resets_at_ms: snapshot.resetsAtMs ?? null,
          },
        },
      ]);
    },

    setFailNextHandoffSwitch(fail: boolean) {
      failNextHandoffSwitch = fail;
    },

    setHandoffSwitchLatencyMs(ms: number) {
      handoffSwitchLatencyMs = Math.max(0, ms);
    },

    addTaskLineageItems(taskId: string, items: string[], hostId?: string) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      const set = ensureLineageSet(`${targetHostId}:${taskId}`);
      for (const item of items) {
        if (item.trim()) set.add(item.trim());
      }
    },

    getTaskSafeSwitchback(hostId: string, taskId: string): SafeSwitchbackState | null {
      const task = (tasksByHost.get(hostId) ?? []).find((t) => t.taskId === taskId);
      return task?.safeSwitchback ? { ...task.safeSwitchback } : null;
    },

    seedExternalSessions(sessions, hostId?: string) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      ensureHostPresent(targetHostId, DEFAULT_HOST_ALIAS, 'macos');
      const hostMap = ensureHostExternalMap(targetHostId);
      hostMap.clear();
      for (const item of sessions) {
        const key = `${item.summary.harness}:${item.summary.externalId}`;
        hostMap.set(key, {
          summary: {
            ...item.summary,
            takenOverTaskId: item.summary.takenOverTaskId ?? null,
          },
          entries: item.entries.map((e) => ({ ...e, text: sanitizePreviewText(e.text) })),
          syncedEntryCount: 0,
          resumeCommand:
            item.resumeCommand ??
            buildOfficialResumeCommand(item.summary.harness, item.summary.externalId),
          truncated: Boolean(item.truncated),
        });
      }
    },

    setExternalSessionLocked(externalId: string, locked: boolean, hostId?: string) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      const hostMap = externalSessionsByHost.get(targetHostId);
      if (!hostMap) return;
      for (const rec of hostMap.values()) {
        if (rec.summary.externalId === externalId) {
          rec.summary = { ...rec.summary, lockedByExternal: locked, updatedAtMs: Date.now() };
        }
      }
    },

    appendExternalSessionEntries(
      externalId: string,
      entries: ExternalPreviewEntry[],
      deltaBytes = 2048,
      hostId?: string,
    ) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      const hostMap = externalSessionsByHost.get(targetHostId);
      if (!hostMap) return;
      for (const rec of hostMap.values()) {
        if (rec.summary.externalId === externalId) {
          const sanitized = entries.map((e) => ({ ...e, text: sanitizePreviewText(e.text) }));
          rec.entries = [...rec.entries, ...sanitized];
          rec.summary = {
            ...rec.summary,
            messageCount: rec.summary.messageCount + sanitized.length,
            byteLen: rec.summary.byteLen + Math.max(128, deltaBytes),
            updatedAtMs: Date.now(),
          };
        }
      }
    },

    setExternalScanLatencyMs(ms: number) {
      externalScanLatencyMs = Math.max(0, ms);
    },

    setExternalActionLatencyMs(ms: number) {
      externalActionLatencyMs = Math.max(0, ms);
    },

    setFailNextExternalScan(fail: boolean) {
      failNextExternalScan = fail;
    },

    setForceRaceLockOnNextTakeover(externalId: string | null) {
      forceRaceLockExternalId = externalId;
    },

    setGoalControlLatencyMs(ms: number) {
      goalControlLatencyMs = Math.max(0, ms);
    },

    setFailNextGoalControl(code: AppError['code'] | null) {
      failNextGoalControl = code;
    },

    simulateRemoteGoalStateUpdated(taskId, goalState, opts, hostId?: string) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      const existingTasks = tasksByHost.get(targetHostId) ?? [];
      const targetTask = existingTasks.find((t) => t.taskId === taskId) ?? existingTasks[0];
      if (!targetTask) return;
      const now = Date.now();
      const lockedCount = goalState.contract.acceptanceCriteria.filter((a) => a.locked).length;
      const totalCount = goalState.contract.acceptanceCriteria.length;
      const nextStatus = opts?.taskStatus ?? targetTask.status;
      tasksByHost.set(
        targetHostId,
        existingTasks.map((t) =>
          t.taskId === targetTask.taskId
            ? { ...t, status: nextStatus, goalState, updatedAtMs: now }
            : t,
        ),
      );
      const events: EventEnvelope[] = [
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: targetTask.projectId,
          taskId: targetTask.taskId,
          sessionId: null,
          tsMs: now,
          causalityCmdId: null,
          event: {
            kind: 'goal_iterated',
            iteration: goalState.currentIteration,
            verify_exit_code: goalState.lastVerifyExitCode,
            locked_ac_count: lockedCount,
            total_ac_count: totalCount,
            rotated: Boolean(opts?.rotated),
            verify_output_excerpt: goalState.lastVerifyOutputExcerpt,
            goal_state: goalState,
            circuit_broken: Boolean(opts?.circuitBroken || goalState.status === 'circuit_broken'),
          },
        },
      ];
      if (opts?.taskStatus) {
        events.push({
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: targetTask.projectId,
          taskId: targetTask.taskId,
          sessionId: null,
          tsMs: now + 1,
          causalityCmdId: null,
          event: {
            kind: 'task_status_changed',
            status: opts.taskStatus,
            reason: goalState.statusReason,
          },
        });
      }
      emitEventBatch(targetHostId, events);
    },

    runScenarioS23Gas01Cycle(taskId?: string, hostId?: string) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      const existingTasks = tasksByHost.get(targetHostId) ?? [];
      const targetTask =
        (taskId ? existingTasks.find((t) => t.taskId === taskId) : undefined) ?? existingTasks[0];
      if (!targetTask) return;
      const baseContract: GoalContractDto = targetTask.goalState?.contract ?? {
        objective: '断外网零中继本地全闭环完成 Goal 2.0 验收棘轮与安全点自动轮转（GAS-01）',
        acceptanceCriteria: [
          { id: 'ac-1', title: '实现不可篡改 Acceptance Ratchet 锁定逻辑', passes: false, evidence: '', locked: false },
          { id: 'ac-2', title: '宿主机独立 Verify Gate 绑定进程树回收与脱敏截断', passes: false, evidence: '', locked: false },
          { id: 'ac-3', title: '安全点 75% 自动 /handoff 轮转并全量通过验证', passes: false, evidence: '', locked: false },
        ],
        verifyCommand: 'cargo test -p cc-engine --test s23_goal_ratchet_verify_hud',
        maxIterations: 10,
        autoRotateContext: true,
        contextRotatePercent: 75,
        completionPromise: GOAL_DEFAULT_COMPLETION_PROMISE,
      };
      const now = Date.now();
      // Turn 1: lock first 2 ACs, Verify exit 1
      const c1: GoalContractDto = {
        ...baseContract,
        acceptanceCriteria: baseContract.acceptanceCriteria.map((ac, i) =>
          i < 2 ? { ...ac, passes: true, locked: true, evidence: '第 1 轮单元测试通过并锁定' } : { ...ac },
        ),
      };
      const s1: GoalStateSnapshot = {
        contract: c1,
        status: 'armed_running',
        currentIteration: 1,
        contextUsagePct: 48,
        lastVerifyExitCode: 1,
        lastVerifyOutputExcerpt: 'test ac_3_rotation ... FAILED (exit 1)',
        consecutiveStalledTurns: 0,
        statusReason: '已锁定 2/3 项 AC，正在自动进入下一轮修复剩余项…',
      };
      // Turn 2: context hits 78% >= 75%, triggers safe-point /handoff rotation
      const s2: GoalStateSnapshot = {
        contract: c1,
        status: 'armed_running',
        currentIteration: 2,
        contextUsagePct: 0,
        lastVerifyExitCode: 1,
        lastVerifyOutputExcerpt: '上下文 78% >= 75%，安全点自动 /handoff 轮转至干净窗口',
        consecutiveStalledTurns: 0,
        statusReason: '上下文达 75%，已在安全点执行 /handoff 轮转并无缝续跑',
      };
      // Turn 3: all ACs passed + locked, Verify exit 0 -> completed + under_review
      const c3: GoalContractDto = {
        ...baseContract,
        acceptanceCriteria: baseContract.acceptanceCriteria.map((ac) => ({
          ...ac,
          passes: true,
          locked: true,
          evidence: ac.evidence || '第 3 轮安全点轮转新窗口全部通过并锁定',
        })),
      };
      const s3: GoalStateSnapshot = {
        contract: c3,
        status: 'completed',
        currentIteration: 3,
        contextUsagePct: 19,
        lastVerifyExitCode: 0,
        lastVerifyOutputExcerpt: 'test result: ok. 3 passed; 0 failed (GAS-01 Verify Gate exit 0)',
        consecutiveStalledTurns: 0,
        statusReason: 'Goal 2.0 全部验收标准已锁定且宿主机 Verify Gate 验证通过，等待审阅 Diff',
      };
      const total = baseContract.acceptanceCriteria.length;
      const locked1 = c1.acceptanceCriteria.filter((a) => a.locked).length;
      tasksByHost.set(
        targetHostId,
        existingTasks.map((t) =>
          t.taskId === targetTask.taskId
            ? { ...t, status: 'under_review', goalState: s3, updatedAtMs: now + 30 }
            : t,
        ),
      );
      emitEventBatch(targetHostId, [
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: targetTask.projectId,
          taskId: targetTask.taskId,
          sessionId: null,
          tsMs: now,
          causalityCmdId: null,
          event: {
            kind: 'goal_iterated',
            iteration: 1,
            verify_exit_code: 1,
            locked_ac_count: locked1,
            total_ac_count: total,
            rotated: false,
            verify_output_excerpt: s1.lastVerifyOutputExcerpt,
            goal_state: s1,
            circuit_broken: false,
          },
        },
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: targetTask.projectId,
          taskId: targetTask.taskId,
          sessionId: null,
          tsMs: now + 10,
          causalityCmdId: null,
          event: {
            kind: 'handoff_prepared',
            from: targetTask.defaultTriple,
            authoritative_verbatim: true,
            artifact_path: '.agents/task/handoff-1.md',
            preview_markdown: '# Goal 2.0 75% 安全点自动轮转交接包\n\n已保留全部已锁定 AC 与 Worktree 改动。',
          },
        },
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: targetTask.projectId,
          taskId: targetTask.taskId,
          sessionId: null,
          tsMs: now + 15,
          causalityCmdId: null,
          event: {
            kind: 'executor_switched',
            from_session_id: 'sess-goal-win-1',
            to_session_id: 'sess-goal-win-2',
            to: targetTask.defaultTriple,
            channel_id: targetTask.channelId ?? 'default',
            lineage_count: 2,
          },
        },
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: targetTask.projectId,
          taskId: targetTask.taskId,
          sessionId: null,
          tsMs: now + 20,
          causalityCmdId: null,
          event: {
            kind: 'goal_iterated',
            iteration: 2,
            verify_exit_code: 1,
            locked_ac_count: locked1,
            total_ac_count: total,
            rotated: true,
            verify_output_excerpt: s2.lastVerifyOutputExcerpt,
            goal_state: s2,
            circuit_broken: false,
          },
        },
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: targetTask.projectId,
          taskId: targetTask.taskId,
          sessionId: null,
          tsMs: now + 30,
          causalityCmdId: null,
          event: {
            kind: 'goal_iterated',
            iteration: 3,
            verify_exit_code: 0,
            locked_ac_count: total,
            total_ac_count: total,
            rotated: false,
            verify_output_excerpt: s3.lastVerifyOutputExcerpt,
            goal_state: s3,
            circuit_broken: false,
          },
        },
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: targetTask.projectId,
          taskId: targetTask.taskId,
          sessionId: null,
          tsMs: now + 31,
          causalityCmdId: null,
          event: {
            kind: 'task_status_changed',
            status: 'under_review',
            reason: s3.statusReason,
          },
        },
      ]);
    },

    runScenarioS23RatchetTamperAndStall(taskId?: string, hostId?: string) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      const existingTasks = tasksByHost.get(targetHostId) ?? [];
      const targetTask =
        (taskId ? existingTasks.find((t) => t.taskId === taskId) : undefined) ?? existingTasks[0];
      if (!targetTask) return;
      const now = Date.now();
      const contract: GoalContractDto = {
        objective: '验证已锁定 AC 防篡改棘轮与连续 3 轮空转自动熔断',
        acceptanceCriteria: [
          { id: 'ac-1', title: '前序轮次已验收锁定的核心安全约束', passes: true, evidence: '第 1 轮已通过锁定', locked: true },
          { id: 'ac-2', title: '持续失败触发空转熔断的待修复项', passes: false, evidence: '', locked: false },
        ],
        verifyCommand: 'cargo test -p cc-engine --test s23_ratchet_guard',
        maxIterations: 10,
        autoRotateContext: true,
        contextRotatePercent: 75,
        completionPromise: GOAL_DEFAULT_COMPLETION_PROMISE,
      };
      const tamperState: GoalStateSnapshot = {
        contract,
        status: 'armed_running',
        currentIteration: 2,
        contextUsagePct: 54,
        lastVerifyExitCode: 7,
        lastVerifyOutputExcerpt: 'GOAL_RATCHET_VIOLATION: ac-1 篡改已被宿主机拦截并恢复',
        consecutiveStalledTurns: 1,
        statusReason: '检测到已锁定 AC 被尝试篡改，棘轮锁已拦截并恢复原验收项',
      };
      const brokenState: GoalStateSnapshot = {
        contract,
        status: 'circuit_broken',
        currentIteration: 4,
        contextUsagePct: 68,
        lastVerifyExitCode: 7,
        lastVerifyOutputExcerpt: 'error[E0425]: repeated exit code 7 across 3 stalled turns',
        consecutiveStalledTurns: 3,
        statusReason: '连续 3 轮无有效进展，Goal 2.0 已自动熔断暂停以防空烧额度',
      };
      tasksByHost.set(
        targetHostId,
        existingTasks.map((t) =>
          t.taskId === targetTask.taskId
            ? { ...t, status: 'paused_standby', goalState: brokenState, updatedAtMs: now + 20 }
            : t,
        ),
      );
      emitEventBatch(targetHostId, [
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: targetTask.projectId,
          taskId: targetTask.taskId,
          sessionId: null,
          tsMs: now,
          causalityCmdId: null,
          event: {
            kind: 'goal_iterated',
            iteration: 2,
            verify_exit_code: 7,
            locked_ac_count: 1,
            total_ac_count: 2,
            rotated: false,
            verify_output_excerpt: tamperState.lastVerifyOutputExcerpt,
            goal_state: tamperState,
            circuit_broken: false,
          },
        },
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: targetTask.projectId,
          taskId: targetTask.taskId,
          sessionId: null,
          tsMs: now + 20,
          causalityCmdId: null,
          event: {
            kind: 'goal_iterated',
            iteration: 4,
            verify_exit_code: 7,
            locked_ac_count: 1,
            total_ac_count: 2,
            rotated: false,
            verify_output_excerpt: brokenState.lastVerifyOutputExcerpt,
            goal_state: brokenState,
            circuit_broken: true,
          },
        },
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: targetTask.projectId,
          taskId: targetTask.taskId,
          sessionId: null,
          tsMs: now + 21,
          causalityCmdId: null,
          event: {
            kind: 'task_status_changed',
            status: 'paused_standby',
            reason: brokenState.statusReason,
          },
        },
      ]);
    },

    setPlanDecisionLatencyMs(ms: number) {
      planDecisionLatencyMs = Math.max(0, ms);
    },

    setFailNextPlanDecision(code: AppError['code'] | null) {
      failNextPlanDecision = code;
    },

    runScenarioS24SubmitPlan4StepDag(
      taskId?: string,
      hostId?: string,
      opts?: { seedScrollablePrecedingTurns?: boolean; planId?: string },
    ) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      const existingTasks = tasksByHost.get(targetHostId) ?? [];
      const targetTask =
        (taskId ? existingTasks.find((t) => t.taskId === taskId) : undefined) ?? existingTasks[0];
      if (!targetTask) return;

      const batch: EventEnvelope[] = [];
      if (opts?.seedScrollablePrecedingTurns !== false) {
        const seeded = streamEngine.seedTaskHistory(targetHostId, targetTask.taskId, 7);
        for (const ev of seeded) {
          doctorEventSeq = Math.max(doctorEventSeq, ev.eventSeq);
          batch.push(ev);
        }
      }

      const now = Date.now();
      const planId = opts?.planId ?? 'plan-s24-v1';
      const steps = makeDefaultS24FourStepNodes();
      const planSnapshot: PlanDagSnapshot = {
        planId,
        taskId: targetTask.taskId,
        summary: '4 步有向无环图（DAG）本地编排与双端确认实施计划',
        steps,
        status: 'pending_approval',
        feedback: null,
        decidedBy: null,
        createdAtMs: now,
        decidedAtMs: null,
      };

      tasksByHost.set(
        targetHostId,
        existingTasks.map((t) =>
          t.taskId === targetTask.taskId
            ? {
                ...t,
                status: 'awaiting_approval',
                activePlan: planSnapshot,
                updatedAtMs: now,
              }
            : t,
        ),
      );
      ensureArtifactMap(`${targetHostId}:${targetTask.taskId}`).set(
        '.agents/task/plan.json',
        JSON.stringify(planSnapshot, null, 2),
      );

      batch.push(
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: targetTask.projectId,
          taskId: targetTask.taskId,
          sessionId: `sess-${targetTask.taskId}-orchestrator`,
          tsMs: now,
          causalityCmdId: null,
          event: {
            kind: 'plan_submitted',
            plan_id: planSnapshot.planId,
            steps_json: JSON.stringify(steps),
            summary: planSnapshot.summary,
            plan: planSnapshot,
          },
        },
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: targetTask.projectId,
          taskId: targetTask.taskId,
          sessionId: `sess-${targetTask.taskId}-orchestrator`,
          tsMs: now + 1,
          causalityCmdId: null,
          event: {
            kind: 'task_status_changed',
            status: 'awaiting_approval',
            reason: '编排者已通过本地 rmcp 提交 4 步执行计划，等待人工确认',
          },
        },
      );
      emitEventBatch(targetHostId, batch);
    },

    runScenarioS24RemoteIphoneApprovePlan(planId?: string, taskId?: string, hostId?: string) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      const existingTasks = tasksByHost.get(targetHostId) ?? [];
      const targetTask =
        (taskId ? existingTasks.find((t) => t.taskId === taskId) : undefined) ??
        existingTasks.find((t) => (planId ? t.activePlan?.planId === planId : Boolean(t.activePlan))) ??
        existingTasks[0];
      if (!targetTask || !targetTask.activePlan) return;

      const resolvedPlanId = planId ?? targetTask.activePlan.planId;
      const now = Date.now();
      const updatedPlan: PlanDagSnapshot = {
        ...targetTask.activePlan,
        planId: resolvedPlanId,
        status: 'approved',
        feedback: null,
        decidedBy: 'iPhone 16 Pro',
        decidedAtMs: now,
      };
      tasksByHost.set(
        targetHostId,
        existingTasks.map((t) =>
          t.taskId === targetTask.taskId
            ? { ...t, status: 'running', activePlan: updatedPlan, updatedAtMs: now }
            : t,
        ),
      );
      emitEventBatch(targetHostId, [
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: targetTask.projectId,
          taskId: targetTask.taskId,
          sessionId: `sess-${targetTask.taskId}-orchestrator`,
          tsMs: now,
          causalityCmdId: null,
          event: {
            kind: 'plan_decided',
            plan_id: resolvedPlanId,
            approved: true,
            feedback: null,
            decided_by: 'iPhone 16 Pro',
          },
        },
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: targetTask.projectId,
          taskId: targetTask.taskId,
          sessionId: `sess-${targetTask.taskId}-orchestrator`,
          tsMs: now + 1,
          causalityCmdId: null,
          event: {
            kind: 'task_status_changed',
            status: 'running',
            reason: '已由 iPhone 16 Pro 批准计划并继续执行',
          },
        },
      ]);
    },

    runScenarioS24OfflinePlanAlreadyDecided(restoredDraft?: string, hostId?: string) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      const snap = snapshotsByHost.get(targetHostId);
      const hostAlias = snap?.hostAlias ?? DEFAULT_HOST_ALIAS;
      const nextQueue = (queueByHost.get(targetHostId) ?? []).filter(
        (item) => !item.summaryLabel.includes('DAG'),
      );
      queueByHost.set(targetHostId, nextQueue);
      emitConnectionEvent({
        type: 'queue_updated',
        hostId: targetHostId,
        items: nextQueue.map((i) => ({ ...i })),
      });
      if (snap) {
        putSnapshot({
          ...snap,
          phase: 'ready',
          routeTier: 'tier0_ipc',
          rttUs: 100,
          offlineQueuedCount: nextQueue.length,
          offlineUsedBytes: nextQueue.reduce((sum, q) => sum + q.byteLen, 0),
        });
      }
      const draft =
        restoredDraft ?? '请将第 3 步拆分出单独的安全回归验证子步后再提交计划';
      emitConnectionEvent({
        type: 'offline_command_skipped',
        notice: {
          hostId: targetHostId,
          hostAlias,
          clientCmdId: nextCmdId(),
          reason: 'plan_already_decided',
          restoredDraft: draft,
          tsMs: Date.now(),
        },
      });
    },

    setTeamTemplateLatencyMs(ms: number) {
      teamTemplateLatencyMs = Math.max(0, ms);
    },

    setAgentsMdDecisionLatencyMs(ms: number) {
      agentsMdDecisionLatencyMs = Math.max(0, ms);
    },

    setFailNextAgentsMdDecision(code: AppError['code'] | null) {
      failNextAgentsMdDecision = code;
    },

    seedManyTeamTemplates(count: number, hostId?: string) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      const base = createBuiltinFlagshipTemplate();
      const list: TeamTemplateDto[] = [base];
      for (let i = 1; i < count; i += 1) {
        list.push(
          cloneTeamTemplate(base, {
            templateId: `tpl-bulk-${String(i).padStart(3, '0')}`,
            name: `大规模压测自定义团队模板 #${i}（异构多角色协同验证）`,
            isBuiltin: false,
          }),
        );
      }
      teamTemplatesByHost.set(targetHostId, list);
      emitEventBatch(targetHostId, [
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: null,
          taskId: null,
          sessionId: null,
          tsMs: Date.now(),
          causalityCmdId: null,
          event: {
            kind: 'team_templates_updated',
            templates: list.map((t) => cloneTeamTemplate(t)),
          },
        },
      ]);
    },

    runScenarioS25FiveRoleDispatchAndLease(
      taskId?: string,
      hostId?: string,
      opts?: { subtaskCount?: number },
    ) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      const existingTasks = tasksByHost.get(targetHostId) ?? [];
      const targetTask =
        (taskId ? existingTasks.find((t) => t.taskId === taskId) : undefined) ?? existingTasks[0];
      if (!targetTask) return;

      const now = Date.now();
      const count = opts?.subtaskCount ?? 3;
      const roles: RoleSessionRuntimeSummary[] = [
        {
          role: 'orchestrator',
          resolvedTriple: { harness: 'claude', modelId: 'claude-opus-4-6', effort: 'high' },
          permissionLevel: 'supervised',
          activeProcess: false,
          waitingWriteLease: false,
          contextUsagePct: 18,
          updatedAtMs: now,
        },
        {
          role: 'designer',
          resolvedTriple: { harness: 'agy', modelId: 'gemini-3.1-pro-preview', effort: 'high' },
          permissionLevel: 'supervised',
          activeProcess: false,
          waitingWriteLease: false,
          contextUsagePct: 12,
          updatedAtMs: now,
        },
        {
          role: 'implementer',
          resolvedTriple: { harness: 'codex', modelId: 'gpt-5.4', effort: 'xhigh' },
          permissionLevel: 'supervised',
          activeProcess: true,
          waitingWriteLease: true,
          contextUsagePct: 41,
          updatedAtMs: now,
        },
        {
          role: 'reviewer',
          resolvedTriple: { harness: 'droid', modelId: 'droid-opus-4-6', effort: 'high' },
          permissionLevel: 'read_only',
          activeProcess: true,
          waitingWriteLease: false,
          contextUsagePct: 24,
          updatedAtMs: now,
        },
        {
          role: 'supervisor',
          resolvedTriple: { harness: 'droid', modelId: 'droid-haiku-4-5', effort: 'low' },
          permissionLevel: 'read_only',
          activeProcess: false,
          waitingWriteLease: false,
          contextUsagePct: 6,
          updatedAtMs: now,
        },
      ];

      const subtasks: SubtaskDispatchSummary[] = [
        {
          subtaskId: 'sub-s25-step-2',
          stepNo: 2,
          role: 'implementer',
          resolvedTriple: { harness: 'codex', modelId: 'gpt-5.4', effort: 'xhigh' },
          leaseKind: 'exclusive_writer',
          status: 'running',
          reworkCount: 1,
          summary: '正在持有单 Worktree 独占写租约实现核心模块（已按 Reviewer 意见返工修复）',
          updatedAtMs: now,
        },
        {
          subtaskId: 'sub-s25-step-3',
          stepNo: 3,
          role: 'implementer',
          resolvedTriple: { harness: 'codex', modelId: 'gpt-5.4', effort: 'xhigh' },
          leaseKind: 'exclusive_writer',
          status: 'dispatched',
          reworkCount: 0,
          summary: '等待单 Worktree 独占写租约释放后自动串行接力…',
          updatedAtMs: now,
        },
        {
          subtaskId: 'sub-s25-step-4',
          stepNo: 4,
          role: 'reviewer',
          resolvedTriple: { harness: 'droid', modelId: 'droid-opus-4-6', effort: 'high' },
          leaseKind: 'shared_reader',
          status: 'running',
          reworkCount: 0,
          summary: '强制只读并行审查中（Claude 主通道额度耗尽已自动切至 Droid 备选）',
          updatedAtMs: now,
        },
      ];
      for (let i = 4; i <= count; i += 1) {
        subtasks.push({
          subtaskId: `sub-s25-bulk-${i}`,
          stepNo: i,
          role: i % 2 === 0 ? 'reviewer' : 'implementer',
          resolvedTriple: { harness: 'codex', modelId: 'gpt-5.4', effort: 'high' },
          leaseKind: i % 2 === 0 ? 'shared_reader' : 'exclusive_writer',
          status: 'completed',
          reworkCount: 0,
          summary: `批量子任务 #${i} 已完成`,
          updatedAtMs: now,
        });
      }

      const topology: TaskTeamTopologySnapshot = {
        templateId: targetTask.teamTopology?.templateId ?? BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID,
        templateName: targetTask.teamTopology?.templateName ?? '旗舰 5 角色团队（内置默认）',
        roles,
        subtasks,
        agentsMdProposals: targetTask.teamTopology?.agentsMdProposals ?? [],
      };

      tasksByHost.set(
        targetHostId,
        existingTasks.map((t) =>
          t.taskId === targetTask.taskId
            ? { ...t, status: 'running', teamTopology: topology, updatedAtMs: now }
            : t,
        ),
      );
      ensureArtifactMap(`${targetHostId}:${targetTask.taskId}`).set(
        '.agents/task/review.md',
        [
          '# Review Findings (reviewer · 强制只读)',
          '',
          '## Summary',
          '',
          'Reviewer 提出 2 项审查修改意见，已自动发回 Implementer 返工（所有敏感凭据已脱敏 [REDACTED]）。',
          '',
          '## Required Changes',
          '',
          '1. 补齐单 Worktree 写租约 FIFO 排队边界测试。',
          '2. 确认 AGENTS.md 同步提案在审批前零落盘写入。',
        ].join('\n'),
      );

      emitEventBatch(targetHostId, [
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: targetTask.projectId,
          taskId: targetTask.taskId,
          sessionId: `sess-${targetTask.taskId}-orchestrator`,
          tsMs: now,
          causalityCmdId: null,
          event: {
            kind: 'team_topology_updated',
            topology,
          },
        },
      ]);
    },

    runScenarioS25ProposeAgentsMdSync(
      taskId?: string,
      hostId?: string,
      opts?: { seedScrollablePrecedingTurns?: boolean; proposalId?: string },
    ) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      const existingTasks = tasksByHost.get(targetHostId) ?? [];
      const targetTask =
        (taskId ? existingTasks.find((t) => t.taskId === taskId) : undefined) ?? existingTasks[0];
      if (!targetTask) return;

      const now = Date.now();
      const proposalId = opts?.proposalId ?? 'amd-s25-v1';
      const batch: EventEnvelope[] = [];
      if (opts?.seedScrollablePrecedingTurns) {
        for (let i = 1; i <= 14; i += 1) {
          batch.push({
            hostId: targetHostId,
            eventSeq: ++doctorEventSeq,
            projectId: targetTask.projectId,
            taskId: targetTask.taskId,
            sessionId: `sess-${targetTask.taskId}-orchestrator`,
            tsMs: now - (20 - i) * 1000,
            causalityCmdId: null,
            event: {
              kind: 'message_completed',
              full_text: `多角色编排日志 #${i}：Implementer 与 Reviewer 按单 Worktree 1 写 N 读租约推进，等待汇总规则沉淀。`,
              tps: 92,
            },
          });
        }
      }

      const proposal: AgentsMdSyncProposalDto = {
        proposalId,
        taskId: targetTask.taskId,
        proposedBy: 'orchestrator',
        rationale:
          '将本次 5 角色团队协作验证通过的单 Worktree 写租约与 Reviewer 强制只读边界沉淀到仓库根 AGENTS.md，供后续会话自动继承。',
        baselineBlake3: 'a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2',
        unifiedDiff: [
          '--- a/AGENTS.md',
          '+++ b/AGENTS.md',
          '@@ -1,3 +1,6 @@',
          ' # Repository Rules',
          ' - Keep cargo test and clippy clean with zero warnings.',
          '+- Enforce single-worktree 1 ExclusiveWriter + N SharedReader lease discipline.',
          '+- Keep Reviewer and Supervisor strictly ReadOnly even on FullAuto tasks.',
          '+- Require human Diff confirmation before mutating repository root AGENTS.md.',
        ].join('\n'),
        proposedContent:
          '# Repository Rules\n- Keep cargo test and clippy clean with zero warnings.\n- Enforce single-worktree 1 ExclusiveWriter + N SharedReader lease discipline.\n- Keep Reviewer and Supervisor strictly ReadOnly even on FullAuto tasks.\n- Require human Diff confirmation before mutating repository root AGENTS.md.\n',
        status: 'pending_approval',
        decidedBy: null,
        createdAtMs: now,
      };

      tasksByHost.set(
        targetHostId,
        existingTasks.map((t) => {
          if (t.taskId !== targetTask.taskId || !t.teamTopology) return t;
          const rest = t.teamTopology.agentsMdProposals.filter(
            (p) => p.proposalId !== proposal.proposalId,
          );
          return {
            ...t,
            teamTopology: {
              ...t.teamTopology,
              agentsMdProposals: [...rest, proposal],
            },
            updatedAtMs: now,
          };
        }),
      );

      batch.push({
        hostId: targetHostId,
        eventSeq: ++doctorEventSeq,
        projectId: targetTask.projectId,
        taskId: targetTask.taskId,
        sessionId: `sess-${targetTask.taskId}-orchestrator`,
        tsMs: now,
        causalityCmdId: null,
        event: {
          kind: 'agents_md_sync_proposed',
          proposal,
        },
      });
      emitEventBatch(targetHostId, batch);
    },

    runScenarioS25RemoteIphoneApproveAgentsMd(
      proposalId?: string,
      taskId?: string,
      hostId?: string,
    ) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      const existingTasks = tasksByHost.get(targetHostId) ?? [];
      const targetTask =
        (taskId ? existingTasks.find((t) => t.taskId === taskId) : undefined) ?? existingTasks[0];
      if (!targetTask) return;
      const resolvedId =
        proposalId ?? targetTask.teamTopology?.agentsMdProposals[0]?.proposalId ?? 'amd-s25-v1';
      const now = Date.now();
      tasksByHost.set(
        targetHostId,
        existingTasks.map((t) => {
          if (t.taskId !== targetTask.taskId || !t.teamTopology) return t;
          return {
            ...t,
            teamTopology: {
              ...t.teamTopology,
              agentsMdProposals: t.teamTopology.agentsMdProposals.map((p) =>
                p.proposalId === resolvedId
                  ? { ...p, status: 'approved', decidedBy: 'iPhone 16 Pro' }
                  : p,
              ),
            },
            updatedAtMs: now,
          };
        }),
      );
      emitEventBatch(targetHostId, [
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: targetTask.projectId,
          taskId: targetTask.taskId,
          sessionId: `sess-${targetTask.taskId}-orchestrator`,
          tsMs: now,
          causalityCmdId: null,
          event: {
            kind: 'agents_md_sync_decided',
            proposal_id: resolvedId,
            approved: true,
            decided_by: 'iPhone 16 Pro',
          },
        },
      ]);
    },

    setSupervisorTriggerLatencyMs(ms: number) {
      supervisorTriggerLatencyMs = Math.max(0, ms);
    },

    setFailNextSupervisorTrigger(code: AppError['code'] | null) {
      failNextSupervisorTrigger = code;
    },

    setEscalationResolveLatencyMs(ms: number) {
      escalationResolveLatencyMs = Math.max(0, ms);
    },

    setFailNextEscalationResolve(code: AppError['code'] | null) {
      failNextEscalationResolve = code;
    },

    runScenarioS26ThreeTriggersAndQuotaThrottle(
      taskId?: string,
      hostId?: string,
      opts?: { noteCount?: number; sharedQuotaThrottled?: boolean },
    ) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      const existingTasks = tasksByHost.get(targetHostId) ?? [];
      const targetTask =
        (taskId ? existingTasks.find((t) => t.taskId === taskId) : undefined) ?? existingTasks[0];
      if (!targetTask) return;

      const now = Date.now();
      const throttled = opts?.sharedQuotaThrottled ?? true;
      const noteCount = opts?.noteCount ?? 3;
      const notes: SupervisorNoteEntry[] = [];
      const triggers: Array<'event' | 'periodic15m' | 'stall20m'> = [
        'event',
        'periodic15m',
        'event',
      ];
      for (let i = 0; i < noteCount; i += 1) {
        notes.push({
          noteId: `sn-s26-${i + 1}`,
          trigger: triggers[i % triggers.length]!,
          summary:
            i === 0
              ? '子任务完成后完成只读核查：测试日志正常，无写租约冲突，监督子进程已归零。'
              : `第 ${i + 1} 轮无状态增量巡检：事件水位正常推进，空闲 0 驻留进程。`,
          escalated: false,
          createdAtMs: now - (noteCount - i) * 60_000,
        });
      }

      const supervisorSnap: SupervisorStatusSnapshot = {
        activeFlight: false,
        zeroResidentProcess: true,
        lastInspectedEventSeq: 142,
        lastWakeupAtMs: now - 30_000,
        nextPeriodicCheckAtMs: now + (throttled ? 45 : 15) * 60 * 1000,
        stallDeadlineAtMs: now + 20 * 60 * 1000,
        sharedQuotaThrottled: throttled,
        coalescedPendingTriggers: 0,
        activeEscalation: null,
        recentNotes: notes,
      };

      const baseTopo = targetTask.teamTopology ?? {
        templateId: BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID,
        templateName: '旗舰 5 角色团队',
        roles: [
          {
            role: 'orchestrator' as const,
            resolvedTriple: { harness: 'claude' as const, modelId: 'claude-opus-5-5', effort: 'high' as const },
            permissionLevel: 'supervised' as const,
            activeProcess: false,
            waitingWriteLease: false,
            contextUsagePct: 16,
            updatedAtMs: now,
          },
          {
            role: 'implementer' as const,
            resolvedTriple: { harness: 'claude' as const, modelId: 'claude-sonnet-4-6', effort: 'high' as const },
            permissionLevel: 'supervised' as const,
            activeProcess: true,
            waitingWriteLease: false,
            contextUsagePct: 38,
            updatedAtMs: now,
          },
          {
            role: 'supervisor' as const,
            resolvedTriple: {
              harness: 'claude' as const,
              modelId: 'claude-sonnet-4-6',
              effort: throttled ? ('low' as const) : ('medium' as const),
            },
            permissionLevel: 'read_only' as const,
            activeProcess: false,
            waitingWriteLease: false,
            contextUsagePct: 9,
            updatedAtMs: now,
          },
        ],
        subtasks: [],
        agentsMdProposals: [],
      };
      const nextTopo: TaskTeamTopologySnapshot = {
        ...baseTopo,
        supervisor: supervisorSnap,
      };
      tasksByHost.set(
        targetHostId,
        existingTasks.map((t) =>
          t.taskId === targetTask.taskId ? { ...t, teamTopology: nextTopo, updatedAtMs: now } : t,
        ),
      );
      emitEventBatch(targetHostId, [
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: targetTask.projectId,
          taskId: targetTask.taskId,
          sessionId: `sess-${targetTask.taskId}-supervisor`,
          tsMs: now,
          causalityCmdId: null,
          event: {
            kind: 'supervisor_noted',
            trigger: 'periodic15m',
            note: notes[notes.length - 1]?.summary ?? '无状态只读巡检完成。',
            escalated: false,
          },
        },
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: targetTask.projectId,
          taskId: targetTask.taskId,
          sessionId: `sess-${targetTask.taskId}-supervisor`,
          tsMs: now,
          causalityCmdId: null,
          event: {
            kind: 'team_topology_updated',
            topology: nextTopo,
          },
        },
      ]);
    },

    runScenarioS26SingleFlightCoalesceAndStallEscalation(
      taskId?: string,
      hostId?: string,
      opts?: { seedScrollableTurns?: boolean; escalationId?: string; coalescedPending?: number },
    ) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      const existingTasks = tasksByHost.get(targetHostId) ?? [];
      const targetTask =
        (taskId ? existingTasks.find((t) => t.taskId === taskId) : undefined) ?? existingTasks[0];
      if (!targetTask) return;

      const now = Date.now();
      const escalationId = opts?.escalationId ?? 'esc-s26-stall-1';
      const batch: EventEnvelope[] = [];
      if (opts?.seedScrollableTurns) {
        for (let i = 1; i <= 14; i += 1) {
          batch.push({
            hostId: targetHostId,
            eventSeq: ++doctorEventSeq,
            projectId: targetTask.projectId,
            taskId: targetTask.taskId,
            sessionId: `sess-${targetTask.taskId}-implementer`,
            tsMs: now - (20 - i) * 1000,
            causalityCmdId: null,
            event: {
              kind: 'message_completed',
              full_text: `任务执行流 #${i}：正在编译工作区依赖并等待只读监督者校验构建进展。`,
              tps: 88,
            },
          });
        }
      }

      const esc: SupervisorEscalationDto = {
        escalationId,
        taskId: targetTask.taskId,
        raisedBy: 'supervisor',
        trigger: 'stall20m',
        severity: 'critical',
        summary: '检测到构建持续卡在依赖锁，建议暂停并切换执行器',
        suggestedAction: '清理 Cargo 锁文件并切换备用执行器继续编译',
        acknowledged: false,
        createdAtMs: now,
      };
      const prevSup = targetTask.teamTopology?.supervisor;
      const coalesced = opts?.coalescedPending ?? 2;
      const nextSup: SupervisorStatusSnapshot = {
        activeFlight: false,
        zeroResidentProcess: true,
        lastInspectedEventSeq: Math.max(prevSup?.lastInspectedEventSeq ?? 0, 158),
        lastWakeupAtMs: now,
        nextPeriodicCheckAtMs: now + 45 * 60 * 1000,
        stallDeadlineAtMs: now + 20 * 60 * 1000,
        sharedQuotaThrottled: prevSup?.sharedQuotaThrottled ?? true,
        coalescedPendingTriggers: coalesced,
        activeEscalation: esc,
        recentNotes: [
          ...(prevSup?.recentNotes ?? []),
          {
            noteId: `sn-${escalationId}`,
            trigger: 'stall20m' as const,
            summary: esc.summary,
            escalated: true,
            createdAtMs: now,
          },
        ].slice(-200),
      };
      const baseTopo = targetTask.teamTopology ?? {
        templateId: BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID,
        templateName: '旗舰 5 角色团队',
        roles: [
          {
            role: 'supervisor' as const,
            resolvedTriple: { harness: 'claude' as const, modelId: 'claude-sonnet-4-6', effort: 'low' as const },
            permissionLevel: 'read_only' as const,
            activeProcess: false,
            waitingWriteLease: false,
            contextUsagePct: 11,
            updatedAtMs: now,
          },
        ],
        subtasks: [],
        agentsMdProposals: [],
      };
      const nextTopo: TaskTeamTopologySnapshot = {
        ...baseTopo,
        supervisor: nextSup,
      };

      tasksByHost.set(
        targetHostId,
        existingTasks.map((t) =>
          t.taskId === targetTask.taskId
            ? { ...t, status: 'running', teamTopology: nextTopo, updatedAtMs: now }
            : t,
        ),
      );
      batch.push(
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: targetTask.projectId,
          taskId: targetTask.taskId,
          sessionId: `sess-${targetTask.taskId}-supervisor`,
          tsMs: now,
          causalityCmdId: null,
          event: {
            kind: 'supervisor_noted',
            trigger: 'stall20m',
            note: esc.summary,
            escalated: true,
            escalation: esc,
          },
        },
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: targetTask.projectId,
          taskId: targetTask.taskId,
          sessionId: `sess-${targetTask.taskId}-supervisor`,
          tsMs: now,
          causalityCmdId: null,
          event: {
            kind: 'team_topology_updated',
            topology: nextTopo,
          },
        },
      );
      emitEventBatch(targetHostId, batch);
    },

    runScenarioS26EmitNormalNote(note: string, taskId?: string, hostId?: string) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      const existingTasks = tasksByHost.get(targetHostId) ?? [];
      const targetTask =
        (taskId ? existingTasks.find((t) => t.taskId === taskId) : undefined) ?? existingTasks[0];
      if (!targetTask) return;
      const now = Date.now();
      emitEventBatch(targetHostId, [
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: targetTask.projectId,
          taskId: targetTask.taskId,
          sessionId: `sess-${targetTask.taskId}-supervisor`,
          tsMs: now,
          causalityCmdId: null,
          event: {
            kind: 'supervisor_noted',
            trigger: 'event',
            note,
            escalated: false,
          },
        },
      ]);
    },

    runScenarioS26RemoteResolveEscalation(
      escalationId?: string,
      opts?: { pauseTask?: boolean },
      taskId?: string,
      hostId?: string,
    ) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      const existingTasks = tasksByHost.get(targetHostId) ?? [];
      const targetTask =
        (taskId ? existingTasks.find((t) => t.taskId === taskId) : undefined) ?? existingTasks[0];
      if (!targetTask || !targetTask.teamTopology?.supervisor) return;
      const prevSup = targetTask.teamTopology.supervisor;
      const targetEscId = escalationId ?? prevSup.activeEscalation?.escalationId;
      if (!targetEscId || prevSup.activeEscalation?.escalationId !== targetEscId) return;
      const now = Date.now();
      const nextTopo: TaskTeamTopologySnapshot = {
        ...targetTask.teamTopology,
        supervisor: {
          ...prevSup,
          activeEscalation: {
            ...prevSup.activeEscalation,
            acknowledged: true,
          },
        },
      };
      const pause = Boolean(opts?.pauseTask);
      tasksByHost.set(
        targetHostId,
        existingTasks.map((t) =>
          t.taskId === targetTask.taskId
            ? {
                ...t,
                status: pause ? 'paused_standby' : t.status,
                teamTopology: nextTopo,
                updatedAtMs: now,
              }
            : t,
        ),
      );
      const batch: EventEnvelope[] = [
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: targetTask.projectId,
          taskId: targetTask.taskId,
          sessionId: `sess-${targetTask.taskId}-supervisor`,
          tsMs: now,
          causalityCmdId: null,
          event: {
            kind: 'team_topology_updated',
            topology: nextTopo,
          },
        },
      ];
      if (pause) {
        batch.push({
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: targetTask.projectId,
          taskId: targetTask.taskId,
          sessionId: null,
          tsMs: now + 1,
          causalityCmdId: null,
          event: {
            kind: 'task_status_changed',
            status: 'paused_standby',
            reason: 'iPhone 16 Pro 已暂停任务等待人工介入',
          },
        });
      }
      emitEventBatch(targetHostId, batch);
    },

    setDesignGenerateLatencyMs(ms: number) {
      designGenerateLatencyMs = Math.max(0, ms);
    },

    setFailNextDesignGenerate(code: AppError['code'] | null) {
      failNextDesignGenerate = code;
    },

    setDesignAdoptLatencyMs(ms: number) {
      designAdoptLatencyMs = Math.max(0, ms);
    },

    setFailNextDesignAdopt(code: AppError['code'] | null) {
      failNextDesignAdopt = code;
    },

    seedManyDesignAssets(count: number, taskId?: string, hostId?: string) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      const existingTasks = tasksByHost.get(targetHostId) ?? [];
      const targetTask =
        (taskId ? existingTasks.find((t) => t.taskId === taskId) : undefined) ?? existingTasks[0];
      if (!targetTask) return;
      const now = Date.now();
      const list: TaskAssetSummary[] = [];
      for (let i = 0; i < count; i += 1) {
        const hash = `b270${i.toString(16).padStart(4, '0')}a1c3e5f7091b2d4f6a8c0e2a4c6e8091b3d5f7a9c1e30527496b8d0f`;
        const relPath = `.agents/task/assets/${hash}.png`;
        fixtureAssetUrls.set(
          `${targetHostId}:${hash}`,
          buildStudioDesignSvgUrl(`批量设计稿 #${i + 1}`, 'VirtualList 虚拟列表压测验证', '#5E6AD2'),
        );
        list.push({
          taskId: targetTask.taskId,
          blake3Hex: hash,
          kind: 'design_mockup',
          mime: 'image/png',
          relPath,
          byteLen: 120_000 + i * 512,
          width: 1440,
          height: 900,
          role: 'designer',
          state: i === 0 ? 'adopted' : 'pending',
          prompt: `批量多模态设计方案 #${i + 1}`,
          createdAtMs: now - i * 1000,
        });
      }
      taskAssetsByScope.set(`${targetHostId}:${targetTask.taskId}`, list);
    },

    runScenarioS27Gas03FiveRoleCodexImageAdoptAgyPr(
      taskId?: string,
      hostId?: string,
      opts?: { seedScrollableTurns?: boolean },
    ) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      const existingTasks = tasksByHost.get(targetHostId) ?? [];
      const targetTask =
        (taskId ? existingTasks.find((t) => t.taskId === taskId) : undefined) ?? existingTasks[0];
      if (!targetTask) return;
      const now = Date.now();
      const hash1 = 'a9c4e7b201f6835d2a9e4c7018b3f56a9d2e4c8017b5f3a6d9c2e80417a5b3f6';
      const hash2 = 'f28b51d9e407a36c8f12b4e905d7a3c618e2f4b907d5a1c836e4b2f097a5c1d8';
      const rel1 = `.agents/task/assets/${hash1}.png`;
      const rel2 = `.agents/task/assets/${hash2}.png`;

      fixtureAssetUrls.set(
        `${targetHostId}:${hash1}`,
        buildStudioDesignSvgUrl(
          'GAS-03 暗色双栏控制中心（主方案）',
          'Designer 经 Codex 订阅零 Key 生成 · 1440×900',
          '#5E6AD2',
          1440,
          900,
        ),
      );
      fixtureAssetUrls.set(
        `${targetHostId}:${hash2}`,
        buildStudioDesignSvgUrl(
          'GAS-03 移动端紧凑单列方案（备选）',
          'Orchestrator 补充布局稿 · 1440×900',
          '#10B981',
          1440,
          900,
        ),
      );

      const asset1: TaskAssetSummary = {
        taskId: targetTask.taskId,
        blake3Hex: hash1,
        kind: 'design_mockup',
        mime: 'image/png',
        relPath: rel1,
        byteLen: 162_840,
        width: 1440,
        height: 900,
        role: 'designer',
        state: 'pending',
        prompt: '极简线性工坊风深色双栏控制台界面，右栏集成设计稿对比与一键采用栏',
        createdAtMs: now - 10_000,
      };
      const asset2: TaskAssetSummary = {
        taskId: targetTask.taskId,
        blake3Hex: hash2,
        kind: 'design_mockup',
        mime: 'image/png',
        relPath: rel2,
        byteLen: 141_200,
        width: 1440,
        height: 900,
        role: 'orchestrator',
        state: 'adopted',
        prompt: '移动端 390px 自适应卡片流与 48px 拇指热区采用栏设计稿',
        createdAtMs: now - 40_000,
      };
      upsertFixtureTaskAsset(targetHostId, targetTask.taskId, asset2);
      upsertFixtureTaskAsset(targetHostId, targetTask.taskId, asset1);

      const batch: EventEnvelope[] = [];
      if (opts?.seedScrollableTurns) {
        for (let i = 1; i <= 14; i += 1) {
          batch.push({
            hostId: targetHostId,
            eventSeq: ++doctorEventSeq,
            projectId: targetTask.projectId,
            taskId: targetTask.taskId,
            sessionId: `sess-${targetTask.taskId}-implementer`,
            tsMs: now - (30 - i) * 1000,
            causalityCmdId: null,
            event: {
              kind: 'message_completed',
              full_text: `GAS-03 协作流 #${i}：5 角色团队已批准 4 步 DAG，等待用户审阅采用设计稿后由 AGY 读图还原。`,
              tps: 92,
            },
          });
        }
      }
      batch.push(
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: targetTask.projectId,
          taskId: targetTask.taskId,
          sessionId: `sess-${targetTask.taskId}-orchestrator`,
          tsMs: now - 40_000,
          causalityCmdId: null,
          event: {
            kind: 'asset_produced',
            blake3_hex: asset2.blake3Hex,
            role: asset2.role,
            mime: asset2.mime,
            rel_path: asset2.relPath,
            byte_len: asset2.byteLen,
            width: asset2.width,
            height: asset2.height,
            state: asset2.state,
            prompt: asset2.prompt,
          },
        },
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: targetTask.projectId,
          taskId: targetTask.taskId,
          sessionId: `sess-${targetTask.taskId}-designer`,
          tsMs: now - 10_000,
          causalityCmdId: null,
          event: {
            kind: 'asset_produced',
            blake3_hex: asset1.blake3Hex,
            role: asset1.role,
            mime: asset1.mime,
            rel_path: asset1.relPath,
            byte_len: asset1.byteLen,
            width: asset1.width,
            height: asset1.height,
            state: asset1.state,
            prompt: asset1.prompt,
          },
        },
      );
      emitEventBatch(targetHostId, batch);
    },

    runScenarioS27CodexUnavailableFallbackLocalMockup(_taskId?: string, _hostId?: string) {
      failNextDesignGenerate = 'HARNESS_AUTH_EXPIRED';
    },

    runScenarioS27DualDeviceAdoptRace(
      blake3Hex?: string,
      adopt = true,
      taskId?: string,
      hostId?: string,
    ) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      const existingTasks = tasksByHost.get(targetHostId) ?? [];
      const targetTask =
        (taskId ? existingTasks.find((t) => t.taskId === taskId) : undefined) ?? existingTasks[0];
      if (!targetTask) return;
      const scope = `${targetHostId}:${targetTask.taskId}`;
      const list = taskAssetsByScope.get(scope) ?? [];
      const target = blake3Hex
        ? list.find((a) => a.blake3Hex === blake3Hex)
        : list.find((a) => a.state === 'pending') ?? list[0];
      if (!target) return;
      const nextState = adopt ? ('adopted' as const) : ('rejected' as const);
      const now = Date.now();
      const updated: TaskAssetSummary = { ...target, state: nextState };
      upsertFixtureTaskAsset(targetHostId, targetTask.taskId, updated);
      emitEventBatch(targetHostId, [
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: targetTask.projectId,
          taskId: targetTask.taskId,
          sessionId: `sess-${targetTask.taskId}-designer`,
          tsMs: now,
          causalityCmdId: null,
          event: {
            kind: 'asset_produced',
            blake3_hex: updated.blake3Hex,
            role: updated.role,
            mime: updated.mime,
            rel_path: updated.relPath,
            byte_len: updated.byteLen,
            width: updated.width,
            height: updated.height,
            state: nextState,
            prompt: updated.prompt,
          },
        },
      ]);
    },

    setCronSaveLatencyMs(ms: number) {
      cronSaveLatencyMs = Math.max(0, ms);
    },

    setFailNextCronCommand(code: AppError['code'] | null) {
      failNextCronCommand = code;
    },

    seedManyCronJobs(count: number, hostId?: string) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      const projects = projectsByHost.get(targetHostId) ?? [];
      const projectId = projects[0]?.projectId ?? 'proj-default';
      const now = Date.now();
      const jobs: CronJobSummary[] = [];
      for (let i = 1; i <= count; i += 1) {
        const expr = `${i % 60} ${(8 + Math.floor(i / 60)) % 24} * * 1-5`;
        jobs.push({
          cronId: `cron-bulk-${String(i).padStart(3, '0')}`,
          projectId,
          scheduleExpr: expr,
          runAtMs: null,
          missedPolicy: i % 3 === 0 ? 'skip' : 'queue',
          maxRuns: 30,
          runCount: i % 5,
          enabled: i % 4 !== 0,
          payload: {
            title: `本地批量巡检任务 #${String(i).padStart(3, '0')}`,
            prompt: `执行第 ${i} 号仓库健康检查与测试报告`,
            workMode: 'worktree',
            triple: null,
            permissionLevel: 'supervised',
            teamTemplateId: null,
            graceWindowMs: null,
            recentRuns: [],
          },
          lastFiredAtMs: now - i * 60_000,
          nextFireAtMs: i % 4 !== 0 ? now + i * 300_000 : null,
        });
      }
      const sorted = sortCronJobsForDisplay(jobs);
      cronJobsByHost.set(targetHostId, sorted);
      emitEventBatch(targetHostId, [
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId,
          taskId: null,
          sessionId: null,
          tsMs: now,
          causalityCmdId: null,
          event: { kind: 'cron_jobs_updated', jobs: sorted },
        },
      ]);
    },

    simulateRemoteCronJobMutated(
      cronId: string,
      action: 'updated' | 'deleted',
      hostId?: string,
    ) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      const list = cronJobsByHost.get(targetHostId) ?? [];
      const now = Date.now();
      const nextJobs =
        action === 'deleted'
          ? list.filter((j) => j.cronId !== cronId)
          : list.map((j) =>
              j.cronId === cronId
                ? {
                    ...j,
                    payload: {
                      ...j.payload,
                      title: `${j.payload.title}（iPhone 远端已更新）`,
                    },
                  }
                : j,
            );
      cronJobsByHost.set(targetHostId, nextJobs);
      emitEventBatch(targetHostId, [
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: null,
          taskId: null,
          sessionId: null,
          tsMs: now,
          causalityCmdId: null,
          event: { kind: 'cron_jobs_updated', jobs: nextJobs },
        },
      ]);
    },

    runScenarioS28CronCrudPreviewAndManualTrial(hostId?: string) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      cronJobsByHost.set(targetHostId, []);
      emitEventBatch(targetHostId, [
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: null,
          taskId: null,
          sessionId: null,
          tsMs: Date.now(),
          causalityCmdId: null,
          event: { kind: 'cron_jobs_updated', jobs: [] },
        },
      ]);
    },

    runScenarioS28MissedWindowCoalesceZeroAvalanche(opts?: {
      sleepHours?: number;
      hostId?: string;
    }) {
      const targetHostId = opts?.hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      const sleepHours = Math.max(2, opts?.sleepHours ?? 24);
      const projects = projectsByHost.get(targetHostId) ?? [];
      const project = projects[0];
      if (!project) return;
      const settings =
        settingsByHost.get(targetHostId) ?? makeDefaultEffectiveSettings(targetHostId);
      const now = Date.now();
      const nextHourMs = now - (now % 3_600_000) + 3_600_000;

      const coalescedTaskId = `task-cron-coalesced-${cronSeqCounter++}`;
      const runOnceTaskId = `task-cron-runonce-${cronSeqCounter++}`;
      const coalescedTask: TaskDetail = {
        hostId: targetHostId,
        taskId: coalescedTaskId,
        projectId: project.projectId,
        title: '每小时构建巡检（开机合并补偿）',
        workMode: 'worktree',
        status: 'under_review',
        lastTurnSeq: 1,
        permissionLevel: 'supervised',
        defaultTriple: settings.defaultTriple,
        channelId: 'default',
        disposalPolicy: settings.disposalPolicy,
        branchName: `cc/cron-coalesced-${sleepHours}h`,
        baseBranch: project.defaultBranch,
        worktreePath: `/Users/dev/.cc-agent-rs/worktrees/${project.projectId}/${coalescedTaskId}`,
        pendingApprovalCount: 0,
        sessionTrustRules: [],
        createdAtMs: now - 5_000,
        updatedAtMs: now - 1_000,
      };
      const runOnceTask: TaskDetail = {
        ...coalescedTask,
        taskId: runOnceTaskId,
        title: '一次性版本发布核对（容忍期内补跑）',
        branchName: 'cc/cron-runonce-grace',
        worktreePath: `/Users/dev/.cc-agent-rs/worktrees/${project.projectId}/${runOnceTaskId}`,
      };
      const prevTasks = tasksByHost.get(targetHostId) ?? [];
      tasksByHost.set(targetHostId, [coalescedTask, runOnceTask, ...prevTasks]);

      const coalescedRun: CronRunRecord = {
        runId: `cron-run-coalesced-${cronSeqCounter++}`,
        cronId: 'cron-hourly-queue',
        taskId: coalescedTaskId,
        triggerKind: 'missed_coalesced',
        coalescedMissedCount: sleepHours,
        firedAtMs: now - 5_000,
      };
      const runOnceRun: CronRunRecord = {
        runId: `cron-run-once-${cronSeqCounter++}`,
        cronId: 'cron-once-grace',
        taskId: runOnceTaskId,
        triggerKind: 'missed_coalesced',
        coalescedMissedCount: 1,
        firedAtMs: now - 4_000,
      };

      const seededJobs: CronJobSummary[] = sortCronJobsForDisplay([
        {
          cronId: 'cron-hourly-queue',
          projectId: project.projectId,
          scheduleExpr: '0 * * * *',
          runAtMs: null,
          missedPolicy: 'queue',
          maxRuns: 30,
          runCount: 1,
          enabled: true,
          payload: {
            title: '每小时构建健康巡检',
            prompt: '运行 cargo test 并汇总健康报告',
            workMode: 'worktree',
            triple: settings.defaultTriple,
            permissionLevel: 'supervised',
            teamTemplateId: null,
            graceWindowMs: null,
            recentRuns: [coalescedRun],
          },
          lastFiredAtMs: now - 5_000,
          nextFireAtMs: nextHourMs,
        },
        {
          cronId: 'cron-hourly-skip',
          projectId: project.projectId,
          scheduleExpr: '0 * * * *',
          runAtMs: null,
          missedPolicy: 'skip',
          maxRuns: null,
          runCount: 0,
          enabled: true,
          payload: {
            title: '每小时过期跳过日志采样',
            prompt: '采集当前工作区增量状态',
            workMode: 'worktree',
            triple: settings.defaultTriple,
            permissionLevel: 'read_only',
            teamTemplateId: null,
            graceWindowMs: null,
            recentRuns: [],
          },
          lastFiredAtMs: null,
          nextFireAtMs: nextHourMs,
        },
        {
          cronId: 'cron-once-grace',
          projectId: project.projectId,
          scheduleExpr: null,
          runAtMs: now - 2 * 3_600_000,
          missedPolicy: 'run_once',
          maxRuns: 1,
          runCount: 1,
          enabled: false,
          payload: {
            title: '一次性发版检查清单',
            prompt: '核对 CHANGELOG 与版本号一致性',
            workMode: 'worktree',
            triple: settings.defaultTriple,
            permissionLevel: 'supervised',
            teamTemplateId: null,
            graceWindowMs: CRON_DEFAULT_RUN_ONCE_GRACE_MS,
            recentRuns: [runOnceRun],
          },
          lastFiredAtMs: now - 4_000,
          nextFireAtMs: null,
        },
      ]);

      cronJobsByHost.set(targetHostId, seededJobs);
      emitEventBatch(targetHostId, [
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: project.projectId,
          taskId: coalescedTask.taskId,
          sessionId: null,
          tsMs: now - 5_000,
          causalityCmdId: null,
          event: { kind: 'task_created', task: coalescedTask },
        },
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: project.projectId,
          taskId: runOnceTask.taskId,
          sessionId: null,
          tsMs: now - 4_000,
          causalityCmdId: null,
          event: { kind: 'task_created', task: runOnceTask },
        },
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: project.projectId,
          taskId: coalescedTask.taskId,
          sessionId: null,
          tsMs: now - 3_000,
          causalityCmdId: null,
          event: { kind: 'cron_job_fired', cron_id: 'cron-hourly-queue', run: coalescedRun },
        },
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: project.projectId,
          taskId: null,
          sessionId: null,
          tsMs: now,
          causalityCmdId: null,
          event: { kind: 'cron_jobs_updated', jobs: seededJobs },
        },
      ]);
    },

    runScenarioS28M3MilestoneExitAudit(hostId?: string, taskId?: string) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      controller.runScenarioS28MissedWindowCoalesceZeroAvalanche({
        sleepHours: 24,
        hostId: targetHostId,
      });
      const existingTasks = tasksByHost.get(targetHostId) ?? [];
      const targetTaskId = taskId ?? existingTasks[0]?.taskId;
      if (targetTaskId) {
        controller.runScenarioS23Gas01Cycle(targetTaskId, targetHostId);
        controller.runScenarioS24SubmitPlan4StepDag(targetTaskId, targetHostId, {
          seedScrollablePrecedingTurns: false,
        });
        controller.runScenarioS25FiveRoleDispatchAndLease(targetTaskId, targetHostId);
        controller.runScenarioS26ThreeTriggersAndQuotaThrottle(targetTaskId, targetHostId);
        controller.runScenarioS27Gas03FiveRoleCodexImageAdoptAgyPr(targetTaskId, targetHostId, {
          seedScrollableTurns: false,
        });
      }
    },

    setHostOfflineForHost(hostId: string, offline: boolean) {
      const target = hosts.find((h) => h.hostId === hostId);
      const alias = target?.alias ?? (hostId === WIN11_HOST_ID ? 'Win11-Workstation' : DEFAULT_HOST_ALIAS);
      const osKind = target?.osKind ?? (hostId === WIN11_HOST_ID ? 'windows' : 'macos');
      ensureHostPresent(hostId, alias, osKind);
      const prev = snapshotsByHost.get(hostId) ?? makeHealthySnapshot(hostId, alias);
      if (offline) {
        putSnapshot({
          ...prev,
          phase: 'offline',
          routeTier: 'offline',
          rttUs: null,
          relayReachable: true,
          statusError: null,
        });
      } else {
        const tier = hostId === WIN11_HOST_ID ? 'tier2_p2p_quic' : 'tier0_ipc';
        const rttUs = hostId === WIN11_HOST_ID ? 18_000 : 100;
        putSnapshot({
          ...prev,
          phase: 'ready',
          routeTier: tier,
          rttUs,
          relayReachable: true,
          statusError: null,
        });
      }
    },

    setInboxDecisionLatencyMs(ms: number) {
      inboxDecisionLatencyMs = Math.max(0, ms);
    },

    setFailNextInboxCommand(code: AppError['code'] | null) {
      failNextInboxCommand = code;
    },

    simulateRemoteInboxItemResolved(itemId: string, decidedBy = 'MacBook-Pro-M4') {
      const now = Date.now();
      for (const host of hosts) {
        const hid = host.hostId;
        const approvals = pendingApprovalsByHost.get(hid) ?? [];
        const matchAppr = approvals.find((a) => `${hid}:approval:${a.approvalId}` === itemId);
        if (matchAppr) {
          const owningTask = (tasksByHost.get(hid) ?? []).find(
            (t) => t.taskId === matchAppr.taskId,
          );
          emitEventBatch(hid, [
            {
              hostId: hid,
              eventSeq: ++doctorEventSeq,
              projectId: owningTask?.projectId ?? null,
              taskId: matchAppr.taskId,
              sessionId: matchAppr.sessionId || null,
              tsMs: now,
              causalityCmdId: null,
              event: {
                kind: 'approval_resolved',
                approval_id: matchAppr.approvalId,
                decision: 'allow_once',
                decided_by: decidedBy,
                updated_input_json: null,
              },
            },
          ]);
          return;
        }
        const hostTasks = tasksByHost.get(hid) ?? [];
        for (const task of hostTasks) {
          if (task.activePlan && `${hid}:plan:${task.activePlan.planId}` === itemId) {
            const planId = task.activePlan.planId;
            tasksByHost.set(
              hid,
              hostTasks.map((t) =>
                t.taskId === task.taskId && t.activePlan
                  ? {
                      ...t,
                      status: 'running',
                      activePlan: {
                        ...t.activePlan,
                        status: 'approved',
                        decidedBy,
                        decidedAtMs: now,
                      },
                      updatedAtMs: now,
                    }
                  : t,
              ),
            );
            emitEventBatch(hid, [
              {
                hostId: hid,
                eventSeq: ++doctorEventSeq,
                projectId: task.projectId,
                taskId: task.taskId,
                sessionId: null,
                tsMs: now,
                causalityCmdId: null,
                event: {
                  kind: 'plan_decided',
                  plan_id: planId,
                  approved: true,
                  feedback: null,
                  decided_by: decidedBy,
                },
              },
            ]);
            return;
          }
          const esc = task.teamTopology?.supervisor?.activeEscalation;
          if (esc && `${hid}:escalation:${esc.escalationId}` === itemId && task.teamTopology?.supervisor) {
            const nextTopology: TaskTeamTopologySnapshot = {
              ...task.teamTopology,
              supervisor: {
                ...task.teamTopology.supervisor,
                activeEscalation: { ...esc, acknowledged: true },
              },
            };
            tasksByHost.set(
              hid,
              hostTasks.map((t) =>
                t.taskId === task.taskId ? { ...t, teamTopology: nextTopology, updatedAtMs: now } : t,
              ),
            );
            emitEventBatch(hid, [
              {
                hostId: hid,
                eventSeq: ++doctorEventSeq,
                projectId: task.projectId,
                taskId: task.taskId,
                sessionId: null,
                tsMs: now,
                causalityCmdId: null,
                event: { kind: 'team_topology_updated', topology: nextTopology },
              },
            ]);
            return;
          }
        }
      }
    },

    seedManyInboxItems(count: number, hostId?: string) {
      const targetHostId = hostId ?? hosts[0]?.hostId ?? DEFAULT_HOST_ID;
      ensureHostPresent(
        targetHostId,
        targetHostId === WIN11_HOST_ID ? 'Win11-Workstation' : DEFAULT_HOST_ALIAS,
        targetHostId === WIN11_HOST_ID ? 'windows' : 'macos',
      );
      const hostProjects = projectsByHost.get(targetHostId) ?? [];
      const projectId = hostProjects[0]?.projectId ?? 'proj-s29-mac';
      const hostTasks = tasksByHost.get(targetHostId) ?? [];
      const taskId = hostTasks[0]?.taskId ?? 'task-s29-mac-01';
      const now = Date.now();
      const batch: EventEnvelope[] = [];
      for (let i = 0; i < count; i += 1) {
        const apprId = `appr-bulk-${inboxSeqCounter++}`;
        fixtureOwnedApprovalIds.add(apprId);
        batch.push({
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId,
          taskId,
          sessionId: `sess-${taskId}`,
          tsMs: now - (count - i) * 15_000,
          causalityCmdId: null,
          event: {
            kind: 'approval_requested',
            approval_id: apprId,
            risk: i % 5 === 0 ? 'high' : 'medium',
            tool_name: 'Bash',
            input_json: JSON.stringify({ command: `cargo test --package cc-engine test_case_${i + 1}` }),
            supports_updated_input: true,
            session_trust_prefix: 'cargo test',
            hibernated: false,
          },
        });
      }
      emitEventBatch(targetHostId, batch);
    },

    runScenarioS29DualHostPoolZeroSplitBrain(opts?: { win11Offline?: boolean }) {
      const now = Date.now();
      ensureHostPresent(WIN11_HOST_ID, 'Win11-Workstation', 'windows');
      ensureHostPresent(DEFAULT_HOST_ID, DEFAULT_HOST_ALIAS, 'macos');

      const macSnap = makeHealthySnapshot(DEFAULT_HOST_ID, DEFAULT_HOST_ALIAS, 'tier0_ipc', 100);
      putSnapshot(macSnap);
      const winSnap = makeHealthySnapshot(
        WIN11_HOST_ID,
        'Win11-Workstation',
        opts?.win11Offline ? 'offline' : 'tier2_p2p_quic',
        opts?.win11Offline ? null : 18_000,
      );
      if (opts?.win11Offline) {
        winSnap.phase = 'offline';
        winSnap.routeTier = 'offline';
        winSnap.rttUs = null;
      }
      putSnapshot(winSnap);

      const macProject: ProjectSummary = {
        projectId: 'proj-s29-mac',
        name: 'cc-agent-rs',
        repoPath: '/Users/gordon/githome/cc-agent-rs',
        githubRepo: 'GOD-OF-PPT/cc-agent-rs',
        defaultBranch: 'main',
        safeCommands: ['cargo test', 'npm run typecheck'],
        deployCommand: null,
        maxConcurrent: 4,
        fallbackChain: cloneDefaultProjectFallbackChain(),
        createdAtMs: now - 86_400_000,
      };
      const winProject: ProjectSummary = {
        projectId: 'proj-s29-win11',
        name: 'gpu-inference-rs',
        repoPath: 'D:\\workspace\\gpu-inference-rs',
        githubRepo: 'GOD-OF-PPT/gpu-inference-rs',
        defaultBranch: 'main',
        safeCommands: ['cargo test --workspace'],
        deployCommand: null,
        maxConcurrent: 4,
        fallbackChain: cloneDefaultProjectFallbackChain(),
        createdAtMs: now - 72_000_000,
      };
      projectsByHost.set(DEFAULT_HOST_ID, [macProject]);
      projectsByHost.set(WIN11_HOST_ID, [winProject]);

      const macSettings: EffectiveSettings = {
        ...makeDefaultEffectiveSettings(DEFAULT_HOST_ID),
        dndStartHhmm: '23:00',
        dndEndHhmm: '08:00',
        dndTimezone: 'Asia/Shanghai',
      };
      const winSettings: EffectiveSettings = {
        ...makeDefaultEffectiveSettings(WIN11_HOST_ID),
        dndStartHhmm: '23:30',
        dndEndHhmm: '07:30',
        dndTimezone: 'Asia/Shanghai',
      };
      settingsByHost.set(DEFAULT_HOST_ID, macSettings);
      settingsByHost.set(WIN11_HOST_ID, winSettings);

      const macTask: TaskDetail = {
        hostId: DEFAULT_HOST_ID,
        taskId: 'task-s29-mac-01',
        projectId: macProject.projectId,
        title: 'MacBook 并发连接池与本地缓存切换',
        workMode: 'worktree',
        status: 'running',
        lastTurnSeq: 2,
        permissionLevel: 'supervised',
        defaultTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
        channelId: 'default',
        disposalPolicy: 'create_pr',
        branchName: 'cc/s29-multi-host-pool',
        baseBranch: 'main',
        worktreePath: '/Users/gordon/.cc-agent-rs/worktrees/proj-s29-mac/task-s29-mac-01',
        pendingApprovalCount: 0,
        sessionTrustRules: [],
        createdAtMs: now - 300_000,
        updatedAtMs: now - 5_000,
      };
      const winTask: TaskDetail = {
        hostId: WIN11_HOST_ID,
        taskId: 'task-s29-win-01',
        projectId: winProject.projectId,
        title: 'Win11 CUDA 算子构建与回归测试',
        workMode: 'worktree',
        status: 'awaiting_approval',
        lastTurnSeq: 3,
        permissionLevel: 'supervised',
        defaultTriple: { harness: 'codex', modelId: 'gpt-6.2-sol', effort: 'high' },
        channelId: 'default',
        disposalPolicy: 'create_pr',
        branchName: 'cc/s29-win11-cuda',
        baseBranch: 'main',
        worktreePath: 'D:\\.cc-agent-rs\\worktrees\\proj-s29-win11\\task-s29-win-01',
        pendingApprovalCount: 1,
        sessionTrustRules: [],
        createdAtMs: now - 420_000,
        updatedAtMs: now - 12_000,
      };
      tasksByHost.set(DEFAULT_HOST_ID, [macTask]);
      tasksByHost.set(WIN11_HOST_ID, [winTask]);
      pendingApprovalsByHost.set(DEFAULT_HOST_ID, []);
      pendingApprovalsByHost.set(WIN11_HOST_ID, []);

      const winApprId = 'appr-s29-win-01';
      fixtureOwnedApprovalIds.add(winApprId);

      emitEventBatch(DEFAULT_HOST_ID, [
        {
          hostId: DEFAULT_HOST_ID,
          eventSeq: ++doctorEventSeq,
          projectId: null,
          taskId: null,
          sessionId: null,
          tsMs: now - 40_000,
          causalityCmdId: null,
          event: { kind: 'host_settings_updated', settings: macSettings },
        },
        {
          hostId: DEFAULT_HOST_ID,
          eventSeq: ++doctorEventSeq,
          projectId: macProject.projectId,
          taskId: null,
          sessionId: null,
          tsMs: now - 30_000,
          causalityCmdId: null,
          event: { kind: 'project_registered', project: macProject },
        },
        {
          hostId: DEFAULT_HOST_ID,
          eventSeq: ++doctorEventSeq,
          projectId: macProject.projectId,
          taskId: macTask.taskId,
          sessionId: null,
          tsMs: now - 20_000,
          causalityCmdId: null,
          event: { kind: 'task_created', task: macTask },
        },
        {
          hostId: DEFAULT_HOST_ID,
          eventSeq: ++doctorEventSeq,
          projectId: macProject.projectId,
          taskId: macTask.taskId,
          sessionId: 'sess-s29-mac-01',
          tsMs: now - 5_000,
          causalityCmdId: null,
          event: {
            kind: 'message_completed',
            full_text: 'MacBook-Pro-M4 本地 IPC 流式输出持续运行，Win11 离线不影响当前任务。',
            tps: 84.2,
          },
        },
      ]);

      emitEventBatch(WIN11_HOST_ID, [
        {
          hostId: WIN11_HOST_ID,
          eventSeq: ++doctorEventSeq,
          projectId: null,
          taskId: null,
          sessionId: null,
          tsMs: now - 40_000,
          causalityCmdId: null,
          event: { kind: 'host_settings_updated', settings: winSettings },
        },
        {
          hostId: WIN11_HOST_ID,
          eventSeq: ++doctorEventSeq,
          projectId: winProject.projectId,
          taskId: null,
          sessionId: null,
          tsMs: now - 30_000,
          causalityCmdId: null,
          event: { kind: 'project_registered', project: winProject },
        },
        {
          hostId: WIN11_HOST_ID,
          eventSeq: ++doctorEventSeq,
          projectId: winProject.projectId,
          taskId: winTask.taskId,
          sessionId: null,
          tsMs: now - 20_000,
          causalityCmdId: null,
          event: { kind: 'task_created', task: winTask },
        },
        {
          hostId: WIN11_HOST_ID,
          eventSeq: ++doctorEventSeq,
          projectId: winProject.projectId,
          taskId: winTask.taskId,
          sessionId: 'sess-s29-win-01',
          tsMs: now - 120_000,
          causalityCmdId: null,
          event: {
            kind: 'approval_requested',
            approval_id: winApprId,
            risk: 'medium',
            tool_name: 'Bash',
            input_json: JSON.stringify({ command: 'cargo test -p gpu-kernel --release' }),
            supports_updated_input: true,
            session_trust_prefix: 'cargo test',
            hibernated: false,
          },
        },
      ]);
    },

    runScenarioS29UnifiedInboxCrossHostDecisionAndJump() {
      controller.runScenarioS29DualHostPoolZeroSplitBrain({ win11Offline: false });
      const now = Date.now();
      const macTaskList = tasksByHost.get(DEFAULT_HOST_ID) ?? [];
      const winTaskList = tasksByHost.get(WIN11_HOST_ID) ?? [];
      const macTask = macTaskList[0];
      const winTask = winTaskList[0];
      if (!macTask || !winTask) return;

      const plan: PlanDagSnapshot = {
        planId: 'plan-s29-mac-01',
        taskId: macTask.taskId,
        summary: '4 步跨宿主机收件箱与多机隔离实施计划',
        steps: [
          {
            stepNo: 1,
            title: '落地 MultiHostConnectionPool 并发连接池',
            role: 'implementer',
            goal: '隔离每台宿主机的 sync_cursors 与事件流',
            dependsOn: [],
            designArtifactId: null,
            status: 'pending',
          },
          {
            stepNo: 2,
            title: '实现统一待办收件箱与单任务静音控制',
            role: 'implementer',
            goal: '跨机原地决策与 < 16ms 跨机跳转',
            dependsOn: [1],
            designArtifactId: null,
            status: 'pending',
          },
        ],
        status: 'pending_approval',
        feedback: null,
        decidedBy: null,
        createdAtMs: now - 180_000,
        decidedAtMs: null,
      };

      const esc: SupervisorEscalationDto = {
        escalationId: 'esc-s29-win-01',
        taskId: winTask.taskId,
        raisedBy: 'supervisor',
        trigger: 'stall20m',
        severity: 'critical',
        summary: 'Win11 构建容器连续 20 分钟无进展，建议确认是否切至备用通道',
        suggestedAction: '确认继续并注入恢复指令',
        acknowledged: false,
        createdAtMs: now - 300_000,
      };
      const proposal: AgentsMdSyncProposalDto = {
        proposalId: 'prop-s29-win-01',
        taskId: winTask.taskId,
        proposedBy: 'orchestrator',
        rationale: '补充 Win11 构建线程与零 CMake 规则至 AGENTS.md',
        baselineBlake3: 'a'.repeat(64),
        unifiedDiff: '+ - Win11 严禁引入 cmake/libgit2 依赖',
        proposedContent: '- Win11 严禁引入 cmake/libgit2 依赖',
        status: 'pending_approval',
        decidedBy: null,
        createdAtMs: now - 90_000,
      };
      const winTopology: TaskTeamTopologySnapshot = {
        templateId: BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID,
        templateName: '旗舰 5 角色全栈团队（默认）',
        roles: [],
        subtasks: [],
        agentsMdProposals: [proposal],
        supervisor: {
          activeFlight: false,
          zeroResidentProcess: true,
          lastInspectedEventSeq: doctorEventSeq,
          lastWakeupAtMs: now - 300_000,
          nextPeriodicCheckAtMs: now + 600_000,
          stallDeadlineAtMs: null,
          sharedQuotaThrottled: false,
          coalescedPendingTriggers: 0,
          activeEscalation: esc,
          recentNotes: [
            {
              noteId: 'sn-s29-01',
              trigger: 'stall20m',
              summary: esc.summary,
              escalated: true,
              createdAtMs: now - 300_000,
            },
          ],
        },
      };

      const macAssetHash = 'd9e8c7b6a5f4039281706f5e4d3c2b1a0987654321fedcba0123456789abcdef';
      const macAsset: TaskAssetSummary = {
        taskId: macTask.taskId,
        blake3Hex: macAssetHash,
        kind: 'design_mockup',
        mime: 'image/png',
        relPath: `.agents/task/assets/${macAssetHash}.png`,
        byteLen: 148_200,
        width: 1440,
        height: 900,
        role: 'designer',
        state: 'pending',
        prompt: '暗色线性工坊风格统一待办收件箱界面视觉稿',
        createdAtMs: now - 60_000,
      };
      upsertFixtureTaskAsset(DEFAULT_HOST_ID, macTask.taskId, macAsset);
      fixtureAssetUrls.set(
        `${DEFAULT_HOST_ID}:${macAssetHash}`,
        buildStudioDesignSvgUrl('统一待办收件箱视觉稿', 'MacBook-Pro-M4 · Designer Mockup'),
      );

      tasksByHost.set(
        DEFAULT_HOST_ID,
        macTaskList.map((t) =>
          t.taskId === macTask.taskId ? { ...t, activePlan: plan, updatedAtMs: now } : t,
        ),
      );
      tasksByHost.set(
        WIN11_HOST_ID,
        winTaskList.map((t) =>
          t.taskId === winTask.taskId ? { ...t, teamTopology: winTopology, updatedAtMs: now } : t,
        ),
      );

      emitEventBatch(DEFAULT_HOST_ID, [
        {
          hostId: DEFAULT_HOST_ID,
          eventSeq: ++doctorEventSeq,
          projectId: macTask.projectId,
          taskId: macTask.taskId,
          sessionId: null,
          tsMs: now - 180_000,
          causalityCmdId: null,
          event: {
            kind: 'plan_submitted',
            plan_id: plan.planId,
            steps_json: JSON.stringify(plan.steps),
            summary: plan.summary,
            plan,
          },
        },
        {
          hostId: DEFAULT_HOST_ID,
          eventSeq: ++doctorEventSeq,
          projectId: macTask.projectId,
          taskId: macTask.taskId,
          sessionId: null,
          tsMs: now - 60_000,
          causalityCmdId: null,
          event: {
            kind: 'asset_produced',
            blake3_hex: macAsset.blake3Hex,
            mime: macAsset.mime,
            width: macAsset.width,
            height: macAsset.height,
            role: macAsset.role,
            state: macAsset.state,
            rel_path: macAsset.relPath,
            byte_len: macAsset.byteLen,
            prompt: macAsset.prompt,
          },
        },
      ]);

      emitEventBatch(WIN11_HOST_ID, [
        {
          hostId: WIN11_HOST_ID,
          eventSeq: ++doctorEventSeq,
          projectId: winTask.projectId,
          taskId: winTask.taskId,
          sessionId: null,
          tsMs: now - 90_000,
          causalityCmdId: null,
          event: {
            kind: 'team_topology_updated',
            topology: winTopology,
          },
        },
      ]);
    },

    runScenarioS29TaskMuteAndDndSuppression(hostId?: string) {
      controller.runScenarioS29UnifiedInboxCrossHostDecisionAndJump();
      const targetHostId = hostId ?? DEFAULT_HOST_ID;
      const now = Date.now();
      const targetTasks = tasksByHost.get(targetHostId) ?? [];
      const firstTask = targetTasks[0];
      if (!firstTask) return;
      const mutedUntil = now + 3_600_000;
      tasksByHost.set(
        targetHostId,
        targetTasks.map((t) =>
          t.taskId === firstTask.taskId ? { ...t, mutedUntilMs: mutedUntil, updatedAtMs: now } : t,
        ),
      );
      emitEventBatch(targetHostId, [
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: firstTask.projectId,
          taskId: firstTask.taskId,
          sessionId: null,
          tsMs: now,
          causalityCmdId: null,
          event: {
            kind: 'task_mute_updated',
            muted_until_ms: mutedUntil,
          },
        },
      ]);
    },

    setWorktreeGcScanLatencyMs(ms: number) {
      worktreeGcScanLatencyMs = Math.max(0, ms);
    },

    setWorktreeGcExecuteLatencyMs(ms: number) {
      worktreeGcExecuteLatencyMs = Math.max(0, ms);
    },

    setArchiveTaskLatencyMs(ms: number) {
      archiveTaskLatencyMs = Math.max(0, ms);
    },

    setFailNextWorktreeGcScan(code: AppError['code'] | null) {
      failNextWorktreeGcScan = code;
    },

    setFailNextWorktreeGcCommand(code: AppError['code'] | null) {
      failNextWorktreeGcCommand = code;
    },

    setFailNextArchiveCommand(code: AppError['code'] | null) {
      failNextArchiveCommand = code;
    },

    markWorktreeDirtyToctou(hostId: string, taskId: string, reason?: string) {
      toctouDirtyByScope.set(
        `${hostId}:${taskId}`,
        reason ?? '外部 IDE 刚写入未提交代码改动（TOCTOU 实时脏检拦截）',
      );
    },

    seedManyKanbanTasks(count: number, status: TaskDetail['status'] = 'completed', hostId?: string) {
      const targetHostId = hostId ?? DEFAULT_HOST_ID;
      const now = Date.now();
      const existing = tasksByHost.get(targetHostId) ?? [];
      const firstProj = (projectsByHost.get(targetHostId) ?? [])[0]?.projectId ?? 'proj-s30-mac-01';
      const extra: TaskDetail[] = [];
      for (let i = 0; i < count; i += 1) {
        const tid = `task-s30-bulk-${status}-${String(i + 1).padStart(3, '0')}`;
        extra.push({
          hostId: targetHostId,
          taskId: tid,
          projectId: firstProj,
          title: `批量虚拟化压测任务 #${i + 1}`,
          workMode: 'worktree',
          branchName: `cc/bulk-${i + 1}`,
          baseBranch: 'main',
          worktreePath: `/Users/gordon/.cc-agent-rs/worktrees/${firstProj}/${tid}`,
          status,
          lastTurnSeq: 2,
          permissionLevel: 'supervised',
          defaultTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
          channelId: 'default',
          disposalPolicy: 'create_pr',
          pendingApprovalCount: 0,
          sessionTrustRules: [],
          createdAtMs: now - (i + 10) * 60_000,
          updatedAtMs: now - (i + 1) * 30_000,
        });
      }
      tasksByHost.set(targetHostId, [...existing, ...extra]);
      for (const task of extra) {
        emitEventBatch(targetHostId, [
          {
            hostId: targetHostId,
            eventSeq: ++doctorEventSeq,
            projectId: task.projectId,
            taskId: task.taskId,
            sessionId: null,
            tsMs: task.updatedAtMs,
            causalityCmdId: null,
            event: { kind: 'task_created', task },
          },
        ]);
      }
    },

    runScenarioS30GlobalKanban7ColumnsAndQuotaOverview(opts?: { win11Offline?: boolean }) {
      controller.runScenarioS29DualHostPoolZeroSplitBrain({
        win11Offline: Boolean(opts?.win11Offline),
      });
      const now = Date.now();
      const macProjId = 'proj-s29-mac';
      const winProjId = 'proj-s29-win11';

      const macTasks: TaskDetail[] = [
        {
          hostId: DEFAULT_HOST_ID,
          taskId: 'task-s30-mac-queued',
          projectId: macProjId,
          title: '排队构建 SQLite FTS5 Trigram 索引基准',
          workMode: 'worktree',
          branchName: 'cc/fts5-bench-01',
          baseBranch: 'main',
          worktreePath: '/Users/gordon/.cc-agent-rs/worktrees/proj-s29-mac/task-s30-mac-queued',
          status: 'queued',
          lastTurnSeq: 0,
          permissionLevel: 'supervised',
          defaultTriple: { harness: 'codex', modelId: 'gpt-5.4', effort: 'high' },
          channelId: 'default',
          disposalPolicy: 'create_pr',
          pendingApprovalCount: 0,
          sessionTrustRules: [],
          createdAtMs: now - 900_000,
          updatedAtMs: now - 600_000,
        },
        {
          hostId: DEFAULT_HOST_ID,
          taskId: 'task-s30-mac-planning',
          projectId: macProjId,
          title: '规划 7 列全局看板与多主机缓存聚合架构',
          workMode: 'worktree',
          branchName: 'cc/kanban-plan-02',
          baseBranch: 'main',
          worktreePath: '/Users/gordon/.cc-agent-rs/worktrees/proj-s29-mac/task-s30-mac-planning',
          status: 'planning',
          lastTurnSeq: 1,
          permissionLevel: 'supervised',
          defaultTriple: { harness: 'claude', modelId: 'claude-opus-5-5', effort: 'high' },
          channelId: 'default',
          disposalPolicy: 'create_pr',
          pendingApprovalCount: 0,
          sessionTrustRules: [],
          createdAtMs: now - 720_000,
          updatedAtMs: now - 300_000,
        },
        {
          hostId: DEFAULT_HOST_ID,
          taskId: 'task-s30-mac-running',
          projectId: macProjId,
          title: 'MacBook 实现 Worktree 脏保护实时扫描器',
          workMode: 'worktree',
          branchName: 'cc/worktree-gc-03',
          baseBranch: 'main',
          worktreePath: '/Users/gordon/.cc-agent-rs/worktrees/proj-s29-mac/task-s30-mac-running',
          status: 'running',
          lastTurnSeq: 3,
          permissionLevel: 'supervised',
          defaultTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
          channelId: 'default',
          disposalPolicy: 'create_pr',
          pendingApprovalCount: 0,
          sessionTrustRules: [],
          createdAtMs: now - 540_000,
          updatedAtMs: now - 30_000,
        },
        {
          hostId: DEFAULT_HOST_ID,
          taskId: 'task-s30-mac-review',
          projectId: macProjId,
          title: '审阅多宿主机全局额度大盘 SVG 进度条实现',
          workMode: 'worktree',
          branchName: 'cc/global-quota-04',
          baseBranch: 'main',
          worktreePath: '/Users/gordon/.cc-agent-rs/worktrees/proj-s29-mac/task-s30-mac-review',
          status: 'under_review',
          lastTurnSeq: 4,
          permissionLevel: 'supervised',
          defaultTriple: { harness: 'agy', modelId: 'claude-opus-4-6', effort: 'high' },
          channelId: 'default',
          disposalPolicy: 'create_pr',
          pendingApprovalCount: 0,
          sessionTrustRules: [],
          createdAtMs: now - 480_000,
          updatedAtMs: now - 90_000,
        },
        {
          hostId: DEFAULT_HOST_ID,
          taskId: 'task-s30-mac-done',
          projectId: macProjId,
          title: '交付 S-29 统一待办收件箱与静音通知控制',
          workMode: 'worktree',
          branchName: 'cc/s29-inbox-05',
          baseBranch: 'main',
          worktreePath: '/Users/gordon/.cc-agent-rs/worktrees/proj-s29-mac/task-s30-mac-done',
          status: 'completed',
          lastTurnSeq: 6,
          permissionLevel: 'supervised',
          defaultTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
          channelId: 'default',
          disposalPolicy: 'create_pr',
          pendingApprovalCount: 0,
          sessionTrustRules: [],
          createdAtMs: now - 3_600_000,
          updatedAtMs: now - 1_200_000,
        },
        {
          hostId: DEFAULT_HOST_ID,
          taskId: 'task-s30-mac-archived',
          projectId: macProjId,
          title: '已归档历史任务 · S-28 本地定时自动化回归',
          workMode: 'worktree',
          branchName: 'cc/s28-cron-archived',
          baseBranch: 'main',
          worktreePath: '/Users/gordon/.cc-agent-rs/worktrees/proj-s29-mac/task-s30-mac-archived',
          status: 'completed',
          lastTurnSeq: 5,
          permissionLevel: 'supervised',
          defaultTriple: { harness: 'droid', modelId: 'claude-opus-5-5', effort: 'high' },
          channelId: 'default',
          disposalPolicy: 'merge',
          pendingApprovalCount: 0,
          sessionTrustRules: [],
          archivedAtMs: now - 7_200_000,
          createdAtMs: now - 14_400_000,
          updatedAtMs: now - 7_200_000,
        },
      ];

      const winTasks: TaskDetail[] = [
        {
          hostId: WIN11_HOST_ID,
          taskId: 'task-s30-win-approval',
          projectId: winProjId,
          title: 'Win11 CUDA 算子构建需审批执行命令',
          workMode: 'worktree',
          branchName: 'cc/win-cuda-approval',
          baseBranch: 'main',
          worktreePath: 'C:/Users/gordon/.cc-agent-rs/worktrees/proj-s29-win/task-s30-win-approval',
          status: 'awaiting_approval',
          lastTurnSeq: 2,
          permissionLevel: 'supervised',
          defaultTriple: { harness: 'codex', modelId: 'gpt-6.2-sol', effort: 'xhigh' },
          channelId: 'sub-b',
          disposalPolicy: 'create_pr',
          pendingApprovalCount: 1,
          sessionTrustRules: [],
          createdAtMs: now - 660_000,
          updatedAtMs: now - 120_000,
        },
        {
          hostId: WIN11_HOST_ID,
          taskId: 'task-s30-win-paused',
          projectId: winProjId,
          title: 'Win11 挂起待命 · 等待大文件依赖同步',
          workMode: 'worktree',
          branchName: 'cc/win-paused-06',
          baseBranch: 'main',
          worktreePath: 'C:/Users/gordon/.cc-agent-rs/worktrees/proj-s29-win/task-s30-win-paused',
          status: 'paused_standby',
          lastTurnSeq: 2,
          permissionLevel: 'supervised',
          defaultTriple: { harness: 'droid', modelId: 'claude-opus-5-5', effort: 'high' },
          channelId: 'default',
          disposalPolicy: 'keep_worktree',
          pendingApprovalCount: 0,
          sessionTrustRules: [],
          createdAtMs: now - 1_500_000,
          updatedAtMs: now - 420_000,
        },
        {
          hostId: WIN11_HOST_ID,
          taskId: 'task-s30-win-failed',
          projectId: winProjId,
          title: 'Win11 异常终态 · 驱动版本不兼容构建失败',
          workMode: 'worktree',
          branchName: 'cc/win-failed-07',
          baseBranch: 'main',
          worktreePath: 'C:/Users/gordon/.cc-agent-rs/worktrees/proj-s29-win/task-s30-win-failed',
          status: 'failed',
          lastTurnSeq: 1,
          permissionLevel: 'supervised',
          defaultTriple: { harness: 'codex', modelId: 'gpt-5.4', effort: 'medium' },
          channelId: 'default',
          disposalPolicy: 'keep_worktree',
          pendingApprovalCount: 0,
          sessionTrustRules: [],
          createdAtMs: now - 2_400_000,
          updatedAtMs: now - 900_000,
        },
        {
          hostId: WIN11_HOST_ID,
          taskId: 'task-s30-win-cancelled',
          projectId: winProjId,
          title: 'Win11 已取消实验分支 · 旧版编译脚本',
          workMode: 'worktree',
          branchName: 'cc/win-cancelled-08',
          baseBranch: 'main',
          worktreePath: 'C:/Users/gordon/.cc-agent-rs/worktrees/proj-s29-win/task-s30-win-cancelled',
          status: 'cancelled',
          lastTurnSeq: 1,
          permissionLevel: 'supervised',
          defaultTriple: { harness: 'agy', modelId: 'claude-opus-4-6', effort: 'low' },
          channelId: 'default',
          disposalPolicy: 'keep_worktree',
          pendingApprovalCount: 0,
          sessionTrustRules: [],
          createdAtMs: now - 5_400_000,
          updatedAtMs: now - 1_800_000,
        },
      ];

      tasksByHost.set(DEFAULT_HOST_ID, macTasks);
      tasksByHost.set(WIN11_HOST_ID, winTasks);

      const macQuotas: QuotaSnapshotDto[] = [
        {
          harness: 'claude',
          channelId: 'default',
          usagePct: 86,
          resetsAtMs: now + 3_900_000,
          health: 'warning',
          updatedAtMs: now - 15_000,
        },
        {
          harness: 'droid',
          channelId: 'default',
          usagePct: 42,
          resetsAtMs: now + 10_800_000,
          health: 'healthy',
          updatedAtMs: now - 20_000,
        },
        {
          harness: 'agy',
          channelId: 'default',
          usagePct: 100,
          resetsAtMs: now + 2_100_000,
          health: 'exhausted',
          updatedAtMs: now - 10_000,
        },
      ];
      const winQuotas: QuotaSnapshotDto[] = [
        {
          harness: 'codex',
          channelId: 'default',
          usagePct: 54,
          resetsAtMs: now + 5_400_000,
          health: 'healthy',
          updatedAtMs: now - 180_000,
        },
        {
          harness: 'codex',
          channelId: 'sub-b',
          usagePct: 84,
          resetsAtMs: now + 1_800_000,
          health: 'warning',
          updatedAtMs: now - 180_000,
        },
      ];
      quotasByHost.set(DEFAULT_HOST_ID, macQuotas);
      quotasByHost.set(WIN11_HOST_ID, winQuotas);

      emitEventBatch(
        DEFAULT_HOST_ID,
        [
          ...macTasks.map((task) => ({
            hostId: DEFAULT_HOST_ID,
            eventSeq: ++doctorEventSeq,
            projectId: task.projectId,
            taskId: task.taskId,
            sessionId: null,
            tsMs: task.updatedAtMs,
            causalityCmdId: null,
            event: { kind: 'task_created' as const, task },
          })),
          ...macQuotas.map((q) => ({
            hostId: DEFAULT_HOST_ID,
            eventSeq: ++doctorEventSeq,
            projectId: null,
            taskId: null,
            sessionId: null,
            tsMs: q.updatedAtMs,
            causalityCmdId: null,
            event: {
              kind: 'quota_updated' as const,
              harness: q.harness,
              channel_id: q.channelId,
              usage_pct: q.usagePct,
              resets_at_ms: q.resetsAtMs,
              health: q.health,
            },
          })),
        ],
      );
      emitEventBatch(
        WIN11_HOST_ID,
        [
          ...winTasks.map((task) => ({
            hostId: WIN11_HOST_ID,
            eventSeq: ++doctorEventSeq,
            projectId: task.projectId,
            taskId: task.taskId,
            sessionId: null,
            tsMs: task.updatedAtMs,
            causalityCmdId: null,
            event: { kind: 'task_created' as const, task },
          })),
          ...winQuotas.map((q) => ({
            hostId: WIN11_HOST_ID,
            eventSeq: ++doctorEventSeq,
            projectId: null,
            taskId: null,
            sessionId: null,
            tsMs: q.updatedAtMs,
            causalityCmdId: null,
            event: {
              kind: 'quota_updated' as const,
              harness: q.harness,
              channel_id: q.channelId,
              usage_pct: q.usagePct,
              resets_at_ms: q.resetsAtMs,
              health: q.health,
            },
          })),
        ],
      );
    },

    runScenarioS30ArchiveTaskAndReversibleFilter() {
      controller.runScenarioS30GlobalKanban7ColumnsAndQuotaOverview({ win11Offline: false });
    },

    runScenarioS30WorktreeGcDirtyProtectionAndToctou() {
      controller.runScenarioS30GlobalKanban7ColumnsAndQuotaOverview({ win11Offline: false });
      toctouDirtyByScope.clear();
      const macCandidates: WorktreeGcCandidate[] = [
        {
          taskId: 'task-s30-mac-done',
          branchName: 'cc/s29-inbox-05',
          worktreePath: '/Users/gordon/.cc-agent-rs/worktrees/proj-s29-mac/task-s30-mac-done',
          dirtyProtected: false,
          approxBytes: 188_743_680,
          taskTitle: '交付 S-29 统一待办收件箱与静音通知控制',
          dirtyReason: null,
          archived: false,
          assetBytes: 26_214_400,
        },
        {
          taskId: 'task-s30-mac-archived',
          branchName: 'cc/s28-cron-archived',
          worktreePath: '/Users/gordon/.cc-agent-rs/worktrees/proj-s29-mac/task-s30-mac-archived',
          dirtyProtected: false,
          approxBytes: 138_936_320,
          taskTitle: '已归档历史任务 · S-28 本地定时自动化回归',
          dirtyReason: null,
          archived: true,
          assetBytes: 14_680_064,
        },
        {
          taskId: 'task-s30-mac-dirty-uncommitted',
          branchName: 'cc/s30-wip-uncommitted',
          worktreePath:
            '/Users/gordon/.cc-agent-rs/worktrees/proj-s29-mac/task-s30-mac-dirty-uncommitted',
          dirtyProtected: true,
          approxBytes: 96_468_992,
          taskTitle: '未提交草稿分支 · 实验性样式微调',
          dirtyReason: '含 3 项未提交的本地代码改动或未追踪文件',
          archived: false,
          assetBytes: 4_194_304,
        },
        {
          taskId: 'task-s30-mac-dirty-unpushed',
          branchName: 'cc/s30-wip-unpushed',
          worktreePath:
            '/Users/gordon/.cc-agent-rs/worktrees/proj-s29-mac/task-s30-mac-dirty-unpushed',
          dirtyProtected: true,
          approxBytes: 74_448_896,
          taskTitle: '未推送提交分支 · 本地性能分析补丁',
          dirtyReason: '含 2 个未合并/未推送的本地提交',
          archived: true,
          assetBytes: 2_097_152,
        },
      ];
      const winCandidates: WorktreeGcCandidate[] = [
        {
          taskId: 'task-s30-win-cancelled',
          branchName: 'cc/win-cancelled-08',
          worktreePath: 'C:/Users/gordon/.cc-agent-rs/worktrees/proj-s29-win/task-s30-win-cancelled',
          dirtyProtected: false,
          approxBytes: 64_000_000,
          taskTitle: 'Win11 已取消实验分支 · 旧版编译脚本',
          dirtyReason: null,
          archived: false,
          assetBytes: 0,
        },
        {
          taskId: 'task-s30-win-failed',
          branchName: 'cc/win-failed-07',
          worktreePath: 'C:/Users/gordon/.cc-agent-rs/worktrees/proj-s29-win/task-s30-win-failed',
          dirtyProtected: true,
          approxBytes: 112_000_000,
          taskTitle: 'Win11 异常终态 · 驱动版本不兼容构建失败',
          dirtyReason: '含 1 个未合并/未推送的本地提交',
          archived: false,
          assetBytes: 8_388_608,
        },
      ];
      worktreeGcCandidatesByHost.set(DEFAULT_HOST_ID, macCandidates);
      worktreeGcCandidatesByHost.set(WIN11_HOST_ID, winCandidates);
    },

    setSearchGlobalLatencyMs(ms: number) {
      searchGlobalLatencyMs = Math.max(0, ms);
    },

    setFailNextSearchGlobal(code: AppError['code'] | null) {
      failNextSearchGlobal = code;
    },

    setSearchGlobalRemoteFallback(mode: 'none' | 'timeout' | 'disconnect') {
      searchGlobalRemoteFallback = mode;
    },

    getLastTrayBadgeState(): NativeTrayBadgeState | null {
      return lastTrayBadgeState ? { ...lastTrayBadgeState } : null;
    },

    runScenarioS31CmdkFts5100kUnder10msAndJump() {
      controller.runScenarioS29DualHostPoolZeroSplitBrain({ win11Offline: false });
      searchableEventsByHost.clear();
      hotOnlyCutoffSeqByHost.clear();
      const now = Date.now();
      const macProjId = (projectsByHost.get(DEFAULT_HOST_ID) ?? [])[0]?.projectId ?? 'proj-s29-mac';
      const winProjId = (projectsByHost.get(WIN11_HOST_ID) ?? [])[0]?.projectId ?? 'proj-s29-win11';

      const macTasks = tasksByHost.get(DEFAULT_HOST_ID) ?? [];
      const macActiveTaskId = macTasks[0]?.taskId ?? 'task-s29-mac-01';
      tasksByHost.set(
        DEFAULT_HOST_ID,
        macTasks.map((t, i) =>
          i === 0 ? { ...t, status: 'running' as const, updatedAtMs: now - 5_000 } : t,
        ),
      );
      const winTasks = tasksByHost.get(WIN11_HOST_ID) ?? [];
      const winTaskId = winTasks[0]?.taskId ?? 'task-s29-win-01';

      const macHistory: EventEnvelope[] = [];
      for (let i = 1; i <= 62; i += 1) {
        const seq = ++doctorEventSeq;
        macHistory.push({
          hostId: DEFAULT_HOST_ID,
          eventSeq: seq,
          projectId: macProjId,
          taskId: macActiveTaskId,
          sessionId: 'sess-s31-mac',
          tsMs: now - (70 - i) * 30_000,
          causalityCmdId: null,
          event: {
            kind: 'message_completed',
            full_text:
              i === 48
                ? '前置工程日志片段 · 核心锚点：无损热切换契约与 replica_events_fts trigram 10万条 < 10 ms 检索压测通过。'
                : `FTS5 trigram 异步索引批量追平校验记录 #${i} · MacBook-Pro 零写阻塞验证`,
            tps: 74.2,
          },
        });
      }
      macHistory.push({
        hostId: DEFAULT_HOST_ID,
        eventSeq: ++doctorEventSeq,
        projectId: macProjId,
        taskId: macActiveTaskId,
        sessionId: 'sess-s31-mac',
        tsMs: now - 4_000,
        causalityCmdId: null,
        event: {
          kind: 'turn_started',
          turn_seq: 3,
          role: 'implementer',
          triple: { harness: 'claude', modelId: 'claude-opus-5-5', effort: 'high' },
          prompt: '持续执行后台编译与 FTS5 索引健康监测（测试 Esc 关闭命令面板不中断运行中任务）',
          mentions: [],
          asset_hashes: [],
          missing_mentions: [],
        },
      });

      const winHistory: EventEnvelope[] = [
        {
          hostId: WIN11_HOST_ID,
          eventSeq: ++doctorEventSeq,
          projectId: winProjId,
          taskId: winTaskId,
          sessionId: 'sess-s31-win',
          tsMs: now - 42_000,
          causalityCmdId: null,
          event: {
            kind: 'turn_started',
            turn_seq: 1,
            role: 'implementer',
            triple: { harness: 'codex', modelId: 'gpt-6.2-sol', effort: 'high' },
            prompt: '请核查 Win11 JobObject 孙进程回收与句柄隔离实现',
            mentions: [],
            asset_hashes: [],
            missing_mentions: [],
          },
        },
        {
          hostId: WIN11_HOST_ID,
          eventSeq: ++doctorEventSeq,
          projectId: winProjId,
          taskId: winTaskId,
          sessionId: 'sess-s31-win',
          tsMs: now - 38_000,
          causalityCmdId: null,
          event: {
            kind: 'message_completed',
            full_text:
              'Win11 孙进程回收与句柄隔离验证完成：ProcessTreeGuard::kill_tree 已确保所有孙进程在 120 ms 内干净回收，零句柄泄漏。',
            tps: 66.5,
          },
        },
      ];

      recordSearchableEvents(DEFAULT_HOST_ID, macHistory);
      recordSearchableEvents(WIN11_HOST_ID, winHistory);
      emitEventBatch(DEFAULT_HOST_ID, [
        macHistory[macHistory.length - 2]!,
        macHistory[macHistory.length - 1]!,
      ]);
      emitEventBatch(WIN11_HOST_ID, winHistory);
    },

    runScenarioS31IosOfflinePartialSearch() {
      controller.runScenarioS31CmdkFts5100kUnder10msAndJump();
      const macEvents = searchableEventsByHost.get(DEFAULT_HOST_ID) ?? [];
      const hotCutoff = macEvents[Math.max(0, macEvents.length - 12)]?.eventSeq ?? 0;
      hotOnlyCutoffSeqByHost.set(DEFAULT_HOST_ID, hotCutoff);
      controller.setHostOfflineForHost(DEFAULT_HOST_ID, true);
      controller.setHostOfflineForHost(WIN11_HOST_ID, true);
    },

    runScenarioS31DesktopVibrancyTrayAndQuickApproval() {
      controller.runScenarioS29DualHostPoolZeroSplitBrain({ win11Offline: false });
      const now = Date.now();
      // Emit approval_resolved for any prior pending approvals seeded by s29 so React state stays 100% clean
      for (const [hid, prevApprovals] of pendingApprovalsByHost.entries()) {
        if (prevApprovals.length === 0) continue;
        emitEventBatch(
          hid,
          prevApprovals.map((appr) => ({
            hostId: hid,
            eventSeq: ++doctorEventSeq,
            projectId: null,
            taskId: appr.taskId,
            sessionId: appr.sessionId || null,
            tsMs: now - 60_000,
            causalityCmdId: null,
            event: {
              kind: 'approval_resolved' as const,
              approval_id: appr.approvalId,
              decision: 'allow_once' as const,
              decided_by: 'scenario-reset',
              updated_input_json: null,
            },
          })),
        );
      }
      pendingApprovalsByHost.clear();
      fixtureOwnedApprovalIds.clear();
      const macProjId = (projectsByHost.get(DEFAULT_HOST_ID) ?? [])[0]?.projectId ?? 'proj-s29-mac';
      const winProjId = (projectsByHost.get(WIN11_HOST_ID) ?? [])[0]?.projectId ?? 'proj-s29-win11';

      const macTasks: TaskDetail[] = [
        {
          hostId: DEFAULT_HOST_ID,
          taskId: 'task-s31-mac-appr',
          projectId: macProjId,
          title: 'Mac 主线发布构建与签名校验',
          workMode: 'worktree',
          branchName: 'cc/s31-mac-release',
          baseBranch: 'main',
          worktreePath: '/Users/gordon/.cc-agent-rs/worktrees/proj-s29-mac/task-s31-mac-appr',
          status: 'awaiting_approval',
          lastTurnSeq: 2,
          permissionLevel: 'supervised',
          defaultTriple: { harness: 'claude', modelId: 'claude-opus-5-5', effort: 'high' },
          channelId: 'default',
          disposalPolicy: 'create_pr',
          pendingApprovalCount: 1,
          sessionTrustRules: [],
          createdAtMs: now - 300_000,
          updatedAtMs: now - 12_000,
        },
        {
          hostId: DEFAULT_HOST_ID,
          taskId: 'task-s31-mac-muted',
          projectId: macProjId,
          title: '后台慢速基准扫描（已静音免打扰）',
          workMode: 'worktree',
          branchName: 'cc/s31-mac-muted',
          baseBranch: 'main',
          worktreePath: '/Users/gordon/.cc-agent-rs/worktrees/proj-s29-mac/task-s31-mac-muted',
          status: 'awaiting_approval',
          lastTurnSeq: 1,
          permissionLevel: 'supervised',
          defaultTriple: { harness: 'droid', modelId: 'claude-opus-5-5', effort: 'medium' },
          channelId: 'default',
          disposalPolicy: 'keep_worktree',
          pendingApprovalCount: 1,
          sessionTrustRules: [],
          mutedUntilMs: -1,
          createdAtMs: now - 600_000,
          updatedAtMs: now - 40_000,
        },
      ];

      const winTasks: TaskDetail[] = [
        {
          hostId: WIN11_HOST_ID,
          taskId: 'task-s31-win-appr',
          projectId: winProjId,
          title: 'Win11 CUDA 算子编译与集成验证',
          workMode: 'worktree',
          branchName: 'cc/s31-win-cuda',
          baseBranch: 'main',
          worktreePath: 'C:/Users/gordon/.cc-agent-rs/worktrees/proj-s29-win11/task-s31-win-appr',
          status: 'awaiting_approval',
          lastTurnSeq: 2,
          permissionLevel: 'supervised',
          defaultTriple: { harness: 'codex', modelId: 'gpt-6.2-sol', effort: 'high' },
          channelId: 'default',
          disposalPolicy: 'create_pr',
          pendingApprovalCount: 1,
          sessionTrustRules: [],
          createdAtMs: now - 240_000,
          updatedAtMs: now - 8_000,
        },
      ];

      tasksByHost.set(DEFAULT_HOST_ID, macTasks);
      tasksByHost.set(WIN11_HOST_ID, winTasks);

      fixtureOwnedApprovalIds.add('appr-s31-mac-01');
      fixtureOwnedApprovalIds.add('appr-s31-mac-muted');
      fixtureOwnedApprovalIds.add('appr-s31-win-01');

      emitEventBatch(DEFAULT_HOST_ID, [
        ...macTasks.map((task) => ({
          hostId: DEFAULT_HOST_ID,
          eventSeq: ++doctorEventSeq,
          projectId: task.projectId,
          taskId: task.taskId,
          sessionId: null,
          tsMs: task.updatedAtMs,
          causalityCmdId: null,
          event: { kind: 'task_created' as const, task },
        })),
        {
          hostId: DEFAULT_HOST_ID,
          eventSeq: ++doctorEventSeq,
          projectId: macProjId,
          taskId: 'task-s31-mac-appr',
          sessionId: 'sess-s31-mac-appr',
          tsMs: now - 12_000,
          causalityCmdId: null,
          event: {
            kind: 'approval_requested',
            approval_id: 'appr-s31-mac-01',
            risk: 'medium',
            tool_name: 'Bash',
            input_json: JSON.stringify({
              command: 'cargo test --workspace -- --test-threads=2',
              cwd: '/Users/gordon/githome/cc-agent-rs',
            }),
            supports_updated_input: true,
            session_trust_prefix: 'cargo test',
            hibernated: false,
          },
        },
        {
          hostId: DEFAULT_HOST_ID,
          eventSeq: ++doctorEventSeq,
          projectId: macProjId,
          taskId: 'task-s31-mac-muted',
          sessionId: 'sess-s31-mac-muted',
          tsMs: now - 40_000,
          causalityCmdId: null,
          event: {
            kind: 'approval_requested',
            approval_id: 'appr-s31-mac-muted',
            risk: 'medium',
            tool_name: 'Bash',
            input_json: JSON.stringify({
              command: 'cargo bench --no-run',
              cwd: '/Users/gordon/githome/cc-agent-rs',
            }),
            supports_updated_input: false,
            session_trust_prefix: null,
            hibernated: false,
          },
        },
      ]);

      emitEventBatch(WIN11_HOST_ID, [
        ...winTasks.map((task) => ({
          hostId: WIN11_HOST_ID,
          eventSeq: ++doctorEventSeq,
          projectId: task.projectId,
          taskId: task.taskId,
          sessionId: null,
          tsMs: task.updatedAtMs,
          causalityCmdId: null,
          event: { kind: 'task_created' as const, task },
        })),
        {
          hostId: WIN11_HOST_ID,
          eventSeq: ++doctorEventSeq,
          projectId: winProjId,
          taskId: 'task-s31-win-appr',
          sessionId: 'sess-s31-win-appr',
          tsMs: now - 8_000,
          causalityCmdId: null,
          event: {
            kind: 'approval_requested',
            approval_id: 'appr-s31-win-01',
            risk: 'high',
            tool_name: 'PowerShell',
            input_json: JSON.stringify({
              command: 'cargo build --release -p gpu-inference-rs',
              cwd: 'C:/Users/gordon/repos/gpu-inference-rs',
            }),
            supports_updated_input: false,
            session_trust_prefix: null,
            hibernated: false,
          },
        },
      ]);
    },

    setLanProbeLatencyMs(ms: number) {
      lanProbeLatencyMs = Math.max(0, ms);
    },

    setLanDirectAvailable(available: boolean) {
      lanDirectAvailable = available;
    },

    transitionS32LanState(step: S32LanTransitionStep) {
      ensureHostPresent(DEFAULT_HOST_ID, DEFAULT_HOST_ALIAS, 'macos');
      const prev =
        snapshotsByHost.get(DEFAULT_HOST_ID) ??
        makeHealthySnapshot(DEFAULT_HOST_ID, DEFAULT_HOST_ALIAS, 'tier3_relay_wss', 46_000);
      const macProjId = (projectsByHost.get(DEFAULT_HOST_ID) ?? [])[0]?.projectId ?? 'proj-s32-mac';
      const macTaskId = (tasksByHost.get(DEFAULT_HOST_ID) ?? [])[0]?.taskId ?? 'task-s32-mac-01';
      const now = Date.now();

      if (step === 'wss_initial') {
        lanDirectAvailable = true;
        putSnapshot({
          ...prev,
          phase: 'ready',
          routeTier: 'tier3_relay_wss',
          lanTransportKind: undefined,
          relayBytesOffloaded: 0,
          rttUs: 46_000,
          capabilities: { ...prev.capabilities, supportsStr0mLan: true },
          relayReachable: true,
          statusError: null,
        });
      } else if (step === 'str0m_lan_direct') {
        lanDirectAvailable = true;
        const nextSeq = Math.max(prev.lastEventSeq, doctorEventSeq) + 1;
        doctorEventSeq = nextSeq;
        putSnapshot({
          ...prev,
          phase: 'ready',
          routeTier: 'tier1_lan_quic',
          lanTransportKind: 'str0m_webrtc',
          rttUs: 1_400,
          relayBytesOffloaded: Math.max(49_152, (prev.relayBytesOffloaded ?? 0) + 49_152),
          capabilities: { ...prev.capabilities, supportsStr0mLan: true },
          relayReachable: true,
          lastEventSeq: nextSeq,
          statusError: null,
        });
        emitEventBatch(DEFAULT_HOST_ID, [
          {
            hostId: DEFAULT_HOST_ID,
            eventSeq: nextSeq,
            projectId: macProjId,
            taskId: macTaskId,
            sessionId: 'sess-s32-lan',
            tsMs: now,
            causalityCmdId: null,
            event: {
              kind: 'message_completed',
              full_text:
                '局域网直连（str0m WebRTC DataChannel）已建立，实时流式事件与审批直走家庭 Wi-Fi，公网 VPS 中继流量为 0 B。',
              tps: 92.4,
            },
          },
        ]);
      } else if (step === 'fallback_5g_wss') {
        lanDirectAvailable = false;
        const seq1 = Math.max(prev.lastEventSeq, doctorEventSeq) + 1;
        const seq2 = seq1 + 1;
        doctorEventSeq = seq2;
        putSnapshot({
          ...prev,
          phase: 'ready',
          routeTier: 'tier3_relay_wss',
          lanTransportKind: undefined,
          rttUs: 44_000,
          relayBytesOffloaded: prev.relayBytesOffloaded ?? 49_152,
          capabilities: { ...prev.capabilities, supportsStr0mLan: true },
          relayReachable: true,
          lastEventSeq: seq2,
          statusError: null,
        });
        emitEventBatch(DEFAULT_HOST_ID, [
          {
            hostId: DEFAULT_HOST_ID,
            eventSeq: seq1,
            projectId: macProjId,
            taskId: macTaskId,
            sessionId: 'sess-s32-lan',
            tsMs: now,
            causalityCmdId: null,
            event: {
              kind: 'message_completed',
              full_text:
                '已无缝切回加密中继通道（5G 蜂窝网络），按 since_seq 连续追平事件序号，零丢包、零红框中断。',
              tps: 78.0,
            },
          },
          {
            hostId: DEFAULT_HOST_ID,
            eventSeq: seq2,
            projectId: macProjId,
            taskId: macTaskId,
            sessionId: 'sess-s32-lan',
            tsMs: now + 50,
            causalityCmdId: null,
            event: {
              kind: 'turn_completed',
              turn_seq: 2,
              token_in: 810,
              token_out: 188,
              context_usage_pct: 14,
              duration_ms: 420,
            },
          },
        ]);
      } else if (step === 'ap_isolated_timeout') {
        lanDirectAvailable = false;
        lanProbeLatencyMs = 1_650;
        putSnapshot({
          ...prev,
          phase: 'ready',
          routeTier: 'tier3_relay_wss',
          lanTransportKind: undefined,
          rttUs: 46_000,
          capabilities: { ...prev.capabilities, supportsStr0mLan: true },
          relayReachable: true,
          statusError: null,
        });
      } else if (step === 'legacy_no_str0m') {
        lanDirectAvailable = false;
        putSnapshot({
          ...prev,
          phase: 'ready',
          routeTier: 'tier3_relay_wss',
          lanTransportKind: undefined,
          relayBytesOffloaded: 0,
          rttUs: 46_000,
          capabilities: { ...prev.capabilities, supportsStr0mLan: false },
          relayReachable: true,
          statusError: null,
        });
      }
    },

    runScenarioS32Str0mLanDirectUpgradeAnd5gFallback() {
      lanProbeLatencyMs = 60;
      lanDirectAvailable = true;
      ensureHostPresent(DEFAULT_HOST_ID, DEFAULT_HOST_ALIAS, 'macos');
      hosts = hosts.filter((h) => h.hostId === DEFAULT_HOST_ID);
      const now = Date.now();
      const proj: ProjectSummary = {
        projectId: 'proj-s32-mac',
        name: 'cc-agent-rs',
        repoPath: '/Users/gordon/githome/cc-agent-rs',
        githubRepo: 'GOD-OF-PPT/cc-agent-rs',
        defaultBranch: 'main',
        safeCommands: ['cargo test', 'npm run typecheck'],
        deployCommand: null,
        maxConcurrent: 2,
        fallbackChain: [],
        createdAtMs: now - 3_600_000,
      };
      const task: TaskDetail = {
        hostId: DEFAULT_HOST_ID,
        taskId: 'task-s32-mac-01',
        projectId: proj.projectId,
        title: 'iOS str0m 局域网零中继直连与 Face ID 门禁验证',
        workMode: 'worktree',
        branchName: 'cc/s32-str0m-lan',
        baseBranch: 'main',
        worktreePath: '/Users/gordon/.cc-agent-rs/worktrees/proj-s32-mac/task-s32-mac-01',
        status: 'running',
        lastTurnSeq: 1,
        permissionLevel: 'supervised',
        defaultTriple: { harness: 'claude', modelId: 'claude-opus-5-5', effort: 'high' },
        channelId: 'default',
        disposalPolicy: 'create_pr',
        pendingApprovalCount: 0,
        sessionTrustRules: [],
        createdAtMs: now - 600_000,
        updatedAtMs: now - 5_000,
      };
      projectsByHost.set(DEFAULT_HOST_ID, [proj]);
      tasksByHost.set(DEFAULT_HOST_ID, [task]);
      const activeHostSummary = hosts.find((h) => h.hostId === DEFAULT_HOST_ID);
      if (activeHostSummary) {
        emitPairingEvent({
          type: 'sas_confirmed',
          host: { ...activeHostSummary },
          authorizedClients: (clientsByHost.get(DEFAULT_HOST_ID) ?? []).map((c) => ({ ...c })),
        });
      }
      controller.transitionS32LanState('wss_initial');
      emitEventBatch(DEFAULT_HOST_ID, [
        {
          hostId: DEFAULT_HOST_ID,
          eventSeq: ++doctorEventSeq,
          projectId: proj.projectId,
          taskId: null,
          sessionId: null,
          tsMs: now - 50_000,
          causalityCmdId: null,
          event: { kind: 'project_registered', project: proj },
        },
        {
          hostId: DEFAULT_HOST_ID,
          eventSeq: ++doctorEventSeq,
          projectId: proj.projectId,
          taskId: task.taskId,
          sessionId: null,
          tsMs: now - 40_000,
          causalityCmdId: null,
          event: { kind: 'task_created', task },
        },
        {
          hostId: DEFAULT_HOST_ID,
          eventSeq: ++doctorEventSeq,
          projectId: proj.projectId,
          taskId: task.taskId,
          sessionId: 'sess-s32-lan',
          tsMs: now - 10_000,
          causalityCmdId: null,
          event: {
            kind: 'turn_started',
            turn_seq: 1,
            role: 'implementer',
            triple: { harness: 'claude', modelId: 'claude-opus-5-5', effort: 'high' },
            prompt: '请完成局域网 str0m WebRTC DataChannel 双层 E2EE 直连升级与 5G 回落验证',
            mentions: [],
            asset_hashes: [],
            missing_mentions: [],
          },
        },
      ]);
    },

    runScenarioS32WebauthnFaceIdLockAndDraftPreservation() {
      controller.runScenarioS32Str0mLanDirectUpgradeAnd5gFallback();
      controller.transitionS32LanState('str0m_lan_direct');
    },

    runScenarioS32M4MilestoneExitAudit() {
      controller.runScenarioS31DesktopVibrancyTrayAndQuickApproval();
      const macSnap = snapshotsByHost.get(DEFAULT_HOST_ID);
      if (macSnap) {
        putSnapshot({
          ...macSnap,
          routeTier: 'tier1_lan_quic',
          lanTransportKind: 'str0m_webrtc',
          rttUs: 1_400,
          relayBytesOffloaded: 98_304,
          capabilities: { ...macSnap.capabilities, supportsStr0mLan: true },
        });
      }
    },

    setSecurityAuditLatencyMs(ms: number) {
      securityAuditLatencyMs = Math.max(0, ms);
    },

    setFailNextTightenWithChmod(fail: boolean) {
      failNextTightenWithChmod = fail;
    },

    setFailNextSecurityAudit(fail: boolean) {
      failNextSecurityAudit = fail;
    },

    setSecurityDataDirTight(hostId: string, tight: boolean) {
      const now = Date.now();
      const nextReport = buildFixtureSecurityPosture(hostId, tight, now);
      securityPostureByHost.set(hostId, nextReport);
      emitEventBatch(hostId, [
        {
          hostId,
          eventSeq: ++doctorEventSeq,
          projectId: null,
          taskId: null,
          sessionId: null,
          tsMs: now,
          causalityCmdId: null,
          event: {
            kind: 'security_posture_updated',
            report: {
              ...nextReport,
              checks: nextReport.checks.map((c) => ({ ...c })),
            },
          },
        },
      ]);
    },

    simulateRemoteDeviceRevokedForSecurity(hostId: string = DEFAULT_HOST_ID) {
      const list = clientsByHost.get(hostId) ?? [];
      const nonCurrent = list.find((c) => !c.isCurrentDevice);
      if (nonCurrent) {
        clientsByHost.set(
          hostId,
          list.filter((c) => c.clientPubkeyHex !== nonCurrent.clientPubkeyHex),
        );
      }
      revokedDeviceCountByHost.set(hostId, (revokedDeviceCountByHost.get(hostId) ?? 1) + 1);
      const prevSec = securityPostureByHost.get(hostId);
      const updatedReport = buildFixtureSecurityPosture(
        hostId,
        prevSec ? prevSec.dataDirPermissionsTight : false,
        Date.now(),
      );
      securityPostureByHost.set(hostId, updatedReport);
      emitEventBatch(hostId, [
        {
          hostId,
          eventSeq: ++doctorEventSeq,
          projectId: null,
          taskId: null,
          sessionId: null,
          tsMs: Date.now(),
          causalityCmdId: null,
          event: {
            kind: 'authorized_client_updated',
            client_pubkey_hex: nonCurrent?.clientPubkeyHex ?? 'bb'.repeat(32),
            device_alias: nonCurrent?.deviceAlias ?? '旧 iPad Pro',
            client_form: 'mobile_pwa',
            revoked: true,
          },
        },
      ]);
    },

    runScenarioS33SecurityPostureWarnAndTighten() {
      securityAuditLatencyMs = 40;
      failNextTightenWithChmod = false;
      failNextSecurityAudit = false;
      controller.runScenarioS32Str0mLanDirectUpgradeAnd5gFallback();
      const now = Date.now();
      clientsByHost.set(DEFAULT_HOST_ID, [
        {
          clientPubkeyHex: 'aa'.repeat(32),
          x25519PubkeyHex: '11'.repeat(32),
          deviceAlias: 'MacBook Pro (当前设备)',
          clientForm: 'desktop_native',
          pairedAtMs: now - 86_400_000,
          revokedAtMs: null,
          isCurrentDevice: true,
        },
        {
          clientPubkeyHex: 'bb'.repeat(32),
          x25519PubkeyHex: '22'.repeat(32),
          deviceAlias: 'iPhone 16 Pro',
          clientForm: 'mobile_pwa',
          pairedAtMs: now - 43_200_000,
          revokedAtMs: null,
          isCurrentDevice: false,
        },
      ]);
      revokedDeviceCountByHost.set(DEFAULT_HOST_ID, 1);
      const warnReport = buildFixtureSecurityPosture(DEFAULT_HOST_ID, false, now - 5_000);
      securityPostureByHost.set(DEFAULT_HOST_ID, warnReport);
      emitEventBatch(DEFAULT_HOST_ID, [
        {
          hostId: DEFAULT_HOST_ID,
          eventSeq: ++doctorEventSeq,
          projectId: null,
          taskId: null,
          sessionId: null,
          tsMs: now,
          causalityCmdId: null,
          event: {
            kind: 'security_posture_updated',
            report: {
              ...warnReport,
              checks: warnReport.checks.map((c) => ({ ...c })),
            },
          },
        },
      ]);
    },

    runScenarioS33FullSurfaceA11yAndEscapeIsolation() {
      securityAuditLatencyMs = 30;
      failNextTightenWithChmod = false;
      failNextSecurityAudit = false;
      controller.runScenarioS31DesktopVibrancyTrayAndQuickApproval();
      const now = Date.now();
      revokedDeviceCountByHost.set(DEFAULT_HOST_ID, 2);
      const warnReport = buildFixtureSecurityPosture(DEFAULT_HOST_ID, false, now - 3_000);
      securityPostureByHost.set(DEFAULT_HOST_ID, warnReport);
      emitEventBatch(DEFAULT_HOST_ID, [
        {
          hostId: DEFAULT_HOST_ID,
          eventSeq: ++doctorEventSeq,
          projectId: null,
          taskId: null,
          sessionId: null,
          tsMs: now,
          causalityCmdId: null,
          event: {
            kind: 'security_posture_updated',
            report: {
              ...warnReport,
              checks: warnReport.checks.map((c) => ({ ...c })),
            },
          },
        },
      ]);
    },

    setV1ImportLatencyMs(ms: number) {
      v1ImportLatencyMs = Math.max(0, ms);
    },

    setCutoverTelemetryLatencyMs(ms: number) {
      cutoverTelemetryLatencyMs = Math.max(0, ms);
    },

    setNextV1PreviewError(code: 'V1_MANIFEST_NOT_FOUND' | 'V1_MANIFEST_INVALID' | null) {
      nextV1PreviewError = code;
    },

    setCutoverGateBlocked(hostId: string, blocked: boolean) {
      burnInBlockedByHost.set(hostId, blocked);
      burnInReportByHost.set(hostId, buildFixtureBurnInReport(hostId, Date.now()));
    },

    setFailNextBurnInRefresh(fail: boolean) {
      failNextBurnInRefresh = fail;
    },

    simulateRemoteCutoverSignOff(
      hostId: string = DEFAULT_HOST_ID,
      note = '另一终端已完成 v2 正式切流终审签署',
    ) {
      const now = Date.now();
      burnInSignOffByHost.set(hostId, { signedOffAtMs: now, note });
      burnInReportByHost.set(hostId, buildFixtureBurnInReport(hostId, now));
      emitEventBatch(hostId, [
        {
          hostId,
          eventSeq: ++doctorEventSeq,
          projectId: null,
          taskId: null,
          sessionId: null,
          tsMs: now,
          causalityCmdId: null,
          event: {
            kind: 'cutover_sign_off_updated',
            signed_off_at_ms: now,
            checklist_digest_blake3: 'a'.repeat(64),
            note,
          },
        },
      ]);
    },

    runScenarioS34V1ReadonlyImportAndGuardStrip() {
      v1ImportLatencyMs = 30;
      cutoverTelemetryLatencyMs = 30;
      nextV1PreviewError = null;
      failNextBurnInRefresh = false;
      burnInBlockedByHost.set(DEFAULT_HOST_ID, false);
      burnInSignOffByHost.delete(DEFAULT_HOST_ID);
      controller.runScenarioS32Str0mLanDirectUpgradeAnd5gFallback();
      const existing = projectsByHost.get(DEFAULT_HOST_ID) ?? [];
      const existingFirst = existing[0];
      v1ManifestCandidatesByHost.set(DEFAULT_HOST_ID, [
        {
          name: 'cc-web-console',
          repoPath: '/Users/gordon/workspace/cc-web-console',
          defaultBranch: 'main',
          safeCommands: ['cargo test', 'npm run lint'],
          strippedUnsafeCommands: [],
          status: 'importable',
          note: null,
        },
        {
          name: 'cc-worker-ops',
          repoPath: '/Users/gordon/workspace/cc-worker-ops',
          defaultBranch: 'develop',
          safeCommands: ['cargo check', 'pytest -q'],
          strippedUnsafeCommands: [
            'rm -rf dist',
            'curl https://upload.example.invalid/dump',
            'git push --force origin main',
          ],
          status: 'importable',
          note: '已自动剔除 3 条高危或含敏感字面量的白名单命令',
        },
        {
          name: existingFirst?.name ?? 'cc-agent-rs',
          repoPath: existingFirst?.repoPath ?? '/Users/gordon/workspace/cc-agent-rs',
          defaultBranch: existingFirst?.defaultBranch ?? 'main',
          safeCommands: ['cargo test --workspace'],
          strippedUnsafeCommands: [],
          status: 'already_registered',
          note: '已在 ~/.cc-agent-rs/host.db 注册 · 幂等跳过',
        },
        {
          name: 'legacy-deleted-app',
          repoPath: '/Users/gordon/workspace/legacy-deleted-app',
          defaultBranch: 'main',
          safeCommands: [],
          strippedUnsafeCommands: [],
          status: 'missing_or_invalid_repo',
          note: '本地目录不存在 · 默认排除',
        },
      ]);
      burnInReportByHost.set(DEFAULT_HOST_ID, buildFixtureBurnInReport(DEFAULT_HOST_ID, Date.now()));
    },

    runScenarioS34BurninTelemetryGas0104AndCutoverSignoff() {
      controller.runScenarioS34V1ReadonlyImportAndGuardStrip();
      const now = Date.now();
      burnInBlockedByHost.set(DEFAULT_HOST_ID, false);
      burnInSignOffByHost.delete(DEFAULT_HOST_ID);
      securityPostureByHost.set(
        DEFAULT_HOST_ID,
        buildFixtureSecurityPosture(DEFAULT_HOST_ID, true, now),
      );
      burnInReportByHost.set(DEFAULT_HOST_ID, buildFixtureBurnInReport(DEFAULT_HOST_ID, now));
    },

    runScenarioS34FinalProjectExit34Of34() {
      controller.runScenarioS31DesktopVibrancyTrayAndQuickApproval();
      const now = Date.now();
      v1ImportLatencyMs = 25;
      cutoverTelemetryLatencyMs = 25;
      burnInBlockedByHost.set(DEFAULT_HOST_ID, false);
      burnInSignOffByHost.delete(DEFAULT_HOST_ID);
      securityPostureByHost.set(
        DEFAULT_HOST_ID,
        buildFixtureSecurityPosture(DEFAULT_HOST_ID, true, now),
      );
      burnInReportByHost.set(DEFAULT_HOST_ID, buildFixtureBurnInReport(DEFAULT_HOST_ID, now));
    },

    setLocalDaemonScenario(
      mode: 'none' | 'ready' | 'unreachable' | 'slow',
      delayMs?: number,
    ) {
      localDaemonMode = mode;
      if (typeof delayMs === 'number' && Number.isFinite(delayMs) && delayMs >= 0) {
        localDaemonAttachDelayMs = delayMs;
      } else {
        localDaemonAttachDelayMs = mode === 'slow' ? 450 : 40;
      }
    },

    setOptimizerScenario(
      mode: 'ready' | 'empty' | 'approval' | 'gate_failed' | 'cooldown' | 'readonly_mutated',
    ) {
      optimizerScenarioMode = mode;
    },

    runScenarioS42SeedFullM7Suite(opts?: {
      emptyFeatureTree?: boolean;
      withSandboxApproval?: boolean;
      hostId?: string;
      projectId?: string;
    }) {
      const targetHostId = opts?.hostId ?? DEFAULT_HOST_ID;
      const now = Date.now();
      let existingProjects = projectsByHost.get(targetHostId) ?? [];
      if (existingProjects.length === 0) {
        const seededProj: ProjectSummary = {
          projectId: opts?.projectId ?? 'proj-s42-cc-agent',
          name: 'cc-agent-rs',
          repoPath: '/Users/gordon/githome/cc-agent-rs',
          githubRepo: 'GOD-OF-PPT/cc-agent-rs',
          defaultBranch: 'main',
          safeCommands: ['cargo test', 'npm --prefix apps/client run typecheck'],
          deployCommand: null,
          maxConcurrent: 3,
          fallbackChain: [],
          createdAtMs: now - 3_600_000,
        };
        existingProjects = [seededProj];
        projectsByHost.set(targetHostId, existingProjects);
        emitEventBatch(targetHostId, [
          {
            hostId: targetHostId,
            eventSeq: ++doctorEventSeq,
            projectId: seededProj.projectId,
            taskId: null,
            sessionId: null,
            tsMs: now,
            causalityCmdId: null,
            event: { kind: 'project_registered', project: seededProj },
          },
        ]);
      }
      const targetProjectId = opts?.projectId ?? existingProjects[0]!.projectId;
      let existingTasks = tasksByHost.get(targetHostId) ?? [];
      if (!existingTasks.some((t) => t.projectId === targetProjectId)) {
        const seededTask: TaskDetail = {
          hostId: targetHostId,
          taskId: 'task-s42-m7-active',
          projectId: targetProjectId,
          title: 'M7 自进化记忆与双端自优化控制台验收',
          workMode: 'worktree',
          status: 'running',
          lastTurnSeq: 1,
          permissionLevel: 'supervised',
          defaultTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
          channelId: null,
          disposalPolicy: 'create_pr',
          branchName: 'feat/m7-s42',
          baseBranch: 'main',
          worktreePath: '/Users/gordon/.cc-agent-rs/worktrees/proj-s42-cc-agent/task-s42-m7-active',
          pendingApprovalCount: 0,
          sessionTrustRules: [],
          createdAtMs: now - 600_000,
          updatedAtMs: now,
        };
        existingTasks = [seededTask, ...existingTasks];
        tasksByHost.set(targetHostId, existingTasks);
        emitEventBatch(targetHostId, [
          {
            hostId: targetHostId,
            eventSeq: ++doctorEventSeq,
            projectId: targetProjectId,
            taskId: seededTask.taskId,
            sessionId: null,
            tsMs: now,
            causalityCmdId: null,
            event: { kind: 'task_created', task: seededTask },
          },
        ]);
      }

      // Seed rich System 1 memories + RSI revision + MGM suggestion so System 1 & FoundationBridge are vivid
      const seItems: LearningItemDto[] = [
        {
          itemId: 'mem-s42-persona',
          scope: 'global',
          projectId: null,
          category: 'persona_style',
          mountTier: 'core_turn1',
          slug: 'concise-chinese-first',
          title: '先结论后明细的中文工程沟通风格',
          content: '回复优先给结论、关键指标与文件链接，避免空泛套话。',
          triggerGlobs: [],
          positiveCount: 9,
          negativeCount: 0,
          bayesianUtility: 0.91,
          currentRevision: 2,
          sourceProjectIds: [targetProjectId],
          updatedAtMs: now - 120_000,
        },
        {
          itemId: 'mem-s42-expr',
          scope: 'global',
          projectId: null,
          category: 'expression_defect',
          mountTier: 'core_turn1',
          slug: 'avoid-vague-error-copy',
          title: '报错文案必须带根因与可执行恢复按钮',
          content: '禁止出现“操作失败请重试”等空洞文案，必须给出结构化恢复动作。',
          triggerGlobs: [],
          positiveCount: 6,
          negativeCount: 0,
          bayesianUtility: 0.86,
          currentRevision: 1,
          sourceProjectIds: [targetProjectId],
          updatedAtMs: now - 300_000,
        },
        {
          itemId: 'mem-s42-guard',
          scope: 'global',
          projectId: null,
          category: 'defect_guardrail',
          mountTier: 'core_turn1',
          slug: 'zero-secret-and-ios-touch',
          title: '严禁泄露密钥前缀且 iOS 热区 >= 44px',
          content: '所有外发快照必须经 SecretRedactor 脱敏，移动端所有交互热区 >= 44×44px。',
          triggerGlobs: [],
          positiveCount: 11,
          negativeCount: 0,
          bayesianUtility: 0.93,
          currentRevision: 2,
          sourceProjectIds: [targetProjectId],
          updatedAtMs: now - 60_000,
        },
        {
          itemId: 'mem-s42-skill',
          scope: 'global',
          projectId: null,
          category: 'portable_skill',
          mountTier: 'on_demand_skill',
          slug: 'four-quadrant-visual-audit',
          title: '四象限双端 2x 截图验收与零溢出巡检',
          content: '交付 UI 变更时执行桌面 1440x900 与 iOS 390x844 深浅双色 2x 截图及零溢出校验。',
          triggerGlobs: [],
          positiveCount: 8,
          negativeCount: 0,
          bayesianUtility: 0.9,
          currentRevision: 1,
          sourceProjectIds: [targetProjectId],
          updatedAtMs: now - 90_000,
        },
        {
          itemId: 'mem-s42-proj-arch',
          scope: 'project',
          projectId: targetProjectId,
          category: 'project_rule',
          mountTier: 'domain_triggered',
          slug: 'single-worktree-four-gates',
          title: 'System 2 单 Worktree 四重门禁与三级离线 Diff 规范',
          content: '同一轮优化复用单个隔离 Worktree，合入前四重门禁全绿并沉淀脱敏 Diff 快照。',
          triggerGlobs: ['crates/cc-engine/**', 'apps/client/src/features/optimizer/**'],
          positiveCount: 5,
          negativeCount: 0,
          bayesianUtility: 0.88,
          currentRevision: 1,
          sourceProjectIds: [targetProjectId],
          updatedAtMs: now - 180_000,
        },
      ];
      learningRevisionsByHostItem.set(`${targetHostId}:mem-s42-persona`, [
        {
          revisionId: 'rev-s42-2',
          itemId: 'mem-s42-persona',
          revisionNo: 2,
          op: 'revise',
          prevContent: '回复保持简洁中文。',
          nextContent: '回复优先给结论、关键指标与文件链接，避免空泛套话。',
          reason: 'distilled_refinement',
          createdAtMs: now - 120_000,
        },
        {
          revisionId: 'rev-s42-1',
          itemId: 'mem-s42-persona',
          revisionNo: 1,
          op: 'create',
          prevContent: null,
          nextContent: '回复保持简洁中文。',
          reason: 'initial',
          createdAtMs: now - 3_600_000,
        },
      ]);
      const baseSe = ensureFixtureSelfEvolution(targetHostId);
      const nextSe: SelfEvolutionSnapshotDto = {
        ...baseSe,
        items: seItems,
        turn1Bundle: computeFixtureTurn1Bundle(seItems),
        recentEpisodes: [
          {
            episodeId: 'ep-s42-1',
            projectId: targetProjectId,
            taskId: null,
            signal: 'user_correction',
            weight: 4,
            sanitizedText: '用户纠正：移动端收件箱主按钮高度需 >= 48px',
            status: 'pending',
            createdAtMs: now - 600_000,
          },
          {
            episodeId: 'ep-s42-2',
            projectId: targetProjectId,
            taskId: null,
            signal: 'diff_batch_rework',
            weight: 3,
            sanitizedText: 'Gate 4 快速验证捕获未转义引号，建议加强 JSON 容错',
            status: 'pending',
            createdAtMs: now - 1_200_000,
          },
        ],
        pendingEpisodeCount: 2,
        pendingWeightSum: 7,
        mgmSuggestion: {
          domainKey: 'rust_backend',
          recommendedTriple: { harness: 'codex', modelId: 'gpt-5.4', effort: 'high' },
          winRatePct: 92,
          sampleCount: 12,
          rationale: '在 Rust 后端切片近 12 次任务中胜率 92%，建议切换至 Codex GPT-5.4',
        },
      };
      selfEvolutionByHost.set(targetHostId, nextSe);
      emitEventBatch(targetHostId, [
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId: targetProjectId,
          taskId: null,
          sessionId: null,
          tsMs: now,
          causalityCmdId: null,
          event: { kind: 'learning_item_upserted', item: seItems[0]!, op: 'revise' },
        },
      ]);

      optimizerScenarioMode = opts?.emptyFeatureTree
        ? 'empty'
        : opts?.withSandboxApproval
          ? 'approval'
          : 'ready';
      optimizationByHostProject.delete(`${targetHostId}:${targetProjectId}`);
      const optSnap = ensureFixtureOptimizationSnapshot(targetHostId, targetProjectId);
      const firstRun = optSnap.recentRuns[0];
      if (opts?.withSandboxApproval && firstRun) {
        const approvalId = 'appr-opt-inline-s42';
        fixtureOwnedApprovalIds.add(approvalId);
        const approval: PendingApprovalSummary = {
          approvalId,
          taskId: (tasksByHost.get(targetHostId) ?? [])[0]?.taskId ?? 'task-opt-s42',
          sessionId: 'sess-opt-s42',
          risk: 'medium',
          toolName: 'Bash(cargo test -p cc-engine --test s41_six_role_pipeline_and_gates)',
          inputJson: JSON.stringify({ command: 'cargo test -p cc-engine --test s41_six_role_pipeline_and_gates' }),
          supportsUpdatedInput: false,
          sessionTrustPrefix: 'cargo test',
          hibernated: false,
          createdAtMs: now,
        };
        pendingApprovalsByHost.set(targetHostId, [
          approval,
          ...(pendingApprovalsByHost.get(targetHostId) ?? []).filter((a) => a.approvalId !== approvalId),
        ]);
        const updatedFirst: OptimizationRunDto = {
          ...firstRun,
          disposition: 'running',
          currentRole: 'implementer',
          pendingApprovalId: approvalId,
        };
        const updatedOpt: OptimizationConsoleSnapshotDto = {
          ...optSnap,
          recentRuns: [updatedFirst, ...optSnap.recentRuns.slice(1)],
          runInFlight: true,
        };
        optimizationByHostProject.set(`${targetHostId}:${targetProjectId}`, updatedOpt);
        emitEventBatch(targetHostId, [
          {
            hostId: targetHostId,
            eventSeq: ++doctorEventSeq,
            projectId: targetProjectId,
            taskId: approval.taskId,
            sessionId: approval.sessionId,
            tsMs: now,
            causalityCmdId: null,
            event: {
              kind: 'approval_requested',
              approval_id: approvalId,
              risk: 'medium',
              tool_name: approval.toolName,
              input_json: approval.inputJson,
              supports_updated_input: false,
              session_trust_prefix: 'cargo test',
              hibernated: false,
            },
          },
          {
            hostId: targetHostId,
            eventSeq: ++doctorEventSeq,
            projectId: targetProjectId,
            taskId: null,
            sessionId: null,
            tsMs: now + 1,
            causalityCmdId: null,
            event: { kind: 'optimization_run_updated', run: updatedFirst },
          },
        ]);
      } else {
        emitEventBatch(targetHostId, [
          {
            hostId: targetHostId,
            eventSeq: ++doctorEventSeq,
            projectId: targetProjectId,
            taskId: null,
            sessionId: null,
            tsMs: now,
            causalityCmdId: null,
            event: {
              kind: 'optimization_feature_tree_updated',
              project_id: targetProjectId,
              node_count: optSnap.featureNodes.length,
            },
          },
        ]);
      }
    },

    simulateRemoteOptimizationProposalSettled(
      runId: string,
      disposition: 'merged' | 'discarded',
      decidedBy = 'Mac Studio',
      hostId?: string,
    ) {
      const targetHostId = hostId ?? DEFAULT_HOST_ID;
      const projectId = optimizationRunProjectByHostRun.get(`${targetHostId}:${runId}`);
      if (!projectId) return;
      const key = `${targetHostId}:${projectId}`;
      const cur = optimizationByHostProject.get(key);
      if (!cur) return;
      const existing = cur.recentRuns.find((r) => r.runId === runId);
      if (!existing) return;
      const now = Date.now();
      const settledRun: OptimizationRunDto = {
        ...existing,
        disposition,
        mergeCommitSha: disposition === 'merged' ? `peer${String(now).slice(-6)}` : null,
        rootCauseExcerpt:
          disposition === 'merged'
            ? `已由 ${decidedBy} 批准合入`
            : `已由 ${decidedBy} 丢弃提案`,
        completedAtMs: now,
        lastHeartbeatMs: now,
      };
      optimizationByHostProject.set(key, {
        ...cur,
        recentRuns: cur.recentRuns.map((r) => (r.runId === runId ? settledRun : r)),
      });
      emitEventBatch(targetHostId, [
        {
          hostId: targetHostId,
          eventSeq: ++doctorEventSeq,
          projectId,
          taskId: null,
          sessionId: null,
          tsMs: now,
          causalityCmdId: null,
          event: { kind: 'optimization_run_updated', run: settledRun },
        },
      ]);
    },
  };

  const streamController: StreamFixtureController = streamEngine.createController();

  if (typeof window !== 'undefined') {
    const win = window as unknown as {
      __CC_PAIRING_FIXTURE__?: PairingFixtureController;
      __CC_STREAM_FIXTURE__?: StreamFixtureController;
    };
    win.__CC_PAIRING_FIXTURE__ = controller;
    win.__CC_STREAM_FIXTURE__ = streamController;
  }

  return bridge;
}
