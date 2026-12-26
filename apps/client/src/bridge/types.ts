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
  CronJobPayload,
  CronJobSummary,
  CronMissedPolicy,
  CronRunRecord,
  CronSchedulePreview,
  CronTriggerKind,
  DiffCommentItem,
  DiffViewport,
  DistillationRunStatus,
  DistillationRunSummaryDto,
  DistillationTriggerKind,
  EffectiveSettings,
  EquivalenceGroup,
  EventEnvelope,
  ExternalPreviewEntry,
  ExternalSessionPreview,
  ExternalSessionSummary,
  ExternalTakeoverInfo,
  GoalAcceptanceCriterion,
  GoalContractDto,
  GoalControlAction,
  GoalRunStatus,
  GoalStateSnapshot,
  GoldenScenarioSignoff,
  HarnessKind,
  HarnessRoutingPriorDto,
  HostConnectionSnapshot,
  HostDoctorReport,
  HostSummary,
  LearningCategory,
  LearningEpisodeDto,
  LearningEpisodeSignal,
  LearningEpisodeStatus,
  LearningItemDto,
  LearningItemUpsertInput,
  LearningMountTier,
  LearningRevisionDto,
  LearningRevisionOp,
  LearningScope,
  MgmRoutingSuggestionDto,
  NativeTrayBadgeState,
  OfflineQueueItem,
  OfflineSkippedNotice,
  PairingChallenge,
  PairingHostEvent,
  PairingRevokedNotice,
  PendingApprovalSummary,
  PlanDagSnapshot,
  PlanDecisionStatus,
  PlanStepNode,
  PlanStepStatus,
  ProactiveGuardrailTrigger,
  ProjectPathPreflight,
  ProjectSummary,
  QuotaSnapshotDto,
  RoleSessionRuntimeSummary,
  RoleSlot,
  RoleSlotBinding,
  RouteTier,
  RtcSignalFrame,
  SafeSwitchbackState,
  SearchHit,
  SecurityCheckItem,
  SecurityCheckStatus,
  SecurityPostureReport,
  SelfEvolutionConfigDto,
  SelfEvolutionSnapshotDto,
  SessionLearningAttributionDto,
  SlashCommandItem,
  TaskAssetSummary,
  SubtaskDispatchSummary,
  TaskDetail,
  TaskTeamTopologySnapshot,
  TeamTemplateDto,
  Turn1MemoryBundleDto,
  UnifiedInboxItem,
  UnifiedInboxKind,
  V1ImportCandidateStatus,
  V1ProjectImportCandidate,
  V1ProjectImportPreview,
  WorkspaceFileMatch,
  WorktreeGcCandidate,
  FeatureMicroSpecCardDto,
  FoundationBridgeSummaryDto,
  FourGateEvaluationDto,
  OptimizationConsoleSnapshotDto,
  OptimizationDiffResultDto,
  OptimizationDiffTier,
  OptimizationFindingDto,
  OptimizationFindingSeverity,
  OptimizationFindingSource,
  OptimizationFindingStatus,
  OptimizationRole,
  OptimizationRoleOverrideDto,
  OptimizationRoleReceiptDto,
  OptimizationRoleStatus,
  OptimizationRunDisposition,
  OptimizationRunDto,
  OptimizationSurfaceKind,
  ProjectFeatureNodeDto,
  ProjectOptimizationConfigDto,
  RemoteBaselineState,
  ScheduleSelectionDto,
  SingleGateCheckDto,
  StartOptimizationRunInput,
} from './generated';

export type {
  AgentsMdSyncProposalDto,
  BurnInCutoverReport,
  BurnInMetricRow,
  ConnectionHostEvent,
  CronJobPayload,
  CronJobSummary,
  CronMissedPolicy,
  CronRunRecord,
  CronSchedulePreview,
  CronTriggerKind,
  DistillationRunStatus,
  DistillationRunSummaryDto,
  DistillationTriggerKind,
  EquivalenceGroup,
  ExternalPreviewEntry,
  ExternalSessionPreview,
  ExternalSessionSummary,
  ExternalTakeoverInfo,
  GoalAcceptanceCriterion,
  GoalContractDto,
  GoalControlAction,
  GoalRunStatus,
  GoalStateSnapshot,
  GoldenScenarioSignoff,
  HarnessRoutingPriorDto,
  HostConnectionSnapshot,
  LearningCategory,
  LearningEpisodeDto,
  LearningEpisodeSignal,
  LearningEpisodeStatus,
  LearningItemDto,
  LearningItemUpsertInput,
  LearningMountTier,
  LearningRevisionDto,
  LearningRevisionOp,
  LearningScope,
  MgmRoutingSuggestionDto,
  NativeTrayBadgeState,
  OfflineQueueItem,
  OfflineSkippedNotice,
  PairingHostEvent,
  PairingRevokedNotice,
  PendingApprovalSummary,
  PlanDagSnapshot,
  PlanDecisionStatus,
  PlanStepNode,
  PlanStepStatus,
  ProactiveGuardrailTrigger,
  ProjectPathPreflight,
  ProjectSummary,
  QuotaSnapshotDto,
  RoleSessionRuntimeSummary,
  RoleSlot,
  RoleSlotBinding,
  RouteTier,
  RtcSignalFrame,
  SafeSwitchbackState,
  SearchHit,
  SecurityCheckItem,
  SecurityCheckStatus,
  SecurityPostureReport,
  SelfEvolutionConfigDto,
  SelfEvolutionSnapshotDto,
  SessionLearningAttributionDto,
  SubtaskDispatchSummary,
  TaskTeamTopologySnapshot,
  TeamTemplateDto,
  Turn1MemoryBundleDto,
  UnifiedInboxItem,
  UnifiedInboxKind,
  V1ImportCandidateStatus,
  V1ProjectImportCandidate,
  V1ProjectImportPreview,
  FeatureMicroSpecCardDto,
  FoundationBridgeSummaryDto,
  FourGateEvaluationDto,
  OptimizationConsoleSnapshotDto,
  OptimizationDiffResultDto,
  OptimizationDiffTier,
  OptimizationFindingDto,
  OptimizationFindingSeverity,
  OptimizationFindingSource,
  OptimizationFindingStatus,
  OptimizationRole,
  OptimizationRoleOverrideDto,
  OptimizationRoleReceiptDto,
  OptimizationRoleStatus,
  OptimizationRunDisposition,
  OptimizationRunDto,
  OptimizationSurfaceKind,
  ProjectFeatureNodeDto,
  ProjectOptimizationConfigDto,
  RemoteBaselineState,
  ScheduleSelectionDto,
  SingleGateCheckDto,
  StartOptimizationRunInput,
};

/**
 * Unified Dual-Mode ClientBridge Seam (`docs/roadmap-rs.md` §2.4 & `CODING_STANDARDS.md#CS-08/CS-09`).
 *
 * Every domain DTO and event union is imported exclusively from `./generated` (`ts-rs 12.0.1` single
 * source of truth). Implemented by Desktop `TauriBridge`, iOS PWA `PwaWasmBridge`, and deterministic
 * `PlaywrightFixtureBridge`.
 */
/** Structured lifecycle events surfaced alongside raw PTY bytes (`S-15`). */
export type PtyLifecycleEvent =
  | {
      type: 'ready';
      cwd: string;
      sharedClientCount: number;
      replayedBytes: number;
    }
  | {
      type: 'backpressure';
      droppedBytes: number;
      active: boolean;
    }
  | {
      type: 'shared_clients';
      count: number;
    }
  | {
      type: 'exited';
      exitCode: number | null;
    }
  | {
      type: 'error';
      error: AppError;
    };

export interface OpenPtyOptions {
  cols?: number;
  rows?: number;
  /** When true, closes any existing Host PTY for this task and spawns a fresh shell. */
  restart?: boolean;
  onControl?: (event: PtyLifecycleEvent) => void;
}

export interface PtySessionHandle {
  write(data: Uint8Array): void;
  resize(cols: number, rows: number): void;
  /** Suspends/resumes live PTY pushes when mobile PWA enters/leaves background (`S-15` §4.1). */
  setPaused?(paused: boolean): void;
  /** Closes the underlying Host PTY process tree (`ProcessTreeGuard`) or detaches gracefully. */
  close(opts?: { terminateProcess?: boolean }): void;
}

/** Local same-machine `cc-daemon` discovery payload returned on Desktop Tauri (`S-37` §五). */
export interface LocalDaemonDescriptor {
  hostId: string;
  hostAlias: string;
  ipcSocketPath: string;
  pubkeyEd25519Hex: string;
}

export interface ClientBridge {
  readonly mode: 'desktop_tauri' | 'mobile_pwa';

  /** Multi-host snapshots, doctor status, resolved settings, security posture, and task detail (offline-first). */
  listHosts(): Promise<HostSummary[]>;
  getHostDoctor(hostId: string): Promise<HostDoctorReport>;
  getSecurityPosture(hostId: string): Promise<SecurityPostureReport>;
  previewV1ProjectImport(hostId: string, manifestPath: string): Promise<V1ProjectImportPreview>;
  getBurnInCutoverReport(hostId: string): Promise<BurnInCutoverReport>;
  /** System 1 self-evolution memory snapshot (cached `< 2 ms` offline-first, `S-39` §五). */
  getSelfEvolutionSnapshot(
    hostId: string,
    projectId?: string,
    taskId?: string,
  ): Promise<SelfEvolutionSnapshotDto>;
  /** Lists RSI revision history for a System 1 learning item (`S-39` §五). */
  listLearningRevisions(hostId: string, itemId: string): Promise<LearningRevisionDto[]>;

  /** System 2 project self-optimization console snapshot & 3-tier diff / lifecycle commands (`S-42` §五). */
  getOptimizationConsoleSnapshot(
    hostId: string,
    projectId: string,
  ): Promise<OptimizationConsoleSnapshotDto>;
  initOptimizationFeatureTree(
    hostId: string,
    projectId: string,
    options?: { preferOfflineMailbox?: boolean },
  ): Promise<{ clientCmdId: string; queuedOffline: boolean }>;
  updateOptimizationConfig(
    hostId: string,
    config: ProjectOptimizationConfigDto,
    options?: { preferOfflineMailbox?: boolean },
  ): Promise<{ clientCmdId: string; queuedOffline: boolean }>;
  startOptimizationRun(
    hostId: string,
    input: StartOptimizationRunInput,
    options?: { preferOfflineMailbox?: boolean },
  ): Promise<{ clientCmdId: string; queuedOffline: boolean }>;
  getOptimizationDiff(hostId: string, runId: string): Promise<OptimizationDiffResultDto>;
  approveOptimizationMerge(
    hostId: string,
    runId: string,
    options?: { projectId?: string; preferOfflineMailbox?: boolean },
  ): Promise<{ clientCmdId: string; queuedOffline: boolean }>;
  discardOptimizationRun(
    hostId: string,
    runId: string,
    reason?: string,
    options?: { projectId?: string; preferOfflineMailbox?: boolean },
  ): Promise<{ clientCmdId: string; queuedOffline: boolean }>;
  submitOptimizationFeedback(
    hostId: string,
    projectId: string,
    body: string,
    options?: {
      nodeKey?: string | null;
      filePath?: string | null;
      severity?: OptimizationFindingSeverity | null;
      preferOfflineMailbox?: boolean;
    },
  ): Promise<{ clientCmdId: string; queuedOffline: boolean }>;

  getEffectiveSettings(
    hostId: string,
    projectId?: string,
    taskId?: string,
  ): Promise<EffectiveSettings>;
  getTaskDetail(hostId: string, taskId: string): Promise<TaskDetail>;

  /** Task list & lifecycle projection (`S-09`). */
  listTasks(hostId: string, projectId?: string): Promise<TaskDetail[]>;

  /** Project registry & `200 ms` local path preflight (`S-08`). */
  listProjects(hostId: string): Promise<ProjectSummary[]>;
  /** Subscription quota snapshots synced from `quota_snapshots` / `replica_quotas` (`S-20`). */
  listQuotas(hostId: string): Promise<QuotaSnapshotDto[]>;
  /** Reusable 5-role Team Templates synced from Host SSoT / desktop replica (`S-25` §五). */
  listTeamTemplates(hostId: string): Promise<TeamTemplateDto[]>;
  preflightProjectPath(hostId: string, rawPath: string): Promise<ProjectPathPreflight>;
  pickHostLocalDirectory?(hostId: string): Promise<string | null>;

  /** Pairing & authorized device management (`S-04`). */
  startPairingHandshake(
    codeOrUri: string,
    deviceAlias: string,
    clientForm: ClientForm,
  ): Promise<PairingChallenge>;
  abortPairingHandshake(
    pairingSessionId: string,
    reason: 'sas_mismatch' | 'user_cancelled',
  ): Promise<void>;
  listAuthorizedClients(hostId: string): Promise<AuthorizedClientSummary[]>;
  subscribePairingEvents(onEvent: (event: PairingHostEvent) => void): () => void;

  /** Four-tier connection telemetry, manual re-probe & Sealed Offline Mailbox queue (`S-05` & `S-32`). */
  getConnectionSnapshot(hostId: string): Promise<HostConnectionSnapshot>;
  reconnectHostNow(hostId: string): Promise<HostConnectionSnapshot>;
  /** Background Make-Before-Break LAN direct probe (`1,500 ms` hard budget, `S-32` §三/§五). */
  probeLanDirect?(hostId: string): Promise<HostConnectionSnapshot>;
  /** Zero-dead-end local vault & host cache wipe for biometric lock recovery (`S-32` §三). */
  resetLocalDeviceCache?(): Promise<void>;
  listOfflineQueue(hostId: string): Promise<OfflineQueueItem[]>;
  subscribeConnectionEvents(onEvent: (event: ConnectionHostEvent) => void): () => void;

  /** Upward lazy pagination for older history (`FD-1` §1.2). */
  fetchEventsBefore(
    hostId: string,
    taskId: string,
    beforeSeq: number,
    limit: number,
  ): Promise<EventEnvelope[]>;

  /** Idempotent write command dispatch (UUIDv7 `client_cmd_id`; Sealed Offline Mailbox when offline or requested via escape hatch). */
  sendCommand(
    hostId: string,
    command: ClientCommand,
    options?: { preferOfflineMailbox?: boolean },
  ): Promise<{ clientCmdId: string; queuedOffline: boolean }>;

  /** High-throughput event stream subscription (`tauri::ipc::Channel` or WASM Worker `postMessage`). */
  subscribeEvents(hostId: string | '*', onBatch: (events: EventEnvelope[]) => void): () => void;

  /** Context mentions (`@file`/`@dir`), scoped `/` commands, and 256 KiB chunked image upload (`FD-2`). */
  searchWorkspaceFiles(
    hostId: string,
    taskId: string,
    query: string,
    limit?: number,
  ): Promise<WorkspaceFileMatch[]>;
  listSlashCommands(hostId: string, taskId: string): Promise<SlashCommandItem[]>;
  uploadAsset(
    hostId: string,
    taskId: string,
    file: Blob,
    mime: 'image/png' | 'image/jpeg' | 'image/webp',
    onProgress?: (pct: number) => void,
    signal?: AbortSignal,
  ): Promise<{ blake3Hex: string; relPath: string }>;

  /** Two-stage viewport-first diff query, changed files & inline review comments (`SR-08` / `S-14`). */
  listChangedFiles(hostId: string, taskId: string): Promise<ChangedFileSummary[]>;
  listDiffComments(hostId: string, taskId: string): Promise<DiffCommentItem[]>;
  getDiffViewport(
    hostId: string,
    taskId: string,
    path: string,
    startLine: number,
    count: number,
  ): Promise<DiffViewport>;

  /** Zero-copy media asset URL resolver (`cc-asset://<blake3>` or decrypted Blob URL). */
  resolveAssetUrl(hostId: string, blake3Hex: string): Promise<string>;

  /** Lists persisted visual/multimodal assets for a task (`S-27` §五 / `GAS-03`). */
  listTaskAssets(hostId: string, taskId: string): Promise<TaskAssetSummary[]>;

  /** Lists Host-local Cron jobs (`S-28` §五, offline-first cached projection `< 2 ms`). */
  listCronJobs(hostId: string, projectId?: string): Promise<CronJobSummary[]>;
  /** 200ms inline 5-field Cron syntax check & next-3 fire timestamps preview (`S-28` §五). */
  previewCronSchedule(hostId: string, scheduleExpr: string): Promise<CronSchedulePreview>;

  /** Lists persisted pending tool approvals for a Host (`S-29` §五, offline-first `< 2 ms`). */
  listPendingApprovals(hostId: string): Promise<PendingApprovalSummary[]>;
  /** Read-only cross-Host Unified Pending Inbox synthesis (`S-29` §五 / `DG-3`). */
  listUnifiedInbox(hostId?: string): Promise<UnifiedInboxItem[]>;

  /** Restricted read-only `.agents/task/` redacted artifact reader (`S-21` §三/§五). */
  readTaskArtifact(hostId: string, taskId: string, relPath: string): Promise<string>;

  /** External local CLI session incremental discovery & zero-copy redacted preview (`S-22` §五). */
  listExternalSessions(hostId: string): Promise<ExternalSessionSummary[]>;
  previewExternalSession(
    hostId: string,
    externalId: string,
    harness: HarnessKind,
  ): Promise<ExternalSessionPreview>;

  /** Global search (Desktop local FTS5 `<10ms`; iOS online hybrid / offline hot cache, `FD-1` §1.3). */
  searchGlobal(
    query: string,
    hostId?: string,
  ): Promise<{ hits: SearchHit[]; offlinePartial: boolean }>;

  /** Desktop OS system tray live badge synchronization (`S-31` §五 / `D2-11`). */
  syncNativeTrayBadge?(state: NativeTrayBadgeState): Promise<void>;

  /** Desktop Tier-0 local same-machine `cc-daemon` probe & 1-click attach (`S-37` §五). */
  detectLocalDaemon?(): Promise<LocalDaemonDescriptor | null>;
  attachLocalDaemon?(): Promise<HostSummary>;

  /** External IDE handoff, OS native browser URL handoff (`B-06`), & safe Worktree GC preview. */
  openInExternalIde(
    hostId: string,
    worktreePath: string,
    relPath?: string,
    lineNo?: number,
  ): Promise<void>;
  openExternalUrl?(url: string): Promise<void>;
  previewWorktreeGc(hostId: string): Promise<WorktreeGcCandidate[]>;

  /** Bidirectional PTY terminal stream (`S-15`). */
  openPty(
    hostId: string,
    taskId: string,
    onData: (bytes: Uint8Array) => void,
    options?: OpenPtyOptions,
  ): Promise<PtySessionHandle>;
}
